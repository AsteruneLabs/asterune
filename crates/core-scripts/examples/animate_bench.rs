use std::time::Instant;

use asterune_core_scripts::native::DEFAULTS;
use asterune_game_core::WorldRef;
use asterune_game_core::datamodel::RuntimeContext;
use asterune_game_core::native::{App, Role};
use asterune_game_core::scripting::ScriptHost;
use asterune_game_core::world::World;
use asterune_game_core::world_api::Vec3;

fn no_game(_: &mut App) -> asterune_game_core::native::Result {
    Ok(())
}

fn main() {
    let world = WorldRef::new(World::new_with_context(RuntimeContext::Client));
    let bodies: Vec<_> = (0..100)
        .map(|i| {
            let at = Vec3::new(
                (i % 10) as f32 * 4.0 - 20.0,
                0.0,
                (i / 10) as f32 * 4.0 - 20.0,
            );
            world
                .borrow_mut()
                .add_body(&format!("Npc{i}"), at, true)
                .unwrap()
        })
        .collect();
    world
        .borrow_mut()
        .install_game(Role::Client, DEFAULTS, no_game)
        .unwrap();
    let host = ScriptHost::new_client(world.clone(), "Bench").unwrap();
    let dt = 1.0 / 60.0;
    let frame = |host: &ScriptHost| {
        {
            let mut world = world.borrow_mut();
            for body in bodies.iter().step_by(2) {
                let mut pose = world.world_pose(*body).unwrap();
                pose.position += Vec3::X * 4.0 * dt;
                world.pivot_object(*body, pose).unwrap();
            }
        }
        let started = Instant::now();
        host.step(dt);
        started.elapsed().as_secs_f64() * 1e3
    };
    for _ in 0..60 {
        frame(&host);
    }
    let animated = bodies
        .iter()
        .filter(|body| {
            let target = asterune_game_core::world_api::AnimationTarget::Model(**body);
            let world = world.borrow();
            !world.playing_graphs_on(target).is_empty()
                || !world.playing_tracks_on(target).is_empty()
        })
        .count();
    assert_eq!(animated, bodies.len(), "every body plays its animations");
    let median = |mut samples: Vec<f64>| {
        samples.sort_by(f64::total_cmp);
        samples[samples.len() / 2]
    };
    let ms = median((0..240).map(|_| frame(&host)).collect());
    println!("100 animated bodies (50 walking), client frame {ms:>8.3} ms");
    world.borrow_mut().set_networked(true);
    let networked = |host: &ScriptHost| {
        let ms = frame(host);
        let started = Instant::now();
        let changes = world.borrow_mut().graph_changes();
        assert!(
            changes.is_empty(),
            "NPCs are animated by each client, not sent"
        );
        ms + started.elapsed().as_secs_f64() * 1e3
    };
    for _ in 0..60 {
        networked(&host);
    }
    let ms = median((0..240).map(|_| networked(&host)).collect());
    println!("the same, networked (and looking for changes to send) {ms:>8.3} ms");
    world.borrow_mut().set_networked(false);
    {
        let mut world = world.borrow_mut();
        let graphs: Vec<_> = world
            .animations()
            .active_graphs()
            .map(|(id, _)| id)
            .collect();
        let mut scene = asterune_game_core::world_api::WorldEdit::new(&mut world);
        for id in graphs {
            for (name, value) in [
                ("LookWeight", 1.0),
                ("LookX", 30.0),
                ("LookY", 2.0),
                ("LookZ", 0.0),
            ] {
                scene.set_graph_parameter(id, name, value).unwrap();
            }
        }
    }
    for _ in 0..60 {
        frame(&host);
    }
    let ms = median((0..240).map(|_| frame(&host)).collect());
    println!("the same, alone, every head looking at a point {ms:>8.3} ms");
    {
        use asterune_game_core::{VrFrameInput, VrHandInput};
        let hand = |x: f32| VrHandInput {
            connected: true,
            grip: Some((
                Vec3::new(x, 1.1, -0.4),
                asterune_game_core::world_api::Quat::IDENTITY,
            )),
            fingers: Some([0.2, 0.9, 0.5, 0.3, 0.1]),
            ..VrHandInput::default()
        };
        host.set_vr_device(Some("Bench Headset"));
        host.set_vr_frame(VrFrameInput {
            head: Some((
                Vec3::new(0.0, 1.6, 0.0),
                asterune_game_core::world_api::Quat::IDENTITY,
            )),
            hands: [hand(-0.2), hand(0.2)],
            world_scale: 1.0,
            ..VrFrameInput::default()
        });
    }
    for _ in 0..60 {
        frame(&host);
    }
    let shown = world.borrow().instances().find_first_child(
        world.borrow().world_root_id(),
        "LeftHand",
        false,
    );
    assert!(shown.is_some(), "the hands show");
    let ms = median((0..240).map(|_| frame(&host)).collect());
    println!("the same, with a headset showing both hands {ms:>8.3} ms");
}
