use asterune_game_core::native::{
    App, CoreScript, Res, ResMut, Result, Role, Stage, Time, WorldEdit,
};
use asterune_game_core::vr::{VrButton, VrHandInput, VrNavigation};
use asterune_game_core::world_api::{
    Color, Folder, Handle, Instance, Object, ObjectSpec, RaycastParams, Renderable, Shape,
    Transform, WorldError,
};
use asterune_game_core::world_api::{Quat, Vec2, Vec3};

use super::ControlInputs;

pub const SCRIPT: CoreScript = CoreScript {
    id: "player/VRControls",
    package: Some("@asterune/vr"),
    parent: Some("player/ControlModule"),
    roles: &[Role::Client],
    install,
    source: include_str!("vr_controls.rs"),
};

pub fn install(app: &mut App) -> Result {
    if app.resource::<ControlInputs>().is_none() {
        app.insert_snapshot_resource("core.ControlInputs", ControlInputs::default());
    }
    app.insert_snapshot_resource("core.VRControls", VrControls::default());
    app.add_system("core.VRControls", Stage::Input, step)?;
    Ok(())
}

const STICK_DEAD_ZONE: f32 = 0.18;
const SNAP_TRIGGER: f32 = 0.7;
const SNAP_REARM: f32 = 0.35;
const TELEPORT_AIM: f32 = 0.7;
const TELEPORT_RELEASE: f32 = 0.3;
const ARC_SPEED: f32 = 10.0;
const ARC_GRAVITY: f32 = 16.0;
const ARC_STEP: f32 = 1.0 / 30.0;
const ARC_POINTS: usize = 48;
const ARC_DOTS: usize = 24;
const MAX_SLOPE: f32 = 0.7;

const VALID: Color = Color::new(123.0 / 255.0, 232.0 / 255.0, 186.0 / 255.0);
const INVALID: Color = Color::new(240.0 / 255.0, 96.0 / 255.0, 96.0 / 255.0);

const LOCOMOTION_TELEPORT: u32 = 1;
const TURN_SNAP: u32 = 0;
const TURN_SMOOTH: u32 = 1;
const MOVEMENT_HAND: u32 = 1;
const SESSION_FOCUSED: u32 = 3;
const LEFT_HAND: usize = 1;

fn shaped(stick: Vec2) -> Vec2 {
    let length = stick.length();
    if length < STICK_DEAD_ZONE {
        return Vec2::ZERO;
    }
    let scaled = ((length - STICK_DEAD_ZONE) / (1.0 - STICK_DEAD_ZONE)).min(1.0);
    stick / length * scaled
}

fn yaw_of(rotation: Quat) -> f32 {
    let look = rotation * -Vec3::Z;
    (-look.x).atan2(-look.z)
}

fn stick_of(hand: &VrHandInput) -> Vec2 {
    if hand.profile == "ViveWand" {
        if hand.touched & VrButton::Trackpad.bit() != 0 {
            hand.trackpad
        } else {
            Vec2::ZERO
        }
    } else {
        hand.thumbstick
    }
}

fn tracked(hand: &VrHandInput) -> bool {
    hand.grip.is_some()
}

#[derive(Clone, Debug, serde::Serialize, serde::Deserialize)]
struct Arc {
    folder: Handle<Folder>,
    dots: Vec<Handle<Object>>,
    marker: Handle<Object>,
}

#[derive(Debug, serde::Serialize, serde::Deserialize)]
struct VrControls {
    snap_armed: bool,
    aiming: bool,
    landing: Option<Vec3>,
    arc: Option<Arc>,
    cursor: u64,
    active: bool,
}

impl Default for VrControls {
    fn default() -> Self {
        Self {
            snap_armed: true,
            aiming: false,
            landing: None,
            arc: None,
            cursor: 0,
            active: false,
        }
    }
}

