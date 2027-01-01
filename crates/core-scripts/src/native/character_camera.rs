use asterune_game_core::instance::object::{
    BuiltinComponent, CameraCollision, CameraRig, Geometry, ImpulseListener, Orbit, PanTilt,
    Renderable,
};
use asterune_game_core::native::{
    App, CoreScript, Res, ResMut, Result, Role, Stage, Time, WorldEdit,
};
use asterune_game_core::world_api::{
    Camera, FieldValue, Handle, Instance, Object, Quat, Transform, Vec3,
};

use super::character_spawn::FIRST_PERSON_BODY;

pub const SCRIPT: CoreScript = CoreScript {
    id: "character/Camera",
    package: Some("@asterune/character"),
    parent: None,
    roles: &[Role::Client],
    install,
    source: include_str!("character_camera.rs"),
};

pub const ASTRA_TWIN: &str =
    include_str!("../../../../engine/packages/asterune/character/Client/Camera.client.astra");

pub const RIG_NAME: &str = "CharacterCamera";
pub const LOOK: &str = "@asterune/character:Look";
pub const ZOOM: &str = "@asterune/character:Zoom";
pub const ORBIT: &str = "@asterune/character:Orbit";
pub const LOOK_CONTEXT: &str = "@asterune/character:CameraLook";
pub const FIRST_PERSON_BELOW: f32 = 1.26;
pub const ZOOM_DAMPING: f32 = 0.04;
pub const COLLISION_DAMPING: f32 = 0.2;
const FURTHEST_BACK: f32 = 0.5;
const FOLLOW: f32 = 18.0;
pub const PRIORITY: i32 = 10;

pub fn install(app: &mut App) -> Result {
    app.insert_snapshot_resource("core.CharacterCamera", CameraState::default());
    app.add_system("core.CharacterCamera", Stage::Update, step)?;
    Ok(())
}

#[derive(Debug, Default, serde::Serialize, serde::Deserialize)]
struct CameraState {
    seats: Vec<Seat>,
    split: bool,
}

#[derive(Debug, serde::Serialize, serde::Deserialize)]
struct Seat {
    player: i64,
    rig: Handle<Object>,
    looking: bool,
    #[serde(default)]
    facing: Option<Handle<Object>>,
    #[serde(default)]
    hidden: Vec<Hidden>,
    #[serde(default)]
    back: Option<Back>,
}

#[derive(Clone, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
struct Look {
    layers: u32,
    casts: bool,
    without: String,
}

#[derive(Debug, serde::Serialize, serde::Deserialize)]
struct Hidden {
    part: Handle<Object>,
    was: Look,
    now: Look,
    copy: Option<Handle<Object>>,
    shade: Option<Handle<Object>>,
}

#[derive(Debug, serde::Serialize, serde::Deserialize)]
struct Back {
    body: Handle<Object>,
    joint: Handle<Instance>,
    rest: [f32; 3],
    shift: [f32; 3],
}

fn first_person_layer(index: usize) -> u32 {
    1u32 << (30 - index.min(7))
}

fn release(scene: &mut WorldEdit, seat: &mut Seat) {
    face_camera(scene, &mut seat.facing, None);
    let own = OwnBody::of(scene, seat.rig);
    hide_body(scene, &mut seat.hidden, None, 0, None, own);
    set_back(scene, &mut seat.back, None, 0.0, 0.0);
}

fn rig_name(index: usize) -> String {
    if index == 0 {
        RIG_NAME.to_owned()
    } else {
        format!("{RIG_NAME}{}", index + 1)
    }
}

