use asterune_game_core::WorldRef;
use asterune_game_core::datamodel::RuntimeContext;
use asterune_game_core::enums::MATERIALS;
use asterune_game_core::instance::InstanceComponent;
use asterune_game_core::world_api::{Material, Object};
use asterune_game_core::{CharacterStateType, ScriptHost, World};
use glam::Vec3;

use crate::app::client_scripts::install_native;
use crate::app::state::sound_sync::sound_source;

fn head_sounds(world: &World, player_id: i64) -> Vec<(String, String, u32)> {
    let Some(body) = world.player_body(player_id) else {
        return Vec::new();
    };
    let Some(head) = world.instances().find_first_child(body, "Head", false) else {
        return Vec::new();
    };
    let mut sounds: Vec<_> = world
        .instances()
        .children(head)
        .into_iter()
        .filter_map(|id| {
            let node = world.node(id)?;
            let InstanceComponent::Sound(sound) = &node.component else {
                return None;
            };
            Some((node.name.clone(), sound.sound_id.clone(), sound.play_count))
        })
        .collect();
    sounds.sort();
    sounds
}

fn material(name: &str) -> u8 {
    MATERIALS
        .iter()
        .position(|(candidate, _)| *candidate == name)
        .expect("material") as u8
}

fn floor(world: &WorldRef, name: &str) {
    world.borrow_mut().spawn(
        Object::block()
            .size(Vec3::new(40.0, 1.0, 40.0))
            .at(Vec3::new(0.0, -0.5, 0.0))
            .anchored()
            .material(Material::from_index(material(name))),
    );
}

fn seen(world: &WorldRef, player_id: i64, state: CharacterStateType, velocity: Vec3) {
    let mut world = world.borrow_mut();
    let body = world.player_body(player_id).unwrap();
    assert!(world.set_movement_motion(body, state, velocity));
}

fn lift(world: &WorldRef, player_id: i64, y: f32) {
    let mut world = world.borrow_mut();
    let body = world.player_body(player_id).unwrap();
    let mut pose = world.world_pose(body).unwrap();
    pose.position.y = y;
    world.pivot_object(body, pose).unwrap();
}

fn client(player_id: i64) -> (WorldRef, ScriptHost) {
    let world = WorldRef::new(World::new_with_context(RuntimeContext::Client));
    world.borrow_mut().instances_mut().use_client_ids();
    let host = ScriptHost::new_client(world.clone(), "character sounds").unwrap();
    host.set_local_player_id(player_id);
    world
        .borrow_mut()
        .add_player_with_body(player_id, "Walker", Vec3::ZERO);
    install_native(&mut world.borrow_mut(), true, None).unwrap();
    for _ in 0..5 {
        host.step_simulation(1.0 / 60.0);
    }
    (world, host)
}

#[test]
fn removing_sound_config_releases_observers() {
    let (_world, host) = client(101);
    host.run(
        r#"
            local body = game:GetService("Players").LocalPlayer.Controlled
            local folder = Instance.new("Folder")
            folder.Name = "CharacterSounds"
            folder.Parent = body
            folder:SetAttribute("Volume", 0.5)
            _G.soundConfig = folder
        "#,
        "sound-config",
    )
    .unwrap();
    for _ in 0..3 {
        host.step_simulation(1.0 / 60.0);
    }
    host.run("_G.soundConfig:Destroy()", "remove-config")
        .unwrap();
    for _ in 0..3 {
        host.step_simulation(1.0 / 60.0);
    }
    host.run(
        "game:GetService('Players').LocalPlayer.Controlled:Destroy()",
        "remove-character",
    )
    .unwrap();
    for _ in 0..3 {
        host.step_simulation(1.0 / 60.0);
    }
    let failures: Vec<_> = host
        .drain_logs()
        .into_iter()
        .filter(|log| {
            log.level == asterune_game_core::ScriptLogLevel::Error
                || log.message.contains("cleanup failed")
        })
        .collect();
    assert!(failures.is_empty(), "{failures:?}");
}

#[test]
fn sound_cues_reference_bundled_sounds() {
    let (world, _host) = client(101);
    let sounds = head_sounds(&world.borrow(), 101);
    let names: Vec<&str> = sounds.iter().map(|(name, _, _)| name.as_str()).collect();
    assert_eq!(
        names,
        [
            "Footstep1",
            "Footstep2",
            "Footstep3",
            "FreeFall",
            "Jump",
            "Land",
            "LandHeavy",
            "Swim",
        ],
        "the cues a place is told it can retune have to be the cues that exist"
    );
    for (name, asset, _) in &sounds {
        if name.starts_with("Footstep") {
            assert_eq!(asset, "", "{name} should start empty");
            continue;
        }
        assert!(
            sound_source(asset).is_some(),
            "{name} names {asset}, which does not resolve"
        );
    }
}

