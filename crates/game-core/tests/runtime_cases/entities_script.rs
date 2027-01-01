use asterune_game_core::World;
use asterune_game_core::system_phase::SystemPhase;

fn frame(world: &mut World, dt: f32) {
    for phase in SystemPhase::ALL {
        world.run_entity_phase(phase, dt);
    }
}

#[test]
fn scripts_make_and_configure_spawners() {
    let world = crate::WorldRef::new(World::new());
    let host = crate::ScriptHost::new(world.clone(), "Test").unwrap();
    host.run(
        r#"
        local cubes = Object.empty({ Geometry { Size = Vector3.new(4, 5, 6) }, EntitySpawner {} })
        local s = cubes:GetComponent(EntitySpawner)
        s.Count = 7
        s.Speed = 2
        s.Spin = 1.5
        s.Lifetime = 3
        s.Enabled = true
        s.Shape = Enum.Shape.Ball
        s.Color = Color.new(1, 0, 0)
        s.EntitySize = Vector3.new(0.25, 0.25, 0.25)
        s.GravityScale = 0.5
        cubes.Parent = world
        assert(s.Count == 7, "Count")
        assert(s.Speed == 2, "Speed")
        assert(s.Spin == 1.5, "Spin")
        assert(s.Lifetime == 3, "Lifetime")
        assert(s.Enabled == true, "Enabled")
        assert(s.Shape == Enum.Shape.Ball, "Shape")
        assert(s.Color == Color.new(1, 0, 0), "Color")
        assert(s.GravityScale == 0.5, "GravityScale")
        assert(s.EntityCount == 0, "EntityCount before a frame")
        assert(not pcall(function() s.EntityCount = 3 end), "EntityCount is read-only")
        s.Count = -1
        assert(s.Count == 0, "Count is at least zero")
        s.Count = 9
        "#,
        "spawner",
    )
    .unwrap();
    let errors: Vec<_> = host.drain_logs().into_iter().map(|l| l.message).collect();
    assert!(errors.is_empty(), "{errors:?}");
    let mut world = world.borrow_mut();
    frame(&mut world, 1.0 / 60.0);
    let (id, settings) = world
        .instances()
        .iter()
        .find_map(|node| Some((node.id, world.object(node.id)?.entity_spawner()?.clone())))
        .expect("the spawner");
    assert_eq!(settings.count, 9);
    assert_eq!(settings.shape, crate::instance::object::Shape::Ball as u8);
    assert_eq!(settings.color, [1.0, 0.0, 0.0]);
    assert_eq!(world.entities().count_for(id), 9);
}

#[test]
fn entity_definition_accepts_only_fixed_size_fields() {
    use asterune_game_core::entities::script::entity_fields;
    use asterune_game_core::entities::storage::FieldKind;
    use asterune_game_core::instance::ecs::evaluate;

    let boid = evaluate(
        "return Component.define({ speed = Component.number(6), flock = Component.integer(), \
         heading = Component.vector3(), mood = Component.enum({ \"Calm\", \"Scared\" }) }, \
         { world = \"Entities\" })",
    )
    .unwrap()
    .named("Boid");
    let fields = entity_fields(&boid).unwrap();
    let kinds: Vec<FieldKind> = fields.iter().map(|f| f.1).collect();
    assert_eq!(
        kinds,
        [
            FieldKind::F32,
            FieldKind::I32,
            FieldKind::Vec3,
            FieldKind::Enum
        ]
    );
    let named = evaluate(
        "return Component.define({ label = Component.string() }, { world = \"Entities\" })",
    )
    .unwrap()
    .named("Label");
    let error = entity_fields(&named).unwrap_err();
    assert!(error.contains("plain fixed-size"), "{error}");
    let builtin =
        evaluate("return Component.define({ x = Component.number() }, { world = \"Entities\" })")
            .unwrap()
            .named("Transform");
    assert!(entity_fields(&builtin).unwrap_err().contains("built-in"));
}