fn rig_components(target: Option<Handle<Object>>, yaw: f32) -> [BuiltinComponent; 5] {
    [
        BuiltinComponent::CameraRig(CameraRig {
            priority: PRIORITY,
            enabled: target.is_some(),
            ..Default::default()
        }),
        BuiltinComponent::Orbit(Orbit {
            target: target.map(|target| target.id()),
            distance: 12.5,
            min_distance: 0.15,
            max_distance: 100.0,
            pitch: -17.0,
            height: 0.56,
            zoom_action: ZOOM.to_owned(),
            first_person_below: FIRST_PERSON_BELOW,
            zoom_damping: ZOOM_DAMPING,
            ..Default::default()
        }),
        BuiltinComponent::PanTilt(PanTilt {
            yaw,
            pitch: -17.0,
            min_pitch: -83.0,
            max_pitch: 83.0,
            action: LOOK.to_owned(),
            sensitivity: 0.4,
            ..Default::default()
        }),
        BuiltinComponent::CameraCollision(CameraCollision {
            radius: 0.15,
            damping: COLLISION_DAMPING,
            ..Default::default()
        }),
        BuiltinComponent::ImpulseListener(ImpulseListener::default()),
    ]
}

fn facing_yaw(rotation: Quat) -> f32 {
    let forward = rotation * -Vec3::Z;
    (-forward.x).atan2(-forward.z).to_degrees()
}

fn make_rig(
    scene: &mut WorldEdit,
    target: Option<Handle<Object>>,
    name: &str,
) -> Result<Handle<Object>> {
    let yaw = target
        .and_then(|target| {
            scene
                .read()
                .object(target)
                .ok()
                .map(|object| object.transform().rotation)
        })
        .map_or(0.0, facing_yaw);
    let mut spec = asterune_game_core::world_api::Object::empty().named(name);
    for component in rig_components(target, yaw) {
        spec = spec.with(component);
    }
    let root = scene.read().world_root();
    let rig = scene.spawn(spec, root)?;
    scene.instance_mut(rig)?.set_archivable(false)?;
    Ok(rig)
}

fn scene_rig(scene: &WorldEdit, name: &str) -> Result<Option<Handle<Object>>> {
    let read = scene.read();
    let Some(rig) = read.find_first_descendant::<Object>(read.world_root(), name)? else {
        return Ok(None);
    };
    let object = read.object(rig)?;
    let usable = object.component::<CameraRig>().is_ok() && object.component::<Orbit>().is_ok();
    Ok(usable.then_some(rig))
}

fn adopt(
    scene: &mut WorldEdit,
    rig: Handle<Object>,
    target: Option<Handle<Object>>,
) -> Result<Handle<Object>> {
    let yaw = target
        .and_then(|target| {
            scene
                .read()
                .object(target)
                .ok()
                .map(|object| object.transform().rotation)
        })
        .map_or(0.0, facing_yaw);
    if scene.read().object(rig)?.component::<PanTilt>().is_err() {
        let [_, _, pan_tilt, _, _] = rig_components(target, yaw);
        scene.object_mut(rig)?.add_builtin(pan_tilt)?;
    } else if target.is_some() {
        scene
            .component_mut::<PanTilt>(rig)?
            .edit("PanTilt.Yaw", |pan_tilt| pan_tilt.yaw = yaw)?;
    }
    Ok(rig)
}

fn step(mut scene: WorldEdit, time: Res<Time>, mut state: ResMut<CameraState>) -> Result {
    if scene.read().local_player_id().is_none() {
        return Ok(());
    }
    let players = scene.read().local_players();
    let mut kept = Vec::with_capacity(state.seats.len());
    for mut seat in std::mem::take(&mut state.seats) {
        if players.contains(&seat.player) {
            kept.push(seat);
            continue;
        }
        release(&mut scene, &mut seat);
        if scene.read().parent(seat.rig).ok().flatten().is_some() {
            scene.instance_mut(seat.rig)?.destroy()?;
        }
    }
    state.seats = kept;
    let split = players.len() > 1;
    for (index, &player) in players.iter().enumerate() {
        step_seat(&mut scene, &mut state, player, index, split, time.dt())?;
    }
    if split || state.split {
        for (index, &player) in players.iter().enumerate() {
            let mask = if split {
                1u32 << index.min(31)
            } else {
                u32::MAX
            };
            let camera = scene
                .read()
                .player(player)
                .ok()
                .and_then(|player| player.camera());
            if let Some(camera) = camera
                && scene.camera(camera)?.channel_mask() != f64::from(mask)
            {
                scene
                    .camera_mut(camera)?
                    .set_channel_mask(f64::from(mask))?;
            }
        }
    }
    state.split = split;
    Ok(())
}

