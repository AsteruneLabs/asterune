use super::*;

fn part(world: &mut World, water: bool) -> u64 {
    let id = world.spawn(
        asterune_game_core::world_api::Object::block()
            .anchored()
            .size(Vec3::splat(8.0))
            .at(Vec3::ZERO),
    );
    if water {
        let object = world.object_mut(id).unwrap();
        object.renderable.as_mut().unwrap().material = MATERIAL_WATER;
        object.collider.as_mut().unwrap().material = MATERIAL_WATER;
    }
    id
}

#[test]
fn part_watch_filters_unrelated_writes() {
    let mut world = World::new();
    let water = part(&mut world, true);
    let other = part(&mut world, false);
    let mut watch = PartWatch::default();
    let is_water = |object: &asterune_game_core::instance::object::ObjectComponent| {
        object
            .collider
            .as_ref()
            .is_some_and(|collider| collider.material == MATERIAL_WATER)
    };
    assert!(watch.changed(&world, None, true, is_water));
    watch.watch([water]);
    assert!(!watch.changed(&world, None, true, is_water));

    {
        let mut at = world.world_pose(other).unwrap();
        at.position += Vec3::X;
        world
            .set_object_world_frame(other, "Transform", at)
            .unwrap();
    }
    assert!(!watch.changed(&world, None, true, is_water));
    {
        let object = world.object_mut(other).unwrap();
        object.renderable.as_mut().unwrap().material = MATERIAL_WATER;
        if let Some(collider) = object.collider.as_mut() {
            collider.material = MATERIAL_WATER;
        }
    }
    assert!(watch.changed(&world, None, true, is_water));
    watch.watch([water, other]);
    {
        let object = world.object_mut(other).unwrap();
        object.renderable.as_mut().unwrap().material = 0;
        if let Some(collider) = object.collider.as_mut() {
            collider.material = 0;
        }
    }
    assert!(watch.changed(&world, None, true, is_water));
    watch.watch([water]);
    assert!(!watch.changed(&world, None, true, is_water));

    world.delete_objects(&[water]);
    assert!(watch.changed(&world, None, true, is_water));
}

#[test]
fn pose_insensitive_watch_ignores_part_motion() {
    let mut world = World::new();
    let id = part(&mut world, true);
    let mut watch = PartWatch::default();
    let any_part = |_: &asterune_game_core::instance::object::ObjectComponent| true;
    assert!(watch.changed(&world, Some(ComponentKind::Renderable), false, any_part));
    watch.watch([id]);
    assert!(!watch.changed(&world, Some(ComponentKind::Renderable), false, any_part));

    let mut at = world.world_pose(id).unwrap();
    at.position += Vec3::X * 5.0;
    world.set_object_world_frame(id, "Transform", at).unwrap();
    assert!(!watch.changed(&world, Some(ComponentKind::Renderable), false, any_part));

    world
        .object_mut(id)
        .unwrap()
        .renderable
        .as_mut()
        .unwrap()
        .material = 1;
    assert!(watch.changed(&world, Some(ComponentKind::Renderable), false, any_part));
}

#[test]
fn water_queries_track_motion_material_and_place_changes() {
    let mut world = World::new();
    let id = part(&mut world, true);
    let mut scenery = crate::app::state::sections::Scenery::default();
    let resources = &mut scenery.resources;
    assert!(resources.submerged_water(&world, Vec3::ZERO).is_some());
    {
        let mut at = world.world_pose(id).unwrap();
        at.position = Vec3::X * 20.0;
        world.set_object_world_frame(id, "Transform", at).unwrap();
    }
    assert!(resources.submerged_water(&world, Vec3::ZERO).is_none());
    assert!(resources.submerged_water(&world, Vec3::X * 20.0).is_some());
    {
        let object = world.object_mut(id).unwrap();
        object.renderable.as_mut().unwrap().material = 0;
        if let Some(collider) = object.collider.as_mut() {
            collider.material = 0;
        }
    }
    assert!(resources.submerged_water(&world, Vec3::X * 20.0).is_none());
    {
        let object = world.object_mut(id).unwrap();
        object.renderable.as_mut().unwrap().material = MATERIAL_WATER;
        if let Some(collider) = object.collider.as_mut() {
            collider.material = MATERIAL_WATER;
        }
    }
    assert!(resources.submerged_water(&world, Vec3::X * 20.0).is_some());
    world.try_set_instance_parent(id, None).unwrap();
    assert!(resources.submerged_water(&world, Vec3::X * 20.0).is_none());

    let mut replacement = World::new();
    let same_id = part(&mut replacement, true);
    assert_eq!(same_id, id);
    scenery.forget_place();
    assert!(
        scenery
            .resources
            .submerged_water(&replacement, Vec3::ZERO)
            .is_some()
    );
}

#[test]
fn missing_variant_warning_fires_once_after_delay() {
    let mut world = World::new();
    let worn = part(&mut world, false);
    world
        .object_mut(worn)
        .unwrap()
        .renderable
        .as_mut()
        .unwrap()
        .material_variant = Some("Cloth".into());
    let mut missing = MissingVariants::default();
    let start = Instant::now();
    let at = |seconds: f32| start + Duration::from_secs_f32(seconds);
    let unresolved = || vec!["Cloth".to_owned(), "Gone".to_owned()];
    assert!(missing.due(&world, unresolved(), at(0.0)).is_empty());
    assert!(missing.due(&world, unresolved(), at(1.0)).is_empty());
    let told = missing.due(&world, unresolved(), at(3.0));
    assert!(told.len() == 1 && told[0].contains("Cloth"), "{told:?}");
    for later in [4.0, 9.0] {
        assert!(missing.due(&world, unresolved(), at(later)).is_empty());
    }

    let mut late = MissingVariants::default();
    assert!(late.due(&world, unresolved(), at(0.0)).is_empty());
    assert!(late.due(&world, Vec::new(), at(1.0)).is_empty());
    assert!(late.due(&world, unresolved(), at(3.0)).is_empty());
}

#[test]
fn water_hides_sky_from_below_waves_only() {
    let mut world = World::new();
    part(&mut world, true);
    let mut scenery = SceneResources::default();
    let mut hidden = |height: f32| {
        let eye = Vec3::Y * height;
        let water = scenery.submerged_water(&world, eye).unwrap();
        water.hides_sky(eye)
    };
    assert_eq!(hidden(3.98), 0.0);
    assert_eq!(hidden(3.0), 1.0);
}
