use asterune_game_core::native::{
    App, CoreScript, Res, ResMut, Result, Role, Stage, Time, WorldEdit,
};
use asterune_game_core::vr::{VrButton, VrComfort, VrState};
use asterune_game_core::world_api::{
    BuiltInUI, Color, Folder, Geometry, Handle, Instance, Object, ObjectSpec, Quat, Renderable,
    Shape, Transform, Vec3, WorldError,
};

use super::super::game_ui::tokens::color;
use super::super::preferences;

pub const VR: CoreScript = CoreScript {
    id: "shell/VR",
    package: Some("@asterune/vr"),
    parent: None,
    roles: &[Role::Client],
    install,
    source: include_str!("vr.rs"),
};

pub fn install(app: &mut App) -> Result {
    app.insert_snapshot_resource("core.ShellVR", VrShell::default());
    app.add_system("core.ShellVR", Stage::Render, step)?;
    Ok(())
}

const MENU_HOLD: f32 = 0.45;
const BEAM: Color = color::TEXT;
const PRESSED: Color = color::ACCENT;
const LASER_POINTER: u32 = 1;
const LASER_DUAL: u32 = 2;
const RIGHT_HAND: u32 = 2;

pub fn hides_desktop_hud(vr: &VrState) -> bool {
    vr.enabled
}

pub fn comfort(settings: &serde_json::Value, now: VrComfort) -> VrComfort {
    let text = |key: &str| {
        preferences::value(settings, key)
            .as_str()
            .map(str::to_owned)
    };
    let number = |key: &str| {
        let value = preferences::value(settings, key);
        value
            .as_f64()
            .or_else(|| value.as_str().and_then(|text| text.parse().ok()))
    };
    VrComfort {
        locomotion: u32::from(text("vrLocomotion").as_deref() == Some("teleport")),
        movement_direction: u32::from(text("vrDirection").as_deref() == Some("hand")),
        turn_mode: match text("vrTurn").as_deref() {
            Some("smooth") => 1,
            Some("off") => 2,
            _ => 0,
        },
        snap_turn_degrees: number("vrSnapAngle").unwrap_or(30.0) as f32,
        smooth_turn_degrees_per_second: number("vrTurnSpeed").unwrap_or(120.0) as f32,
        vignette: number("vrVignette").unwrap_or(0.5) as f32,
        seated: preferences::value(settings, "vrSeated").as_bool() == Some(true),
        dominant_hand: if text("vrHand").as_deref() == Some("left") {
            1
        } else {
            RIGHT_HAND
        },
        laser_pointer: match text("vrLaser").as_deref() {
            Some("dual") => LASER_DUAL,
            Some("off") => 0,
            _ => LASER_POINTER,
        },
        controller_models: preferences::value(settings, "vrModels").as_bool() != Some(false),
        ..now
    }
}

#[derive(Clone, Debug, serde::Serialize, serde::Deserialize)]
struct Pointer {
    beam: Handle<Object>,
    dot: Handle<Object>,
    shown: bool,
}

#[derive(Debug, Default, serde::Serialize, serde::Deserialize)]
struct VrShell {
    applied: Option<serde_json::Value>,
    folder: Option<Handle<Folder>>,
    pointers: Vec<Pointer>,
    menu_held_for: f32,
}

fn comfort_preferences(settings: &serde_json::Value) -> serde_json::Value {
    let mut picked = serde_json::Map::new();
    for section in preferences::SECTIONS
        .iter()
        .filter(|section| section.headset)
    {
        for row in section.rows.iter().filter(|row| !row.key.is_empty()) {
            picked.insert(row.key.into(), preferences::value(settings, row.key));
        }
    }
    serde_json::Value::Object(picked)
}