fn step_seat(
    scene: &mut WorldEdit,
    state: &mut CameraState,
    player: i64,
    index: usize,
    split: bool,
    dt: f32,
) -> Result {
    let primary = index == 0;
    let whose = (!primary).then_some(player);
    let target = {
        let read = scene.read();
        read.player(player)
            .ok()
            .and_then(|player| player.viewed().or_else(|| player.controlled()))
    };
    let alive =
        |scene: &WorldEdit, rig: Handle<Object>| scene.read().parent(rig).ok().flatten().is_some();
    let at = match state.seats.iter().position(|seat| seat.player == player) {
        Some(at) if alive(scene, state.seats[at].rig) => at,
        found => {
            let name = rig_name(index);
            let rig = match scene_rig(scene, &name)? {
                Some(rig) => adopt(scene, rig, target)?,
                None => make_rig(scene, target, &name)?,
            };
            let mut seat = Seat {
                player,
                rig,
                looking: false,
                facing: None,
                hidden: Vec::new(),
                back: None,
            };
            match found {
                Some(at) => {
                    let old = &mut state.seats[at];
                    seat.facing = old.facing.take();
                    seat.hidden = std::mem::take(&mut old.hidden);
                    seat.back = old.back.take();
                    state.seats[at] = seat;
                }
                None => state.seats.push(seat),
            }
            state
                .seats
                .iter()
                .position(|seat| seat.player == player)
                .unwrap_or_default()
        }
    };
    let rig = state.seats[at].rig;
    let on = target.is_some();
    let channels = if split { 1i32 << index.min(30) } else { 1 };
    let current = scene.component::<CameraRig>(rig)?.data().clone();
    if current.enabled != on {
        scene
            .component_mut::<CameraRig>(rig)?
            .edit("CameraRig.Enabled", |rig| rig.enabled = on)?;
    }
    if current.channels != channels {
        scene
            .component_mut::<CameraRig>(rig)?
            .edit("CameraRig.Channels", |rig| rig.channels = channels)?;
    }
    let target_id = target.map(|target| target.id());
    let vr = primary && scene.read().vr().enabled;
    let orbit = scene.component::<Orbit>(rig)?.data().clone();
    if orbit.target != target_id {
        scene
            .component_mut::<Orbit>(rig)?
            .edit("Orbit.Target", |orbit| orbit.target = target_id)?;
    }
    if vr && orbit.distance >= orbit.first_person_below {
        scene
            .component_mut::<Orbit>(rig)?
            .edit("Orbit.Distance", |orbit| orbit.distance = 0.0)?;
    }
    let (low, high) = (
        orbit.min_distance.min(orbit.max_distance),
        orbit.max_distance.max(orbit.min_distance),
    );
    let first_person = vr || orbit.distance.clamp(low, high) < orbit.first_person_below;
    let held = scene
        .read()
        .action(whose, ORBIT)
        .is_some_and(|action| action.held());
    let looking = on && !vr && (first_person || held);
    if looking != state.seats[at].looking {
        scene.set_input_context(whose, LOOK_CONTEXT, looking);
        state.seats[at].looking = looking;
    }
    let controlled = scene
        .read()
        .player(player)
        .ok()
        .and_then(|player| player.controlled());
    let facing = controlled.filter(|_| on && first_person);
    let camera = scene
        .read()
        .player(player)
        .ok()
        .and_then(|player| player.camera());
    let shown = camera.is_some_and(|camera| {
        scene
            .camera(camera)
            .is_ok_and(|camera| camera.live_rig() == Some(rig))
    });
    let seat = &mut state.seats[at];
    face_camera(scene, &mut seat.facing, facing);
    let body = facing.filter(|_| !vr && shown);
    let mut own = OwnBody::of(scene, rig);
    own.arms |= split;
    hide_body(
        scene,
        &mut seat.hidden,
        body,
        first_person_layer(index),
        camera,
        own,
    );
    let seen = body.filter(|_| own.visible);
    set_back(scene, &mut seat.back, seen, own.set_back, dt);
    Ok(())
}

