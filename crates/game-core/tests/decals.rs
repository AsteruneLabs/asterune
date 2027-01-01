use asterune_game_core::World;
use asterune_game_core::WorldRef;
use asterune_game_core::instance::{ClassId, InstanceComponent};
use asterune_game_core::place::{load_place, save_place};
use asterune_game_core::scripting::ScriptHost;

#[test]
fn decal_and_texture_defaults_and_persistence() {
    let world = WorldRef::new(World::new());
    let host = ScriptHost::new(world.clone(), "Decals").unwrap();
    host.run(
        include_str!("../../../tests/places/decals-showcase.astra"),
        "decals-showcase",
    )
    .unwrap();

    let world = world.borrow();
    let values: Vec<_> = world.face_appearances().collect();
    assert_eq!(values.len(), 2);
    let decal = values.iter().find(|(_, _, value)| !value.tiled).unwrap().2;
    assert_eq!(decal.face, 5);
    assert_eq!(decal.texture, "asterune://logo");
    assert_eq!(decal.transparency, 0.1);
    let texture = values.iter().find(|(_, _, value)| value.tiled).unwrap().2;
    assert_eq!(
        [texture.metres_per_tile_u, texture.metres_per_tile_v],
        [2.0, 2.0]
    );

    let json = save_place(world.instances()).unwrap();
    let loaded = load_place(&json).unwrap();
    let loaded_texture = loaded
        .iter()
        .find(|node| matches!(&node.component, InstanceComponent::FaceAppearance(value) if value.tiled))
        .unwrap();
    assert!(
        matches!(&loaded_texture.component, InstanceComponent::FaceAppearance(value) if value.tiled && value.texture == "asterune://logo")
    );

    let mut replica =
        World::new_with_context(asterune_game_core::datamodel::RuntimeContext::Client);
    replica.instances_mut().use_client_ids();
    let mut publisher = asterune_game_core::world::instance_replica::InstancePublisher::new();
    for (_, batches) in publisher.pass(&world, &[1]) {
        for batch in batches {
            let problems =
                replica.apply_instance_updates(batch.updates, &batch.records, &batch.bytes);
            assert!(problems.is_empty(), "{problems:?}");
        }
    }
    drop(world);
    assert_eq!(replica.face_appearances().count(), 2);
}

#[test]
fn decal_rejects_non_part_parent() {
    let mut world = World::new();
    let decal = world.create_instance(ClassId::Decal).unwrap();
    let folder = world.create_instance(ClassId::Folder).unwrap();
    assert!(!world.set_instance_parent(decal, Some(folder)));
    assert!(world.set_instance_parent(decal, None));
}
