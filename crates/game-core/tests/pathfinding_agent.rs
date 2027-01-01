#![cfg(feature = "navigation")]
use asterune_game_core::WorldRef;
use asterune_game_core::reflection::Variant;
use asterune_game_core::{ScriptHost, ScriptLogLevel, World};

fn find_string(world: &World, name: &str) -> Option<String> {
    match world.instances().attribute(world.world_root_id(), name)? {
        Variant::String(value) => Some(value.clone()),
        _ => None,
    }
}

fn find_int(world: &World, name: &str) -> Option<i64> {
    world
        .instances()
        .attribute(world.world_root_id(), name)?
        .as_number()
        .map(|value| value as i64)
}

#[test]
fn pathfinding_showcase_navigates_maze() {
    let world = WorldRef::new(World::new());
    let host = ScriptHost::new(world.clone(), "Pathfinding Agent").unwrap();
    host.run(
        include_str!("../../../tests/places/pathfinding-agent-showcase.astra"),
        "pathfinding-agent-showcase",
    )
    .unwrap();
    host.finish_navigation();

    let report = find_string(&world.borrow(), "PathfindingReport").expect("report exists");
    let (status, count) = report.split_once(':').expect("report is status:count");
    assert_eq!(status, "Success", "agent found a path around the walls");
    let count: usize = count.parse().expect("waypoint count parses");
    assert!(
        count > 2,
        "path detours around the maze ({count} waypoints)"
    );

    let marker_count = || {
        world
            .borrow()
            .instances()
            .iter()
            .filter(|n| n.name.starts_with("Waypoint "))
            .count()
    };
    assert_eq!(marker_count(), count, "every waypoint is drawn as a marker");

    let root_pos = |world: &World| {
        let id = world
            .instances()
            .iter()
            .find(|n| n.name == "RootPart")
            .map(|n| n.id)
            .unwrap();
        world.world_pose(id).unwrap().position
    };
    assert!(
        world
            .borrow()
            .drawables()
            .any(|p| world.borrow().node(p.id).unwrap().name == "Shell"),
        "showcase draws the mannequin"
    );
    let start_pos = root_pos(&world.borrow());

    let mut max_x = start_pos.x;
    for _ in 0..(12 * 60) {
        host.step_with_world(1.0 / 60.0);
        let position = root_pos(&world.borrow());
        assert!(position.is_finite(), "agent position stays finite");
        assert!(
            position.x.abs() < 19.6 && position.z.abs() < 12.6,
            "agent stays on the arena"
        );
        max_x = max_x.max(position.x);
    }

    assert!(
        max_x > 5.6,
        "agent walked east toward Goal B (reached x={max_x})"
    );
    assert!(
        find_int(&world.borrow(), "PathfindingTraversals").unwrap_or(0) >= 1,
        "agent completed at least one goal-to-goal traversal"
    );
    assert!(
        !host
            .drain_logs()
            .iter()
            .any(|log| matches!(log.level, ScriptLogLevel::Error)),
        "no script errors logged"
    );
}