#[derive(Clone, Copy)]
struct OwnBody {
    visible: bool,
    arms: bool,
    shadow: bool,
    set_back: f32,
}

impl OwnBody {
    fn of(scene: &WorldEdit, rig: Handle<Object>) -> Self {
        let read = scene.read();
        let field = |name: &str| read.component_field(rig, FIRST_PERSON_BODY, name).ok();
        let on = |name: &str, default: bool| match field(name) {
            Some(FieldValue::Bool(on)) => on,
            _ => default,
        };
        Self {
            visible: on("Visible", false),
            arms: on("Arms", true),
            shadow: on("Shadow", true),
            set_back: match field("SetBack") {
                Some(FieldValue::Float(metres)) => metres as f32,
                _ => 0.16,
            },
        }
    }
}

fn joints(
    scene: &WorldEdit,
    body: Handle<Object>,
) -> Vec<(Handle<Instance>, Handle<Object>, Handle<Object>)> {
    let read = scene.read();
    read.get_descendants(body)
        .into_iter()
        .filter_map(|joint| {
            let motor = read.motor(joint).ok()?;
            Some((joint, motor.object0()?, motor.object1()?))
        })
        .collect()
}

fn bones(scene: &WorldEdit, body: Handle<Object>, bones: &[&[&str]]) -> Vec<Handle<Object>> {
    let read = scene.read();
    let Ok(body) = read.object(body) else {
        return Vec::new();
    };
    bones
        .iter()
        .filter_map(|names| {
            names
                .iter()
                .find_map(|name| body.find_human_bone((*name).to_owned()).ok().flatten())
        })
        .collect()
}

const NECK: &[&[&str]] = &[&["Neck", "Head"]];
const ARMS: &[&[&str]] = &[
    &["LeftUpperArm", "LeftHand"],
    &["RightUpperArm", "RightHand"],
];

fn listed(first: &str, more: &[String]) -> String {
    let mut names: Vec<&str> = more.iter().map(String::as_str).collect();
    if !first.is_empty() {
        names.insert(0, first);
    }
    names.join(", ")
}

fn worn_look(look: &Renderable) -> Look {
    Look {
        layers: look.visibility_mask,
        casts: look.cast_shadow,
        without: look.hidden_bones.as_deref().unwrap_or_default().to_owned(),
    }
}

fn wear(scene: &mut WorldEdit, part: Handle<Object>, from: &Look, to: &Look) {
    let Ok(mut look) = scene.component_mut::<Renderable>(part) else {
        return;
    };
    if from.layers != to.layers {
        let _ = look.set_visibility_mask(to.layers);
    }
    if from.casts != to.casts {
        let _ = look.set_cast_shadow(to.casts);
    }
    if from.without != to.without {
        let _ = look.set_hidden_bones([to.without.as_str()]);
    }
}

