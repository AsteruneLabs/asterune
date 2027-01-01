use asterune_game_core::WorldRef;
use asterune_game_core::datamodel::RuntimeContext;
use asterune_game_core::instance::InstanceId;
use asterune_game_core::native::Role;
use asterune_game_core::scripting::ScriptHost;
use asterune_game_core::world::World;
use asterune_game_core::world_api::{AnimationTarget, GraphId, Vec3};

use super::DEFAULTS;
use crate::test_support::no_game;

const PLAYER: i64 = 42;
const DT: f32 = 1.0 / 60.0;

fn client() -> (WorldRef, ScriptHost) {
    let world = WorldRef::new(World::new_with_context(RuntimeContext::Client));
    world
        .borrow_mut()
        .add_player_with_body(PLAYER, "Dancer", Vec3::ZERO);
    world.borrow_mut().set_local_player_id(Some(PLAYER));
    world
        .borrow_mut()
        .install_game(Role::Client, DEFAULTS, no_game)
        .unwrap();
    let host = ScriptHost::new_client(world.clone(), "Animate").unwrap();
    host.set_local_player_id(PLAYER);
    (world, host)
}

pub(crate) fn graphs_on(world: &World, model: InstanceId) -> Vec<GraphId> {
    world
        .animations()
        .active_graphs()
        .filter(|(_, graph)| graph.is_playing() && graph.target() == AnimationTarget::Model(model))
        .map(|(id, _)| id)
        .collect()
}

pub(crate) fn playing_on(world: &World, model: InstanceId) -> String {
    let Some(id) = graphs_on(world, model).first().copied() else {
        return String::new();
    };
    let runtime = world.animations().graph(id).unwrap().runtime();
    (0..runtime.layer_count())
        .rev()
        .filter_map(|layer| runtime.state(layer))
        .find(|state| *state != "None")
        .unwrap_or_default()
        .to_owned()
}

fn parameter(world: &WorldRef, model: InstanceId, name: &str) -> f32 {
    let world = world.borrow();
    let id = graphs_on(&world, model)[0];
    world
        .animations()
        .graph(id)
        .unwrap()
        .runtime()
        .get(name)
        .unwrap()
}

fn playing(world: &WorldRef) -> String {
    let world = world.borrow();
    let body = world.player_body(PLAYER).expect("a body");
    playing_on(&world, body)
}

fn steps(host: &ScriptHost, count: usize) {
    for _ in 0..count {
        host.step(DT);
    }
}

fn body(world: &WorldRef) -> InstanceId {
    world.borrow().player_body(PLAYER).expect("a body")
}

fn shift(world: &WorldRef, host: &ScriptHost, model: InstanceId, velocity: Vec3, frames: usize) {
    for _ in 0..frames {
        {
            let mut world = world.borrow_mut();
            let mut pose = world.world_pose(model).unwrap();
            pose.position += velocity * DT;
            world.pivot_object(model, pose).unwrap();
        }
        host.step(DT);
    }
}

pub(crate) fn walk(
    world: &WorldRef,
    host: &ScriptHost,
    model: InstanceId,
    speed: f32,
    frames: usize,
) {
    shift(world, host, model, Vec3::X * speed, frames);
}

#[test]
fn body_idles_walks_and_emotes() {
    let (world, host) = client();
    steps(&host, 16);
    assert_eq!(playing(&world), "Idle", "standing idles");
    walk(&world, &host, body(&world), 16.0, 20);
    assert_eq!(playing(&world), "Walk", "moving walks");
    let fast = parameter(&world, body(&world), "Speed");
    assert!(
        (fast - 16.0).abs() < 2.0,
        "the walk keeps up with the body: Speed {fast}"
    );
    steps(&host, 30);
    assert_eq!(playing(&world), "Idle");
    host.fire_player_chatted(PLAYER, "/e wave");
    steps(&host, 8);
    assert_eq!(playing(&world), "Wave", "/e wave plays the wave emote");
    steps(&host, 120);
    assert_eq!(playing(&world), "Idle", "a wave plays once");
    host.fire_player_chatted(PLAYER, "/e dance");
    steps(&host, 8);
    assert!(
        playing(&world).starts_with("Dance"),
        "/e dance dances, got {}",
        playing(&world)
    );
    walk(&world, &host, body(&world), 16.0, 20);
    assert_eq!(playing(&world), "Walk", "moving ends a dance");
}

