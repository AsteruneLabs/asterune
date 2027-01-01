use std::collections::HashMap;
use std::sync::Arc;

use glam::{Quat, Vec3};

use super::*;
use asterune_runtime::instance::object::Shape;

fn block(id: u64, center: Vec3, size: Vec3) -> PrimitiveCollider {
    PrimitiveCollider::new(Some(id), center, Quat::IDENTITY, size, Shape::Block, None)
}

fn shaped(id: u64, center: Vec3, size: Vec3, shape: Shape) -> PrimitiveCollider {
    let mut collider = PrimitiveCollider::new(Some(id), center, Quat::IDENTITY, size, shape, None);
    collider.climbable = shape == Shape::Truss;
    collider
}

fn ground() -> PrimitiveCollider {
    block(1, Vec3::new(0.0, -0.28, 0.0), Vec3::new(56.0, 0.56, 56.0))
}

fn snapshot(colliders: Vec<PrimitiveCollider>) -> NavSnapshot {
    NavSnapshot {
        colliders: Arc::new(colliders),
        ..NavSnapshot::default()
    }
}

fn actions(result: &NavResult) -> Vec<NavAction> {
    result
        .waypoints
        .iter()
        .map(|waypoint| waypoint.action)
        .collect()
}

fn passes_above(result: &NavResult, x_range: (f32, f32), z_range: (f32, f32), height: f32) -> bool {
    result.waypoints.windows(2).any(|pair| {
        (0..=20).any(|step| {
            let point = pair[0].position.lerp(pair[1].position, step as f32 / 20.0);
            point.x > x_range.0
                && point.x < x_range.1
                && point.z > z_range.0
                && point.z < z_range.1
                && point.y > height
        })
    })
}

#[test]
fn flat_path_avoids_wall() {
    let world = snapshot(vec![
        ground(),
        block(2, Vec3::new(0.0, 5.0, 0.0), Vec3::new(2.0, 10.0, 40.0)),
    ]);
    let result = find_path(
        &world,
        Vec3::new(-20.0, 0.0, 0.0),
        Vec3::new(20.0, 0.0, 0.0),
        &NavAgent::default(),
    );
    assert_eq!(result.status, NavStatus::Success);
    assert!(result.waypoints.len() >= 3, "{:?}", result.waypoints);
    assert!(result.waypoints.iter().all(|w| w.position.y.abs() < 0.5));
    assert!(result.waypoints.iter().any(|w| w.position.z.abs() > 20.0));
    assert!(first_blocked(&world, &NavAgent::default(), &result.waypoints, 0).is_none());
}

#[test]
fn path_climbs_stairs_to_platform_and_stays_on_bridge() {
    let mut colliders = vec![ground()];
    for step in 0..6 {
        let top = 0.42 * (step + 1) as f32;
        colliders.push(block(
            10 + step,
            Vec3::new(-1.12 + 0.56 * step as f32, top * 0.5, 0.0),
            Vec3::new(0.56, top, 3.36),
        ));
    }
    colliders.push(block(
        30,
        Vec3::new(8.96, 2.38, 0.0),
        Vec3::new(14.0, 0.28, 3.36),
    ));
    let world = snapshot(colliders);
    let agent = NavAgent {
        can_jump: false,
        ..NavAgent::default()
    };
    let up = find_path(
        &world,
        Vec3::new(-8.4, 0.0, 0.0),
        Vec3::new(14.0, 2.52, 0.0),
        &agent,
    );
    assert_eq!(up.status, NavStatus::Success, "{up:?}");
    assert!((up.waypoints.last().unwrap().position.y - 2.52).abs() < 0.14);
    let under = find_path(
        &world,
        Vec3::new(8.4, 0.0, -8.4),
        Vec3::new(8.4, 0.0, 8.4),
        &agent,
    );
    assert_eq!(under.status, NavStatus::Success, "{under:?}");
    assert!(
        !passes_above(&under, (-28.0, 28.0), (-28.0, 28.0), 0.28),
        "{under:?}"
    );
    let along = find_path(
        &world,
        Vec3::new(4.2, 2.52, 0.0),
        Vec3::new(15.4, 2.52, 0.0),
        &agent,
    );
    assert_eq!(along.status, NavStatus::Success, "{along:?}");
    assert!(
        along
            .waypoints
            .iter()
            .all(|w| (w.position.y - 2.52).abs() < 0.14),
        "{along:?}"
    );
}