fn step(
    mut scene: WorldEdit,
    time: Res<Time>,
    mut controls: ResMut<VrControls>,
    mut inputs: ResMut<ControlInputs>,
) -> Result {
    let requests: Vec<VrNavigation> = {
        let log = &scene.vr().navigation;
        let requests = log.since(controls.cursor).copied().collect();
        controls.cursor = log.end();
        requests
    };
    let wanted =
        scene.vr().enabled && scene.default_controls_enabled() && scene.local_player_id().is_some();
    if !wanted {
        if std::mem::take(&mut controls.active) {
            inputs.vr_move = Vec3::ZERO;
            inputs.vr_jump = false;
            controls.stop_aiming(&mut scene)?;
            controls.snap_armed = true;
        }
        return Ok(());
    }
    controls.active = true;
    for request in requests {
        teleport_to(&mut scene, request.position)?;
    }
    let menu_open = scene.read().menu_open();
    let vr = scene.vr();
    if !vr.frame.user_present || vr.frame.session_state != SESSION_FOCUSED || menu_open {
        inputs.vr_move = Vec3::ZERO;
        inputs.vr_jump = false;
        controls.stop_aiming(&mut scene)?;
        controls.snap_armed = true;
        return Ok(());
    }
    let left = vr.frame.hands[0].clone();
    let right = vr.frame.hands[1].clone();
    let comfort = vr.comfort;
    let head = vr.to_world(vr.frame.user_transform(0));
    let left_aim = left.aim.or(left.grip).map(|pose| vr.to_world(pose));

    inputs.vr_jump = tracked(&right) && right.pressed & VrButton::Primary.bit() != 0;

    let raw = if !tracked(&left) || left.pointer_on_gui {
        Vec2::ZERO
    } else {
        stick_of(&left)
    };
    let mut direction = Vec3::ZERO;
    if comfort.locomotion == LOCOMOTION_TELEPORT {
        if !controls.aiming && raw.y > TELEPORT_AIM {
            controls.aiming = true;
        }
        if controls.aiming && (!tracked(&left) || left.pointer_on_gui) {
            controls.stop_aiming(&mut scene)?;
        }
        if controls.aiming
            && let Some((from, aim)) = left_aim
        {
            let arc = match controls.arc.clone() {
                Some(arc) if scene.read().parent(arc.folder).ok().flatten().is_some() => arc,
                _ => build_arc(&mut scene)?,
            };
            controls.arc = Some(arc.clone());
            let mut params = RaycastParams::default().excluding(arc.folder);
            if let Some(body) = scene
                .local_player_id()
                .and_then(|player| scene.body(player))
            {
                params = params.excluding(body);
            }
            let (landing, path) = trace_arc(&scene, from, aim, &params);
            controls.landing = landing;
            draw_arc(&mut scene, &arc, &path, landing)?;
            if raw.length() < TELEPORT_RELEASE {
                let chosen = controls.landing;
                controls.stop_aiming(&mut scene)?;
                if let Some(chosen) = chosen {
                    scene.request_vr_navigation(chosen, Quat::IDENTITY, LEFT_HAND);
                    scene.vr_vibrate(0, 0.35, 0.06);
                }
            }
        }
    } else {
        if controls.aiming {
            controls.stop_aiming(&mut scene)?;
        }
        let stick = shaped(raw);
        direction = Vec3::new(stick.x, 0.0, stick.y);
        if direction.length_squared() > 0.0
            && comfort.movement_direction == MOVEMENT_HAND
            && let Some((_, aim)) = left_aim
        {
            let turn = yaw_of(aim) - yaw_of(head.1);
            let (sin, cos) = turn.sin_cos();
            direction = Vec3::new(
                direction.x * cos - direction.z * sin,
                0.0,
                direction.x * sin + direction.z * cos,
            );
        }
    }
    inputs.vr_move = direction;

    let turn_stick = if !tracked(&right) || right.pointer_on_gui {
        0.0
    } else {
        stick_of(&right).x
    };
    let degrees = match comfort.turn_mode {
        TURN_SNAP => {
            if controls.snap_armed && turn_stick.abs() > SNAP_TRIGGER {
                controls.snap_armed = false;
                let angle = comfort.snap_turn_degrees;
                Some(if turn_stick > 0.0 { -angle } else { angle })
            } else {
                if turn_stick.abs() < SNAP_REARM {
                    controls.snap_armed = true;
                }
                None
            }
        }
        TURN_SMOOTH => {
            let shaped_turn = shaped(Vec2::new(turn_stick, 0.0)).x;
            (shaped_turn != 0.0)
                .then(|| -shaped_turn * comfort.smooth_turn_degrees_per_second * time.dt())
        }
        _ => None,
    };
    if let Some(degrees) = degrees {
        scene.vr_turn(degrees.to_radians());
    }
    Ok(())
}

impl VrControls {
    fn stop_aiming(&mut self, scene: &mut WorldEdit) -> std::result::Result<(), WorldError> {
        self.aiming = false;
        self.landing = None;
        if let Some(arc) = &self.arc {
            for &dot in arc.dots.iter().chain([&arc.marker]) {
                if let Ok(mut look) = scene.component_mut::<Renderable>(dot) {
                    look.set_transparency(1.0)?;
                }
            }
        }
        Ok(())
    }
}