fn hide_body(
    scene: &mut WorldEdit,
    hidden: &mut Vec<Hidden>,
    body: Option<Handle<Object>>,
    layer: u32,
    camera: Option<Handle<Camera>>,
    own: OwnBody,
) {
    let parts: Vec<Handle<Object>> = body
        .map(|body| {
            let read = scene.read();
            let mut parts = read.children_with::<Renderable, Object>(body);
            if let Some(root) = read
                .movement(body)
                .ok()
                .and_then(|movement| movement.root())
                && root != body
            {
                parts.extend(read.children_with::<Renderable, Object>(root));
            }
            parts
        })
        .unwrap_or_default();
    for held in std::mem::take(hidden) {
        if parts.contains(&held.part) {
            hidden.push(held);
            continue;
        }
        wear(scene, held.part, &held.now, &held.was);
        for copy in held.copy.into_iter().chain(held.shade) {
            if let Ok(mut copy) = scene.instance_mut(copy) {
                let _ = copy.destroy();
            }
        }
    }
    if parts.is_empty() {
        return;
    }
    if let Some(camera) = camera
        && let Ok(culling) = scene
            .camera(camera)
            .map(|camera| camera.culling_mask() as u32)
        && culling & layer != 0
    {
        let _ = scene
            .camera_mut(camera)
            .and_then(|mut camera| camera.set_culling_mask(f64::from(culling & !layer)));
    }
    let (mut head, mut arms) = (Vec::new(), Vec::new());
    let (mut neck_names, mut arm_names) = (Vec::new(), Vec::new());
    if (own.visible || !own.arms)
        && let Some(body) = body
    {
        let joints = joints(scene, body);
        let limb = |tops: Vec<Handle<Object>>| {
            let mut limb = tops;
            let mut at = 0;
            while at < limb.len() {
                for (_, above, below) in &joints {
                    if *above == limb[at] && !limb.contains(below) {
                        limb.push(*below);
                    }
                }
                at += 1;
            }
            limb
        };
        let names = |tops: &[Handle<Object>]| -> Vec<String> {
            let read = scene.read();
            tops.iter()
                .filter_map(|bone| Some(read.instance(*bone).ok()?.name().to_owned()))
                .collect()
        };
        let (neck, shoulders) = (bones(scene, body, NECK), bones(scene, body, ARMS));
        neck_names = names(&neck);
        head = limb(neck);
        if !own.arms {
            arm_names = names(&shoulders);
            arms = limb(shoulders);
        }
    }
    for part in parts {
        let Ok(look) = scene
            .component::<Renderable>(part)
            .map(|look| look.data().clone())
        else {
            continue;
        };
        let skinned = scene.component::<Geometry>(part).is_ok_and(|shape| {
            let skin = shape
                .source
                .mesh()
                .and_then(|geometry| geometry.deformation());
            skin.is_some_and(|skin| !skin.bones.is_empty())
        });
        let at = match hidden.iter().position(|held| held.part == part) {
            Some(at) => at,
            None => {
                let was = worn_look(&look);
                hidden.push(Hidden {
                    part,
                    now: was.clone(),
                    was,
                    copy: None,
                    shade: None,
                });
                hidden.len() - 1
            }
        };
        let held = &mut hidden[at];
        let mut wanted = Look {
            layers: layer,
            casts: held.was.casts && own.shadow,
            without: held.was.without.clone(),
        };
        let mut shade = None;
        let armless = listed(&held.was.without, &arm_names);
        if skinned {
            if wanted.casts && !own.arms {
                wanted.casts = false;
                shade = Some(Renderable {
                    visibility_mask: 0,
                    cast_shadow: true,
                    hidden_bones: Some(armless.as_str().into()),
                    ..look.clone()
                });
            }
        } else {
            let armed = arms.contains(&part);
            wanted.casts &= !armed;
            if own.visible && !armed && !head.contains(&part) {
                wanted.layers = held.was.layers;
            }
        }
        if held.now != wanted {
            wear(scene, part, &held.now, &wanted);
            held.now = wanted;
        }
        let drawn = (own.visible && skinned).then(|| Renderable {
            visibility_mask: held.was.layers,
            cast_shadow: false,
            hidden_bones: Some(listed(&armless, &neck_names).into()),
            ..look
        });
        keep_copy(scene, part, "FirstPerson", &mut held.copy, drawn);
        keep_copy(scene, part, "FirstPersonShadow", &mut held.shade, shade);
    }
}

