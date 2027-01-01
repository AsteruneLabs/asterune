use asterune_runtime::instance::terrain::tiles::{HeightSample, HeightTile, Tile, TileKey};
use asterune_runtime::instance::{ClassId, InstanceComponent};
use asterune_runtime::{World, text_metrics};

#[test]
fn disabled_terrain_preserves_records() {
    let mut world = World::new();
    assert!(
        world.terrain_id().is_none(),
        "no default Terrain without the module"
    );
    let root = world.world_root_id();
    let arena = world.instances_mut();
    let id = arena.allocate(
        ClassId::Terrain,
        "Terrain",
        InstanceComponent::Terrain(Box::default()),
    );
    arena.set_parent(id, Some(root)).unwrap();
    let mut tile = HeightTile::empty();
    tile.set(
        0,
        HeightSample {
            height: 2.0,
            ..HeightSample::NONE
        },
    );
    tile.settle();
    let key = TileKey::Height { z: 0, x: 0 };
    let tile = Some(Tile::Height(std::sync::Arc::new(tile)));
    let field = &mut world.terrain_mut().expect("the authored Terrain").field;
    field.put(key, tile.clone(), None);
    assert!(world.ground().is_none(), "nothing is meshed");
    let kept = world.terrain().unwrap().field.tile(&key);
    assert_eq!(kept, tile, "its ground is kept");
}

#[test]
fn runtime_without_ui_estimates_text_without_fonts() {
    assert_eq!(
        text_metrics::measure_text("WWWW", 20.0, f32::INFINITY),
        [40.0, 26.0]
    );
    assert_eq!(text_metrics::grapheme_prefix("e\u{301}", 1), 1);
    assert!(text_metrics::GuiFontFace::DEFAULT.bytes().is_empty());
}

#[test]
fn pathfinding_requires_navigation_module() {
    let world = World::new();
    assert!(world.data_model.get_service(ClassId::Navigation).is_none());
}