#[test]
fn astra_plays_emote_through_player() {
    let (world, host) = client();
    steps(&host, 16);
    host.run_internal(
        r#"
        game:GetService("Players").LocalPlayer:PlayEmote("wave")
        "#,
        "play-emote",
    )
    .unwrap();
    steps(&host, 8);
    assert_eq!(playing(&world), "Wave");
}

#[test]
fn body_jumps_falls_and_lands() {
    let (world, host) = client();
    steps(&host, 16);
    let model = body(&world);
    shift(&world, &host, model, Vec3::Y * 12.0, 6);
    assert_eq!(playing(&world), "Jump", "rising is a jump");
    shift(&world, &host, model, Vec3::Y * -12.0, 30);
    assert_eq!(playing(&world), "Fall", "then falling");
    steps(&host, 30);
    assert_eq!(playing(&world), "Idle", "and standing again once it stops");
}

#[test]
fn dance_reselects_clip_each_cycle() {
    let (world, host) = client();
    steps(&host, 16);
    host.fire_player_chatted(PLAYER, "/e dance2");
    let mut seen = std::collections::BTreeSet::new();
    for _ in 0..60 {
        steps(&host, 20);
        assert_eq!(playing(&world), "Dance2", "it dances on");
        seen.insert(parameter(&world, body(&world), "DanceVariant") as i32);
    }
    assert!(seen.len() >= 2, "more than one of a, b and c: {seen:?}");
}

#[test]
fn held_object_follows_hand() {
    use asterune_game_core::world_api::{NamedClass, Object, Quat, Transform, Weld, WorldEdit};
    let at = Transform {
        position: Vec3::new(0.0, 0.0, -0.3),
        rotation: Quat::IDENTITY,
    };
    for welded in [false, true] {
        let world = WorldRef::new(World::new());
        let (hand, item) = {
            let mut world = world.borrow_mut();
            world.add_floor();
            world.add_player_with_body(PLAYER, "Holder", Vec3::ZERO);
            world.set_local_player_id(Some(PLAYER));
            world.install_game(Role::Solo, DEFAULTS, no_game).unwrap();
            let mut scene = WorldEdit::new(&mut world);
            let body = scene.read().player(PLAYER).unwrap().controlled().unwrap();
            let hand = scene
                .read()
                .object(body)
                .unwrap()
                .find_human_bone("RightHand".to_owned())
                .unwrap()
                .unwrap();
            let item = Object::block().named("Item").size(Vec3::new(0.1, 0.1, 0.6));
            let item = if welded {
                scene.spawn(item, body).unwrap()
            } else {
                scene.spawn(item.anchored(), hand).unwrap()
            };
            let held = scene.read().object(hand).unwrap().transform() * at;
            scene.object_mut(item).unwrap().pivot_to(held).unwrap();
            if welded {
                let weld = scene.spawn(Weld::named("Grip"), item).unwrap();
                let mut link = scene.part_link_mut(weld).unwrap();
                link.set_object0(Some(hand)).unwrap();
                link.set_object1(Some(item)).unwrap();
            }
            (hand, item)
        };
        let mut host = crate::test_support::Bare(world.clone(), Role::Solo);
        let frames = || {
            let world = world.borrow();
            let read = asterune_game_core::world_api::WorldRead::new(&world);
            let hand = read.object(hand).unwrap().transform();
            (
                hand.position,
                (hand.inverse() * read.object(item).unwrap().transform()).position,
            )
        };
        host.frames(16);
        let (rest, _) = frames();
        WorldEdit::new(&mut world.borrow_mut()).play_emote(PLAYER, "wave");
        host.frames(40);
        let (raised, held) = frames();
        assert!(raised.distance(rest) > 0.2, "the wave moved the hand");
        assert!(
            held.distance(at.position) < 0.03,
            "welded {welded}: held at {held}"
        );
    }
}