fn teleport_to(scene: &mut WorldEdit, target: Vec3) -> std::result::Result<(), WorldError> {
    let Some(player) = scene.local_player_id() else {
        return Ok(());
    };
    let Some(model) = scene.body(player) else {
        return Ok(());
    };
    let root_half = scene
        .read()
        .movement(model)
        .ok()
        .and_then(|movement| movement.root())
        .and_then(|root| {
            scene
                .object(root)
                .ok()
                .map(|root| root.data().size().y / 2.0)
        });
    let lift = scene
        .read()
        .movement(model)
        .ok()
        .map(|movement| movement.hip_height())
        .zip(root_half)
        .map_or(3.0, |(hip, half)| hip + half);
    let facing = scene
        .object(model)
        .map_or(Quat::IDENTITY, |model| model.transform().rotation);
    scene.object_mut(model)?.pivot_to(Transform {
        position: target + Vec3::Y * lift,
        rotation: facing,
    })
}

fn arc_part(
    scene: &mut WorldEdit,
    folder: Handle<Folder>,
    name: &str,
    shape: Shape,
    size: Vec3,
) -> std::result::Result<Handle<Object>, WorldError> {
    scene.spawn(
        ObjectSpec::preset(shape)
            .named(name)
            .visual_only()
            .shadowless()
            .material(asterune_game_core::world_api::Material::GLOW)
            .size(size)
            .transparency(1.0),
        folder,
    )
}

fn build_arc(scene: &mut WorldEdit) -> std::result::Result<Arc, WorldError> {
    let parent: Handle<Instance> = scene
        .current_camera()
        .map(Handle::upcast)
        .unwrap_or_else(|| scene.world_root());
    let folder: Handle<Folder> = scene.create(parent)?;
    scene.set_name(folder, "VRTeleportArc")?;
    let dots = (1..=ARC_DOTS)
        .map(|index| {
            arc_part(
                scene,
                folder,
                &format!("ArcDot{index}"),
                Shape::Ball,
                Vec3::splat(0.05),
            )
        })
        .collect::<std::result::Result<_, _>>()?;
    let marker = arc_part(
        scene,
        folder,
        "TeleportMarker",
        Shape::Cylinder,
        Vec3::new(0.0224, 0.672, 0.672),
    )?;
    Ok(Arc {
        folder,
        dots,
        marker,
    })
}

fn trace_arc(
    scene: &WorldEdit,
    from: Vec3,
    aim: Quat,
    params: &RaycastParams,
) -> (Option<Vec3>, Vec<Vec3>) {
    let mut position = from;
    let mut velocity = aim * -Vec3::Z * ARC_SPEED;
    let mut path = vec![position];
    for _ in 0..ARC_POINTS {
        let next_velocity = velocity - Vec3::Y * ARC_GRAVITY * ARC_STEP;
        let step = (velocity + next_velocity) * 0.5 * ARC_STEP;
        if let Some(hit) = scene.raycast(position, step, params) {
            path.push(hit.position);
            let landing = (hit.normal.y >= MAX_SLOPE).then_some(hit.position);
            return (landing, path);
        }
        position += step;
        velocity = next_velocity;
        path.push(position);
    }
    (None, path)
}

fn draw_arc(
    scene: &mut WorldEdit,
    arc: &Arc,
    path: &[Vec3],
    landing: Option<Vec3>,
) -> std::result::Result<(), WorldError> {
    let color = if landing.is_some() { VALID } else { INVALID };
    let count = path.len();
    for (index, &dot) in arc.dots.iter().enumerate() {
        let point = path[((index as f32 / ARC_DOTS as f32 * count as f32) as usize).min(count - 1)];
        let mut look = scene.component_mut::<Renderable>(dot)?;
        look.set_color(color)?;
        look.set_transparency(0.15 + 0.6 * ((index + 1) as f32 / ARC_DOTS as f32))?;
        scene.object_mut(dot)?.set_transform(Transform {
            position: point,
            rotation: Quat::IDENTITY,
        })?;
    }
    match landing {
        Some(landing) => {
            let mut look = scene.component_mut::<Renderable>(arc.marker)?;
            look.set_color(color)?;
            look.set_transparency(0.25)?;
            scene.object_mut(arc.marker)?.set_transform(Transform {
                position: landing + Vec3::Y * 0.014,
                rotation: Quat::from_rotation_z(std::f32::consts::FRAC_PI_2),
            })?;
        }
        None => scene
            .component_mut::<Renderable>(arc.marker)?
            .set_transparency(1.0)?,
    }
    Ok(())
}