fn step(mut scene: WorldEdit, time: Res<Time>, mut shell: ResMut<VrShell>) -> Result {
    if !scene.vr().enabled {
        if let Some(folder) = shell.folder.take() {
            let _ = scene.destroy(folder);
        }
        shell.pointers.clear();
        shell.applied = None;
        shell.menu_held_for = 0.0;
        return Ok(());
    }

    let wanted = comfort_preferences(scene.read().client_settings());
    if shell.applied.as_ref() != Some(&wanted) {
        let now = scene.vr().comfort;
        scene.set_vr_comfort(comfort(scene.read().client_settings(), now));
        shell.applied = Some(wanted);
    }

    let alive = shell
        .folder
        .is_some_and(|folder| scene.read().parent(folder).ok().flatten().is_some());
    if !alive {
        build(&mut scene, &mut shell)?;
    }
    let frame = scene.vr().frame.clone();
    let comfort = scene.vr().comfort;
    let (origin, turn) = frame.origin;
    let to_world = |(position, rotation): (Vec3, Quat)| {
        (origin + turn * position, (turn * rotation).normalize())
    };
    let laser = comfort.laser_pointer;
    for (index, hand) in frame.hands.iter().enumerate() {
        let Some(pointer) = shell.pointers.get_mut(index) else {
            break;
        };
        let pointing = laser == LASER_DUAL
            || (laser == LASER_POINTER && (index == 1) == (comfort.dominant_hand == RIGHT_HAND));
        let aim = hand.aim.or(hand.grip);
        let target = match (
            pointing,
            hand.grip.is_some(),
            hand.pointer_on_gui,
            hand.pointer_distance,
            aim,
        ) {
            (true, true, true, Some(distance), Some(aim)) => Some((distance, to_world(aim))),
            _ => None,
        };
        let Some((distance, (position, rotation))) = target else {
            if pointer.shown {
                scene
                    .component_mut::<Renderable>(pointer.beam)?
                    .set_transparency(1.0)?;
                scene
                    .component_mut::<Renderable>(pointer.dot)?
                    .set_transparency(1.0)?;
                pointer.shown = false;
            }
            continue;
        };
        let scale = frame.world_scale;
        let pressed = hand.pressed & VrButton::Trigger.bit() != 0;
        let color = if pressed { PRESSED } else { BEAM };
        let thickness = 0.0016 * scale;
        let length = (distance - 0.004 * scale).max(0.0);
        let aim = Transform::new(position, rotation);
        scene
            .component_mut::<Geometry>(pointer.beam)?
            .set_size(Vec3::new(length, thickness, thickness))?;
        scene
            .object_mut(pointer.beam)?
            .set_transform(Transform::new(
                aim.point_to_world(Vec3::new(0.0, 0.0, -length / 2.0)),
                rotation * Quat::from_rotation_y(std::f32::consts::FRAC_PI_2),
            ))?;
        let mut look = scene.component_mut::<Renderable>(pointer.beam)?;
        look.set_color(color)?;
        look.set_transparency(0.55)?;
        let size = if pressed { 0.012 } else { 0.009 } * scale;
        scene
            .component_mut::<Geometry>(pointer.dot)?
            .set_size(Vec3::splat(size))?;
        scene
            .object_mut(pointer.dot)?
            .set_transform(Transform::new(
                aim.point_to_world(Vec3::new(0.0, 0.0, -distance)),
                rotation,
            ))?;
        let mut look = scene.component_mut::<Renderable>(pointer.dot)?;
        look.set_color(color)?;
        look.set_transparency(0.0)?;
        pointer.shown = true;
    }

    let left = &frame.hands[0];
    if left.profile == "ValveIndex" && left.pressed & VrButton::Secondary.bit() != 0 {
        let before = shell.menu_held_for;
        shell.menu_held_for += time.dt();
        if shell.menu_held_for >= MENU_HOLD && before < MENU_HOLD {
            scene.toggle_built_in(BuiltInUI::GameMenu);
            scene.vr_vibrate(0, 0.3, 0.04);
        }
    } else {
        shell.menu_held_for = 0.0;
    }
    Ok(())
}

fn build(scene: &mut WorldEdit, shell: &mut VrShell) -> std::result::Result<(), WorldError> {
    let parent: Handle<Instance> = scene
        .current_camera()
        .map(Handle::upcast)
        .unwrap_or_else(|| scene.world_root());
    let folder: Handle<Folder> = scene.create(parent)?;
    scene.set_name(folder, "VRChrome")?;
    let mut visual =
        |name: String, shape: Shape| -> std::result::Result<Handle<Object>, WorldError> {
            scene.spawn(
                ObjectSpec::preset(shape)
                    .named(name)
                    .visual_only()
                    .shadowless()
                    .material(asterune_game_core::world_api::Material::GLOW)
                    .color(BEAM)
                    .transparency(1.0),
                folder,
            )
        };
    let mut pointers = Vec::new();
    for hand in ["LeftHand", "RightHand"] {
        pointers.push(Pointer {
            beam: visual(format!("{hand}Beam"), Shape::Cylinder)?,
            dot: visual(format!("{hand}Dot"), Shape::Ball)?,
            shown: false,
        });
    }
    shell.folder = Some(folder);
    shell.pointers = pointers;
    Ok(())
}