#[test]
fn respawn_resets_animation_graph() {
    let (world, host) = client();
    steps(&host, 8);
    let old = body(&world);
    world.borrow_mut().instances_mut().destroy(old).unwrap();
    steps(&host, 2);
    assert!(
        graphs_on(&world.borrow(), old).is_empty(),
        "the old body's graph stops with it"
    );
    {
        let mut world = world.borrow_mut();
        let fresh = world.add_body("Dancer", Vec3::ZERO, false).unwrap();
        world.control(PLAYER, Some(fresh)).unwrap();
    }
    steps(&host, 8);
    assert_eq!(
        playing(&world),
        "Idle",
        "a new body boots into its own graph"
    );
}

const OWN_GRAPH: &str = r#"
    local graph = Instance.new("AnimationGraph")
    graph.GraphData = [[{"parameters":[{"name":"Wave","kind":"trigger"}],
        "layers":[{"name":"Base","machine":{"states":[{"name":"Custom","motion":{"kind":"clip","clip":"clip://character/wave"}}],"entry":"Custom"}}]}]]
    graph.Parent = game:GetService("Players").LocalPlayer.Controlled
"#;

#[test]
fn body_uses_custom_animation_graph() {
    let (world, host) = client();
    steps(&host, 4);
    host.run_internal(OWN_GRAPH, "own-graph").unwrap();
    steps(&host, 12);
    assert_eq!(playing(&world), "Custom", "the body's own graph plays");
    assert_eq!(
        graphs_on(&world.borrow(), body(&world)).len(),
        1,
        "in place of the character's"
    );
    host.fire_player_chatted(PLAYER, "/e wave");
    steps(&host, 1);
    assert_eq!(parameter(&world, body(&world), "Wave"), 1.0, "fired");
    steps(&host, 1);
    assert_eq!(
        parameter(&world, body(&world), "Wave"),
        0.0,
        "and let go when nothing takes it"
    );
}

#[test]
fn restart_preserves_playback_and_held_controls() {
    use asterune_game_core::input::{InputEvent, KEYBOARD};
    use asterune_game_core::restore::WorldSnapshot;

    let (world, host) = client();
    steps(&host, 8);
    host.dispatch_input(InputEvent {
        input_type: KEYBOARD,
        state: 0,
        key_code: 119,
        position: Vec3::ZERO,
        delta: Vec3::ZERO,
    });
    let model = body(&world);
    walk(&world, &host, model, 16.0, 20);
    assert_eq!(playing(&world), "Walk");
    let before: Vec<(GraphId, f32)> = {
        let world = world.borrow();
        world
            .animations()
            .active_graphs()
            .map(|(id, graph)| (id, graph.runtime().progress(0).unwrap_or(0.0)))
            .collect()
    };
    let bytes = world.borrow().capture().unwrap().to_bytes().unwrap();
    drop(host);
    let (restored, report) = World::restore(
        WorldSnapshot::from_bytes(&bytes).unwrap(),
        Role::Client,
        DEFAULTS,
        no_game,
    )
    .unwrap();
    for id in ["core.Animate", "core.ControlModule", "core.CharacterSounds"] {
        assert!(
            report.restored.iter().any(|restored| restored == id),
            "{id}: {report:?}"
        );
    }
    let world = WorldRef::new(restored);
    let host = ScriptHost::new_client(world.clone(), "Animate").unwrap();
    host.set_local_player_id(PLAYER);
    walk(&world, &host, model, 16.0, 10);
    assert_eq!(
        playing_on(&world.borrow(), model),
        "Walk",
        "the walk carries on"
    );
    let after: Vec<GraphId> = world
        .borrow()
        .animations()
        .active_graphs()
        .map(|(id, _)| id)
        .collect();
    for (id, progress) in &before {
        let now = world
            .borrow()
            .animations()
            .graph(*id)
            .and_then(|graph| graph.runtime().progress(0));
        assert!(
            now.is_some_and(|now| now > *progress),
            "graph {id:?} is kept across the restart and plays on"
        );
    }
    assert_eq!(
        after.len(),
        before.len(),
        "no graph is started again: {before:?} -> {after:?}"
    );
    assert!(
        world.borrow().control_intent().direction.z > 0.9,
        "the held key still walks"
    );
}