#[test]
fn ledge_traversal_requires_jump() {
    let world = snapshot(vec![
        ground(),
        block(2, Vec3::new(8.4, 0.56, 0.0), Vec3::new(8.4, 1.12, 8.4)),
    ]);
    let goal = Vec3::new(9.8, 1.12, 0.0);
    let jumper = find_path(
        &world,
        Vec3::new(-2.8, 0.0, 0.0),
        goal,
        &NavAgent::default(),
    );
    assert_eq!(jumper.status, NavStatus::Success, "{jumper:?}");
    assert!(actions(&jumper).contains(&NavAction::Jump), "{jumper:?}");
    let walker = find_path(
        &world,
        Vec3::new(-2.8, 0.0, 0.0),
        goal,
        &NavAgent {
            can_jump: false,
            ..NavAgent::default()
        },
    );
    assert_ne!(walker.status, NavStatus::Success, "{walker:?}");
    let down = find_path(
        &world,
        goal,
        Vec3::new(-2.8, 0.0, 0.0),
        &NavAgent {
            can_jump: false,
            ..NavAgent::default()
        },
    );
    assert_eq!(down.status, NavStatus::Success, "{down:?}");
    assert!(actions(&down).contains(&NavAction::Fall), "{down:?}");
}

#[test]
fn truss_traversal_requires_climb() {
    let world = snapshot(vec![
        ground(),
        block(2, Vec3::new(20.0, 10.0, 0.0), Vec3::new(12.0, 20.0, 12.0)),
        shaped(
            3,
            Vec3::new(13.0, 10.0, 0.0),
            Vec3::new(2.0, 20.0, 2.0),
            Shape::Truss,
        ),
    ]);
    let goal = Vec3::new(20.0, 20.0, 0.0);
    let climber = NavAgent {
        can_climb: true,
        ..NavAgent::default()
    };
    let result = find_path(&world, Vec3::new(-10.0, 0.0, 0.0), goal, &climber);
    assert_eq!(result.status, NavStatus::Success, "{result:?}");
    assert!(actions(&result).contains(&NavAction::Climb), "{result:?}");
    let result = find_path(
        &world,
        Vec3::new(-10.0, 0.0, 0.0),
        goal,
        &NavAgent::default(),
    );
    assert_ne!(result.status, NavStatus::Success, "{result:?}");
}

#[test]
fn agent_area_costs_exclude_infinite_routes() {
    let mut world = snapshot(vec![
        ground(),
        block(2, Vec3::new(0.0, 1.4, -8.82), Vec3::new(0.56, 2.8, 15.96)),
        block(3, Vec3::new(0.0, 1.4, 4.62), Vec3::new(0.56, 2.8, 7.56)),
        block(4, Vec3::new(0.0, 1.4, 13.44), Vec3::new(0.56, 2.8, 6.72)),
    ]);
    world.areas.push(NavArea {
        part: 99,
        center: Vec3::new(0.0, 0.56, 0.0),
        rotation: Quat::IDENTITY,
        half: Vec3::new(1.12, 1.4, 0.84),
        label: "Mud".into(),
        pass_through: false,
    });
    let start = Vec3::new(-5.6, 0.0, 0.0);
    let finish = Vec3::new(5.6, 0.0, 0.0);
    let cheap = find_path(&world, start, finish, &NavAgent::default());
    assert_eq!(cheap.status, NavStatus::Success);
    assert!(
        cheap.waypoints.iter().any(|w| w.label == "Mud"),
        "{cheap:?}"
    );
    let avoid = NavAgent {
        costs: HashMap::from([("Mud".to_owned(), f32::INFINITY)]),
        ..NavAgent::default()
    };
    let around = find_path(&world, start, finish, &avoid);
    assert_eq!(around.status, NavStatus::Success, "{around:?}");
    assert!(
        around.waypoints.iter().all(|w| w.label != "Mud"),
        "{around:?}"
    );
    assert!(
        around.waypoints.iter().any(|w| w.position.z > 7.0),
        "{around:?}"
    );
}

#[test]
fn discounted_areas_can_make_longer_route_cheaper() {
    let mut world = snapshot(vec![ground()]);
    world.areas.push(NavArea {
        part: 99,
        center: Vec3::new(0.0, 2.0, 10.0),
        rotation: Quat::IDENTITY,
        half: Vec3::new(25.0, 5.0, 3.0),
        label: "Express".into(),
        pass_through: false,
    });
    let agent = NavAgent {
        costs: HashMap::from([("Express".into(), 0.1)]),
        ..NavAgent::default()
    };
    let result = find_path(
        &world,
        Vec3::new(-20.0, 0.0, 0.0),
        Vec3::new(20.0, 0.0, 0.0),
        &agent,
    );
    assert_eq!(result.status, NavStatus::Success);
    assert!(
        result
            .waypoints
            .iter()
            .any(|waypoint| waypoint.label == "Express"),
        "the cheaper lane is worth the detour: {result:?}"
    );
}