fn keep_copy(
    scene: &mut WorldEdit,
    part: Handle<Object>,
    name: &str,
    copy: &mut Option<Handle<Object>>,
    look: Option<Renderable>,
) {
    let Some(mut look) = look else {
        if let Some(copy) = copy.take()
            && let Ok(mut copy) = scene.instance_mut(copy)
        {
            let _ = copy.destroy();
        }
        return;
    };
    if let Some(copy) = *copy
        && let Ok(drawn) = scene.component::<Renderable>(copy)
    {
        look.stamp = drawn.stamp;
        if *drawn.data() != look
            && let Ok(mut drawn) = scene.component_mut::<Renderable>(copy)
        {
            let _ = drawn.edit("Renderable.Color", |data| *data = look);
        }
        return;
    }
    let Ok(shape) = scene
        .component::<Geometry>(part)
        .map(|shape| shape.data().clone())
    else {
        return;
    };
    let spec = Object::empty()
        .named(name)
        .with(BuiltinComponent::Geometry(shape))
        .with(BuiltinComponent::Renderable(look));
    let made = scene.spawn(spec, part);
    if let Ok(made) = made {
        if let Ok(mut made) = scene.instance_mut(made) {
            let _ = made.set_archivable(false);
        }
        if let Ok(mut made) = scene.object_mut(made) {
            let _ = made.set_local_transform(Transform::IDENTITY);
        }
    }
    *copy = made.ok();
}

fn set_back(
    scene: &mut WorldEdit,
    held: &mut Option<Back>,
    body: Option<Handle<Object>>,
    metres: f32,
    dt: f32,
) {
    if let Some(back) = held.take_if(|back| Some(back.body) != body) {
        place_joint(scene, back.joint, Vec3::from_array(back.rest));
    }
    let Some(body) = body else {
        return;
    };
    let Some((root, neck)) = ({
        let read = scene.read();
        read.movement(body)
            .ok()
            .and_then(|movement| movement.root())
            .zip(bones(scene, body, NECK).first().copied())
    }) else {
        return;
    };
    let back = match held {
        Some(back) => back,
        None => {
            let Some((joint, _, _)) = joints(scene, body)
                .into_iter()
                .find(|(_, above, below)| *above == root && *below != root)
            else {
                return;
            };
            let Ok(rest) = scene.read().motor(joint).map(|motor| motor.c0().position) else {
                return;
            };
            held.insert(Back {
                body,
                joint,
                rest: rest.to_array(),
                shift: [0.0; 3],
            })
        }
    };
    let at = {
        let read = scene.read();
        let (Ok(root), Ok(neck)) = (read.object(root), read.object(neck)) else {
            return;
        };
        let root = root.transform();
        root.rotation.inverse() * (neck.position() - root.position)
    };
    let shift = Vec3::from_array(back.shift);
    let neck = at - shift;
    let wanted = Vec3::new(-neck.x, 0.0, metres - neck.z).clamp_length_max(FURTHEST_BACK);
    let shift = shift.lerp(wanted, 1.0 - (-FOLLOW * dt).exp());
    back.shift = shift.to_array();
    place_joint(scene, back.joint, Vec3::from_array(back.rest) + shift);
}

fn place_joint(scene: &mut WorldEdit, joint: Handle<Instance>, position: Vec3) {
    let Ok(rotation) = scene.read().motor(joint).map(|motor| motor.c0().rotation) else {
        return;
    };
    if let Ok(mut motor) = scene.motor_mut(joint) {
        let _ = motor.set_c0(Transform { position, rotation });
    }
}

fn face_camera(
    scene: &mut WorldEdit,
    was: &mut Option<Handle<Object>>,
    facing: Option<Handle<Object>>,
) {
    if let Some(old) = *was
        && Some(old) != facing
        && let Ok(mut movement) = scene.movement_mut(old)
    {
        let _ = movement.set_face_camera(false);
    }
    *was = None;
    let Some(body) = facing else {
        return;
    };
    let Ok(turned) = scene
        .read()
        .movement(body)
        .map(|movement| movement.face_camera())
    else {
        return;
    };
    if !turned && let Ok(mut movement) = scene.movement_mut(body) {
        let _ = movement.set_face_camera(true);
    }
    *was = Some(body);
}