pub(crate) fn add_npc(world: &WorldRef, name: &str) -> InstanceId {
    world
        .borrow_mut()
        .add_body(name, Vec3::new(6.0, 0.0, 0.0), true)
        .unwrap()
}

#[test]
fn remote_body_plays_replicated_animation() {
    for astra in [false, true] {
        let (world, host) = if astra {
            crate::astra_twins_tests::client_overriding(&["@asterune/character/Client/Animate"])
        } else {
            client()
        };
        const OTHER: i64 = 7;
        world
            .borrow_mut()
            .add_player_with_body(OTHER, "Other", Vec3::new(6.0, 0.0, 0.0));
        let theirs = world.borrow().player_body(OTHER).unwrap();
        world.borrow_mut().set_networked(true);
        let me = world.borrow().local_player_id().unwrap();
        let mine = world.borrow().player_body(me).unwrap();
        walk(&world, &host, mine, 6.0, 20);
        assert_eq!(playing_on(&world.borrow(), mine), "Walk", "astra {astra}");
        assert!(
            graphs_on(&world.borrow(), theirs).is_empty(),
            "another player's body is not animated here (astra {astra})"
        );
        let sent = world.borrow_mut().graph_changes();
        assert_eq!(sent.len(), 1, "astra {astra}: {sent:?}");
        assert_eq!(sent[0].target, mine);
        assert!(sent[0].source.is_some());
        let mut update = sent[0].clone();
        update.target = theirs;
        world.borrow_mut().apply_graph_updates(vec![update]);
        steps(&host, 4);
        assert_eq!(playing_on(&world.borrow(), theirs), "Walk", "astra {astra}");
        assert_eq!(
            graphs_on(&world.borrow(), theirs).len(),
            1,
            "one graph: what they send (astra {astra})"
        );
    }
}

#[test]
fn npc_animation_tracks_movement() {
    let (world, host) = client();
    let npc = add_npc(&world, "Guard");
    steps(&host, 12);
    assert_eq!(
        playing_on(&world.borrow(), npc),
        "Idle",
        "a standing NPC idles"
    );
    walk(&world, &host, npc, 8.0, 40);
    assert_eq!(
        playing_on(&world.borrow(), npc),
        "Walk",
        "a moving NPC walks"
    );
    steps(&host, 40);
    assert_eq!(
        playing_on(&world.borrow(), npc),
        "Idle",
        "and idles again when it stops"
    );
    assert_eq!(
        playing_on(&world.borrow(), body(&world)),
        "Idle",
        "the local body is animated beside it"
    );
}

#[test]
fn npc_custom_animation_skips_default_animator() {
    let (world, host) = client();
    let npc = add_npc(&world, "Puppet");
    world
        .borrow_mut()
        .instances_mut()
        .set_attribute(
            npc,
            "NoDefaultAnimate",
            asterune_game_core::reflection::Variant::Bool(true),
        )
        .unwrap();
    walk(&world, &host, npc, 8.0, 30);
    assert_eq!(playing_on(&world.borrow(), npc), "", "nothing plays on it");
}