#[test]
fn footsteps_follow_floor_and_distance() {
    let (world, host) = client(101);
    floor(&world, "Grass");
    seen(
        &world,
        101,
        CharacterStateType::Running,
        Vec3::new(4.48, 0.0, 0.0),
    );
    for _ in 0..60 {
        host.step_simulation(1.0 / 60.0);
    }
    let steps: u32 = head_sounds(&world.borrow(), 101)
        .iter()
        .filter(|(name, _, _)| name.starts_with("Footstep"))
        .map(|(_, _, count)| count)
        .sum();
    assert!(
        (3..=5).contains(&steps),
        "4.5 m of walking is three or four footfalls, got {steps}"
    );
    assert!(
        head_sounds(&world.borrow(), 101)
            .iter()
            .any(|(name, asset, _)| name.starts_with("Footstep")
                && asset.contains("footstep/grass-")),
        "a character on grass must pick from the grass set"
    );

    let before = steps;
    seen(&world, 101, CharacterStateType::Running, Vec3::ZERO);
    for _ in 0..60 {
        host.step_simulation(1.0 / 60.0);
    }
    let after: u32 = head_sounds(&world.borrow(), 101)
        .iter()
        .filter(|(name, _, _)| name.starts_with("Footstep"))
        .map(|(_, _, count)| count)
        .sum();
    assert_eq!(after, before, "a standing character does not walk");
}

fn footsteps_with_place_settings(stride: Option<f64>) -> Vec<(String, String, u32)> {
    let world = WorldRef::new(World::new_with_context(RuntimeContext::Client));
    world.borrow_mut().instances_mut().use_client_ids();
    let host = ScriptHost::new_client(world.clone(), "character sounds").unwrap();
    host.set_local_player_id(101);
    world
        .borrow_mut()
        .add_player_with_body(101, "Walker", Vec3::ZERO);
    install_native(&mut world.borrow_mut(), true, None).unwrap();

    let stride = stride.map_or_else(String::new, |metres| {
        format!("script:SetAttribute(\"WalkStride\", {metres})")
    });
    host.run(
        &format!(
            r#"
            local script = Instance.new("Folder")
            script.Name = "CharacterSounds"
            script.Parent = game:GetService("Players"):GetPlayers()[1].Controlled
            {stride}
            local folder = Instance.new("Folder", script)
            folder.Name = "Footsteps"
            local grass = Instance.new("Folder", folder)
            grass.Name = "Grass"
            local sound = Instance.new("Sound", grass)
            sound.Asset = "astassetid://boots-on-wet-grass"
            sound.Volume = 0.75
            "#,
        ),
        "footstep overrides",
    )
    .unwrap();

    floor(&world, "Moss");
    for _ in 0..5 {
        host.step_simulation(1.0 / 60.0);
    }
    seen(
        &world,
        101,
        CharacterStateType::Running,
        Vec3::new(4.48, 0.0, 0.0),
    );
    for _ in 0..60 {
        host.step_simulation(1.0 / 60.0);
    }

    head_sounds(&world.borrow(), 101)
        .into_iter()
        .filter(|(name, _, _)| name.starts_with("Footstep"))
        .collect()
}

#[test]
fn place_overrides_footsteps_and_stride() {
    let baseline = footsteps_with_place_settings(None);
    let voices = footsteps_with_place_settings(Some(0.56));
    assert!(
        voices
            .iter()
            .all(|(_, asset, count)| *count == 0 || asset == "astassetid://boots-on-wet-grass"),
        "the place's set replaces the family the material maps to: {voices:?}"
    );

    let default_steps: u32 = baseline.iter().map(|(_, _, count)| count).sum();
    let shorter_steps: u32 = voices.iter().map(|(_, _, count)| count).sum();
    assert!(default_steps > 0, "the baseline must be walking");
    assert!(
        shorter_steps > default_steps,
        "shorter stride produced {shorter_steps} footfalls, default produced {default_steps}"
    );
}

#[test]
fn falling_audio_stops_on_landing() {
    let (world, host) = client(101);
    let head = {
        let world = world.borrow();
        let body = world.player_body(101).unwrap();
        world
            .instances()
            .find_first_child(body, "Head", false)
            .unwrap()
    };
    let playing = |world: &World| {
        world
            .instances()
            .children(head)
            .into_iter()
            .find_map(|id| match &world.node(id)?.component {
                InstanceComponent::Sound(sound) => {
                    (world.node(id)?.name == "FreeFall").then_some(sound.is_playing)
                }
                _ => None,
            })
            .unwrap_or(false)
    };
    seen(&world, 101, CharacterStateType::Running, Vec3::ZERO);
    lift(&world, 101, 100.0);
    host.step_simulation(1.0 / 60.0);
    seen(
        &world,
        101,
        CharacterStateType::Freefall,
        Vec3::new(0.0, -20.0, 0.0),
    );
    for step in 0..30 {
        lift(&world, 101, 100.0 - step as f32 * 2.0);
        host.step_simulation(1.0 / 60.0);
    }
    assert!(playing(&world.borrow()), "falling makes wind");

    lift(&world, 101, 0.0);
    seen(&world, 101, CharacterStateType::Landed, Vec3::ZERO);
    for _ in 0..5 {
        host.step_simulation(1.0 / 60.0);
    }
    assert!(
        !playing(&world.borrow()),
        "the wind ends when the fall does"
    );
}

