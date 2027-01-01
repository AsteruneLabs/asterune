use asterune_game_core::instance::ClassId;
use asterune_game_core::native::{App, CoreScript, ResMut, Result, Role, Stage, WorldEdit};
use asterune_game_core::world_api::{
    Color, Handle, MaterialVariant, Object, Renderable, WorldError,
};

pub const SCRIPT: CoreScript = CoreScript {
    id: "player/VRHands",
    package: Some("@asterune/vr"),
    parent: None,
    roles: &[Role::Client],
    install,
    source: include_str!("vr_hands.rs"),
};

pub const HAND_SCENES: [(&str, &str); 2] = [
    ("@asterune/vr:Hands/Left", "LeftHand"),
    ("@asterune/vr:Hands/Right", "RightHand"),
];

pub const HAND_VARIANT: &str = "VRHand";

pub fn install(app: &mut App) -> Result {
    app.insert_snapshot_resource("core.VRHands", VrHands::default());
    app.add_system("core.VRHands", Stage::Update, step)?;
    Ok(())
}

#[derive(Debug, Default, serde::Serialize, serde::Deserialize)]
struct VrHands {
    hands: Option<[Handle<Object>; 2]>,
    color: Option<[f32; 3]>,
}

fn step(mut scene: WorldEdit, mut hands: ResMut<VrHands>) -> Result {
    let wanted = scene.vr().enabled && scene.vr().comfort.controller_models;
    let live = hands
        .hands
        .is_some_and(|made| made.iter().all(|hand| scene.read().is_a::<Object>(*hand)));
    if !wanted || !live {
        if let Some(made) = hands.hands.take() {
            for hand in made {
                let _ = scene.instance_mut(hand).and_then(|mut hand| hand.destroy());
            }
        }
        hands.color = None;
    }
    if !wanted {
        return Ok(());
    }
    if hands.hands.is_none() {
        hand_variant(&mut scene)?;
        let root = scene.read().world_root();
        let mut made = Vec::with_capacity(2);
        for (key, name) in HAND_SCENES {
            let hand = scene.instantiate_scene(key, Some(root), None)?;
            let hand = scene
                .read()
                .cast::<Object>(hand)
                .ok_or(WorldError::Refused {
                    operation: "player/VRHands",
                    reason: format!("{key}'s root is not an Object"),
                })?;
            scene.set_name(hand, name)?;
            made.push(hand);
        }
        hands.hands = Some([made[0], made[1]]);
    }
    let color = Color::from_array(scene.vr().comfort.hand_color);
    if hands.color != Some(color.to_array())
        && let Some(made) = hands.hands
    {
        for hand in made {
            if let Some(mesh) = scene.read().find_first_child::<Object>(hand, "Mesh")? {
                scene.component_mut::<Renderable>(mesh)?.set_color(color)?;
            }
        }
        hands.color = Some(color.to_array());
    }
    Ok(())
}

fn hand_variant(scene: &mut WorldEdit) -> Result {
    let materials = scene.read().required_service(ClassId::Materials)?;
    if scene
        .read()
        .find_first_child::<MaterialVariant>(materials, HAND_VARIANT)?
        .is_some()
    {
        return Ok(());
    }
    let variant: Handle<MaterialVariant> = scene.create(materials)?;
    scene.set_name(variant, HAND_VARIANT)?;
    let mut look = scene.material_variant_mut(variant)?;
    look.set_roughness(0.48)?;
    look.set_subsurface(0.35)?;
    look.set_subsurface_color(Color::new(0.75, 0.85, 1.0))?;
    look.set_sheen(1.0)?;
    look.set_sheen_color(Color::new(0.85, 0.92, 1.0))?;
    look.set_sheen_roughness(0.3)?;
    look.set_emissive_color(Color::new(0.55, 0.62, 0.8))?;
    look.set_emissive_strength(0.06)?;
    Ok(())
}