#[test]
fn swim_returns_to_idle_on_ground() {
    use asterune_game_core::world_api::CharacterStateType;
    for astra in [false, true] {
        let (world, host) = if astra {
            crate::astra_twins_tests::client_overriding(&["@asterune/character/Client/Animate"])
        } else {
            client()
        };
        let me = world.borrow().local_player_id().unwrap();
        let model = world.borrow().player_body(me).unwrap();
        for (state, expected) in [
            (CharacterStateType::Swimming, "Swim"),
            (CharacterStateType::Running, "Idle"),
        ] {
            assert!(
                world
                    .borrow_mut()
                    .set_movement_motion(model, state, Vec3::ZERO)
            );
            steps(&host, 24);
            assert_eq!(
                playing_on(&world.borrow(), model),
                expected,
                "astra {astra}"
            );
        }
    }
}

#[test]
fn jump_animation_continues_until_landing() {
    use asterune_game_core::world_api::Object;
    for astra in [false, true] {
        let (world, host) = if astra {
            crate::astra_twins_tests::client_overriding(&["@asterune/character/Client/Animate"])
        } else {
            client()
        };
        world.borrow_mut().spawn(
            Object::block()
                .size(Vec3::new(40.0, 1.0, 40.0))
                .at(Vec3::new(0.0, -0.5, 0.0))
                .anchored(),
        );
        for _ in 0..60 {
            host.step_with_world(DT);
        }
        let me = world.borrow().local_player_id().unwrap();
        let model = world.borrow().player_body(me).unwrap();
        let grounded = |world: &WorldRef| {
            let world = world.borrow();
            let movement = world.movement_in(model).unwrap_or(model);
            world
                .controller_motion(movement)
                .is_some_and(|motor| motor.grounded)
        };
        assert!(grounded(&world), "it stands on the floor (astra {astra})");
        let mut seen = Vec::new();
        let mut landed = None;
        for frame in 0..90 {
            world.borrow_mut().set_jump(frame < 3);
            host.step_with_world(DT);
            seen.push(playing_on(&world.borrow(), model));
            if frame > 3 && landed.is_none() && grounded(&world) {
                landed = Some(frame);
            }
        }
        let landed = landed.expect("it lands");
        let mut air = seen[..landed].to_vec();
        air.dedup();
        if air.first().is_some_and(|state| state == "Idle") {
            air.remove(0);
        }
        assert_eq!(
            air,
            ["Jump", "Fall"],
            "astra {astra}: the jump plays through: {seen:?}"
        );
        let mut recovery = seen[landed + 1..].to_vec();
        recovery.dedup();
        assert_eq!(recovery, ["Land", "Idle"], "astra {astra}: {seen:?}");
    }
}

#[test]
fn jump_apex_preserves_airborne_state() {
    let (world, host) = client();
    steps(&host, 16);
    let model = body(&world);
    shift(&world, &host, model, Vec3::Y * 12.0, 6);
    assert_eq!(playing(&world), "Jump");
    shift(&world, &host, model, Vec3::ZERO, 4);
    assert_ne!(
        parameter(&world, model, "Mode"),
        0.0,
        "hanging at the top is not landing"
    );
    shift(&world, &host, model, Vec3::Y * -12.0, 20);
    assert_eq!(playing(&world), "Fall");
    steps(&host, 6);
    assert_eq!(playing(&world), "Land");
    steps(&host, 20);
    assert_eq!(playing(&world), "Idle");
}

#[test]
fn walk_animation_stops_with_body() {
    use asterune_game_core::world_api::Object;
    for astra in [false, true] {
        let (world, host) = if astra {
            crate::astra_twins_tests::client_overriding(&["@asterune/character/Client/Animate"])
        } else {
            client()
        };
        world.borrow_mut().spawn(
            Object::block()
                .size(Vec3::new(400.0, 1.0, 400.0))
                .at(Vec3::new(0.0, -0.5, 0.0))
                .anchored(),
        );
        for _ in 0..30 {
            host.step_with_world(DT);
        }
        let me = world.borrow().local_player_id().unwrap();
        let model = world.borrow().player_body(me).unwrap();
        let speed = |world: &WorldRef| {
            let world = world.borrow();
            let movement = world.movement_in(model).unwrap_or(model);
            world
                .controller_motion(movement)
                .map_or(0.0, |motor| motor.velocity.length())
        };
        world.borrow_mut().move_character(Vec3::X, false).unwrap();
        for _ in 0..40 {
            host.step_with_world(DT);
        }
        assert_eq!(playing_on(&world.borrow(), model), "Walk", "astra {astra}");
        world
            .borrow_mut()
            .move_character(Vec3::ZERO, false)
            .unwrap();
        let mut stopped = None;
        let mut seen = Vec::new();
        for frame in 0..30 {
            host.step_with_world(DT);
            seen.push(playing_on(&world.borrow(), model));
            if stopped.is_none() && speed(&world) < 0.01 {
                stopped = Some(frame);
            }
        }
        let stopped = stopped.expect("it stops");
        assert!(
            seen[stopped + 1..].iter().all(|state| state == "Idle"),
            "astra {astra}: it idles once it stops (frame {stopped}): {seen:?}"
        );
    }
}

