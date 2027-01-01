use asterune_game_core::instance::terrain::TerrainMaterial;
use asterune_game_core::terrain::landscape;
use asterune_game_core::world::World;
use glam::{IVec2, Vec3};

fn world_with_ground() -> World {
    let mut world = World::new();
    let terrain = world.terrain_mut().expect("every place has terrain");
    let half = IVec2::splat(40);
    landscape::flat(&mut terrain.field, -half, half, 2.0, TerrainMaterial::GRASS);
    world
}

#[test]
fn loose_part_settles_on_terrain() {
    let mut world = world_with_ground();
    let id = world.spawn(
        asterune_game_core::world_api::Object::block()
            .size(Vec3::splat(0.5))
            .at(Vec3::new(2.5, 7.5, 2.5)),
    );
    for _ in 0..(4 * 60) {
        world.step(1.0 / 60.0);
    }
    let rested = world.world_pose(id).unwrap().position.y;
    assert!(
        (rested - 2.25).abs() < 0.056,
        "rests on the ground at 2, centre {rested}"
    );
    assert!(world.terrain_physics_body_count() > 0);
}
