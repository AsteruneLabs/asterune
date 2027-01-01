use asterune_game_core::World;
use asterune_game_core::WorldRef;
use asterune_game_core::scripting::ScriptHost;

#[test]
fn reflectance_clamped_and_replicated() {
    let world = WorldRef::new(World::new());
    let host = ScriptHost::new(world.clone(), "Reflectance").unwrap();
    host.run(
        include_str!("../../../tests/places/reflectance-showcase.astra"),
        "reflectance-showcase",
    )
    .unwrap();

    let reflectance = |world: &World, name: &str| {
        world
            .drawables()
            .find(|p| world.node(p.id).unwrap().name == name)
            .unwrap()
            .renderable
            .reflectance
    };
    assert_eq!(reflectance(&world.borrow(), "Plastic 0"), 0.0);
    assert_eq!(reflectance(&world.borrow(), "Plastic 0.5"), 0.5);
    assert_eq!(reflectance(&world.borrow(), "Plastic 1"), 1.0);

    let mut replicated =
        World::new_with_context(asterune_game_core::datamodel::RuntimeContext::Client);
    replicated.instances_mut().use_client_ids();
    let mut publisher = asterune_game_core::world::instance_replica::InstancePublisher::new();
    for (_, batches) in publisher.pass(&world.borrow(), &[1]) {
        for batch in batches {
            let problems =
                replicated.apply_instance_updates(batch.updates, &batch.records, &batch.bytes);
            assert!(problems.is_empty(), "{problems:?}");
        }
    }
    assert_eq!(reflectance(&replicated, "GlossyPlastic 1"), 1.0);
}