#[test]
fn fixed_facing_supports_directional_walk() {
    use asterune_game_core::world_api::{Object, Quat, WorldEdit};
    for astra in [false, true] {
        let (world, host) = if astra {
            crate::astra_twins_tests::client_overriding(&["@asterune/character/Client/Animate"])
        } else {
            client()
        };
        world.borrow_mut().spawn(
            Object::block()
                .size(Vec3::new(400.0, 1.0, 400.0))
                .at(Vec3::new(0.0, -0.5, 0.0))
                .anchored(),
        );
        for _ in 0..30 {
            host.step_with_world(DT);
        }
        let me = world.borrow().local_player_id().unwrap();
        let model = world.borrow().player_body(me).unwrap();
        {
            let mut world = world.borrow_mut();
            let mut scene = WorldEdit::new(&mut world);
            let body = scene.read().player(me).unwrap().controlled().unwrap();
            scene
                .movement_mut(body)
                .unwrap()
                .set_auto_rotate(false)
                .unwrap();
        }
        let part = |name: &str| {
            let world = world.borrow();
            let instances = world.instances();
            instances
                .walk_descendants(model)
                .find(|id| instances.get(*id).unwrap().name == name)
                .unwrap()
        };
        let (root, hips, chest) = (part("RootPart"), part("Torso"), part("UpperChest"));
        let facing = world.borrow().world_pose(root).unwrap().rotation;
        let walk = |angle: f32| {
            let way = facing * Quat::from_rotation_y(angle.to_radians()) * Vec3::NEG_Z;
            world.borrow_mut().move_character(way, false).unwrap();
            for _ in 0..40 {
                host.step_with_world(DT);
            }
            let mut swing = [(f32::MAX, f32::MIN); 2];
            for _ in 0..60 {
                host.step_with_world(DT);
                let world = world.borrow();
                for (swing, part) in swing.iter_mut().zip([hips, chest]) {
                    let ahead =
                        facing.inverse() * world.world_pose(part).unwrap().rotation * Vec3::NEG_Z;
                    let left = (-ahead.x).atan2(-ahead.z).to_degrees();
                    *swing = (swing.0.min(left), swing.1.max(left));
                }
            }
            let left = swing.map(|(low, high)| (low + high) / 2.0);
            assert_eq!(playing_on(&world.borrow(), model), "Walk");
            (left, parameter(&world, model, "Backwards"))
        };
        let ([hips_ahead, chest_ahead], _) = walk(0.0);
        for (angle, hips_turn, back) in [
            (45.0, 45.0, false),
            (90.0, 90.0, false),
            (-90.0, -90.0, false),
            (180.0, 0.0, true),
            (135.0, -45.0, true),
        ] {
            let ([hips, chest], backwards) = walk(angle);
            let case = format!("astra {astra}, {angle}°");
            assert!(
                (hips - hips_ahead - hips_turn).abs() < 6.0,
                "{case}: hips {hips}"
            );
            assert!((chest - chest_ahead).abs() < 6.0, "{case}: chest {chest}");
            assert_eq!(backwards == 1.0, back, "{case}: Backwards {backwards}");
        }
    }
}