#[test]
fn place_silences_sound_cue() {
    let (world, host) = client(101);
    seen(&world, 101, CharacterStateType::Jumping, Vec3::ZERO);
    for _ in 0..3 {
        host.step_simulation(1.0 / 60.0);
    }
    let played = |world: &World| {
        head_sounds(world, 101)
            .into_iter()
            .find(|(name, _, _)| name == "Jump")
            .map(|(_, _, count)| count)
            .unwrap_or_default()
    };
    assert_eq!(played(&world.borrow()), 1, "jumping makes a noise");

    let head = {
        let world = world.borrow();
        let body = world.player_body(101).unwrap();
        world
            .instances()
            .find_first_child(body, "Head", false)
            .unwrap()
    };
    let jump = world
        .borrow()
        .instances()
        .find_first_child(head, "Jump", false)
        .unwrap();
    {
        let mut world = world.borrow_mut();
        let node = world.node_mut(jump).unwrap();
        let InstanceComponent::Sound(sound) = &mut node.component else {
            panic!("Jump is a Sound");
        };
        sound.volume = 0.0;
    }
    seen(&world, 101, CharacterStateType::Freefall, Vec3::ZERO);
    host.step_simulation(1.0 / 60.0);
    seen(&world, 101, CharacterStateType::Jumping, Vec3::ZERO);
    for _ in 0..3 {
        host.step_simulation(1.0 / 60.0);
    }
    let world = world.borrow();
    let node = world.node(jump).unwrap();
    let InstanceComponent::Sound(sound) = &node.component else {
        panic!("Jump is a Sound");
    };
    assert_eq!(sound.play_count, 2, "the cue still fires");
    assert_eq!(sound.volume, 0.0, "and the place's silence survives it");
}

#[test]
fn footsteps_follow_animation_markers() {
    use asterune_game_core::animation::{GraphDef, LayerDef, MachineDef, Motion, StateDef};
    use asterune_game_core::instance::{
        AnimationGraphComponent, ClassId, KeyframeComponent, KeyframeMarkerComponent,
        KeyframeSequenceComponent,
    };
    use asterune_game_core::world_api::AnimationTarget;

    let (world, host) = client(101);
    floor(&world, "Grass");
    {
        let mut world = world.borrow_mut();
        let body = world.player_body(101).unwrap();
        let def = GraphDef {
            layers: vec![LayerDef {
                machine: MachineDef {
                    states: vec![StateDef::new("Step", Motion::clip("step"))],
                    ..MachineDef::default()
                },
                ..LayerDef::new("Base")
            }],
            ..GraphDef::default()
        };
        let instances = world.instances_mut();
        let graph = instances.allocate(
            ClassId::AnimationGraph,
            "Steps",
            InstanceComponent::AnimationGraph(AnimationGraphComponent {
                graph: std::sync::Arc::new(def),
            }),
        );
        let clip = instances.allocate(
            ClassId::KeyframeSequence,
            "step",
            InstanceComponent::KeyframeSequence(KeyframeSequenceComponent::default()),
        );
        instances.set_parent(clip, Some(graph)).unwrap();
        for (time, foot) in [
            (0.0, Some("LeftFoot")),
            (0.5, Some("RightFoot")),
            (1.0, None),
        ] {
            let keyframe = instances.allocate(
                ClassId::Keyframe,
                "Keyframe",
                InstanceComponent::Keyframe(KeyframeComponent { time }),
            );
            instances.set_parent(keyframe, Some(clip)).unwrap();
            if let Some(foot) = foot {
                let marker = instances.allocate(
                    ClassId::KeyframeMarker,
                    foot,
                    InstanceComponent::KeyframeMarker(KeyframeMarkerComponent::default()),
                );
                instances.set_parent(marker, Some(keyframe)).unwrap();
            }
        }
        world
            .load_graph(AnimationTarget::Model(body), graph)
            .unwrap();
    }
    seen(
        &world,
        101,
        CharacterStateType::Running,
        Vec3::new(0.5, 0.0, 0.0),
    );
    for _ in 0..120 {
        host.step_simulation(1.0 / 60.0);
    }
    let steps: u32 = head_sounds(&world.borrow(), 101)
        .iter()
        .filter(|(name, _, _)| name.starts_with("Footstep"))
        .map(|(_, _, count)| count)
        .sum();
    assert!((3..=5).contains(&steps), "a footfall a marker, got {steps}");
}