#[test]
fn pass_through_modifier_opens_door() {
    let world_with = |pass_through: bool| {
        let mut world = snapshot(vec![
            ground(),
            block(2, Vec3::new(0.0, 5.0, -52.0), Vec3::new(2.0, 10.0, 100.0)),
            block(3, Vec3::new(0.0, 5.0, 52.0), Vec3::new(2.0, 10.0, 100.0)),
            block(4, Vec3::new(0.0, 5.0, 0.0), Vec3::new(2.0, 10.0, 4.0)),
        ]);
        world.areas.push(NavArea {
            part: 4,
            center: Vec3::new(0.0, 5.0, 0.0),
            rotation: Quat::IDENTITY,
            half: Vec3::new(1.0, 5.0, 2.0),
            label: "Door".into(),
            pass_through,
        });
        world
    };
    let start = Vec3::new(-10.0, 0.0, 0.0);
    let finish = Vec3::new(10.0, 0.0, 0.0);
    let agent = NavAgent {
        radius: 1.0,
        ..NavAgent::default()
    };
    assert_ne!(
        find_path(&world_with(false), start, finish, &agent).status,
        NavStatus::Success
    );
    let open = find_path(&world_with(true), start, finish, &agent);
    assert_eq!(open.status, NavStatus::Success, "{open:?}");
}

#[test]
fn navigation_link_bridges_gap() {
    let mut world = snapshot(vec![
        block(1, Vec3::new(-30.0, -1.0, 0.0), Vec3::new(20.0, 2.0, 20.0)),
        block(2, Vec3::new(30.0, -1.0, 0.0), Vec3::new(20.0, 2.0, 20.0)),
    ]);
    let start = Vec3::new(-30.0, 0.0, 0.0);
    let finish = Vec3::new(30.0, 0.0, 0.0);
    assert_ne!(
        find_path(&world, start, finish, &NavAgent::default()).status,
        NavStatus::Success
    );
    world.links.push(NavLink {
        from: Vec3::new(-22.0, 0.0, 0.0),
        to: Vec3::new(22.0, 0.0, 0.0),
        label: "Zipline".into(),
        bidirectional: false,
    });
    let result = find_path(&world, start, finish, &NavAgent::default());
    assert_eq!(result.status, NavStatus::Success, "{result:?}");
    let custom = result
        .waypoints
        .iter()
        .find(|w| w.action == NavAction::Custom)
        .expect("a Custom waypoint");
    assert_eq!(custom.label, "Zipline");
    assert_ne!(
        find_path(&world, finish, start, &NavAgent::default()).status,
        NavStatus::Success
    );
    let afraid = NavAgent {
        costs: HashMap::from([("Zipline".to_owned(), f32::INFINITY)]),
        ..NavAgent::default()
    };
    assert_ne!(
        find_path(&world, start, finish, &afraid).status,
        NavStatus::Success
    );
}

#[test]
fn new_wall_blocks_existing_path() {
    let open = snapshot(vec![ground()]);
    let agent = NavAgent::default();
    let result = find_path(
        &open,
        Vec3::new(-20.0, 0.0, 0.0),
        Vec3::new(20.0, 0.0, 0.0),
        &agent,
    );
    assert_eq!(result.status, NavStatus::Success);
    let walled = snapshot(vec![
        ground(),
        block(2, Vec3::new(0.0, 5.0, 0.0), Vec3::new(2.0, 10.0, 40.0)),
    ]);
    assert_eq!(
        first_blocked(&walled, &agent, &result.waypoints, 0),
        Some(2)
    );
    assert!(first_blocked(&open, &agent, &result.waypoints, 0).is_none());
}

#[test]
fn spacing_adds_waypoints_along_straight_run() {
    let world = snapshot(vec![ground()]);
    let agent = NavAgent {
        spacing: Some(4.0),
        ..NavAgent::default()
    };
    let result = find_path(
        &world,
        Vec3::new(-20.0, 0.0, 0.0),
        Vec3::new(20.0, 0.0, 0.0),
        &agent,
    );
    assert_eq!(result.status, NavStatus::Success);
    assert!(result.waypoints.len() >= 10, "{}", result.waypoints.len());
    for pair in result.waypoints.windows(2) {
        assert!(pair[0].position.distance(pair[1].position) <= 4.0 + 1e-3);
    }
}

#[test]
fn wall_thinner_than_column_still_stops_thin_agent() {
    let world = snapshot(vec![
        ground(),
        block(2, Vec3::new(11.2, 1.4, 0.0), Vec3::new(0.028, 3.92, 16.8)),
    ]);
    let agent = NavAgent {
        radius: 0.028,
        ..NavAgent::default()
    };
    let result = find_path(
        &world,
        Vec3::new(9.24, 0.0, 0.0),
        Vec3::new(13.16, 0.0, 0.0),
        &agent,
    );
    assert_eq!(result.status, NavStatus::Success, "{result:?}");
    assert!(
        result.waypoints.iter().any(|w| w.position.z.abs() > 8.4),
        "{result:?}"
    );
}
