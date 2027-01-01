use super::*;

fn part(world: &mut World, anchored: bool) -> u64 {
    let spec = asterune_runtime::world_api::Object::block()
        .size(Vec3::splat(8.0))
        .at(Vec3::ZERO);
    world.spawn(if anchored { spec.anchored() } else { spec })
}

fn update(cache: &mut LightOccluderCache, world: &World, prioritize: bool) -> Arc<[LightOccluder]> {
    cache.update(world, &world.primitive_colliders(), prioritize)
}

fn of(occluders: &[LightOccluder], id: u64) -> &LightOccluder {
    occluders
        .iter()
        .find(|occluder| occluder.collider.object == Some(id))
        .unwrap()
}

#[test]
fn unchanged_and_cosmetic_writes_share_snapshot() {
    let mut world = World::new();
    let id = part(&mut world, true);
    let mut cache = LightOccluderCache::default();
    let original = update(&mut cache, &world, false);
    assert!(Arc::ptr_eq(&original, &update(&mut cache, &world, false)));

    world
        .object_mut(id)
        .unwrap()
        .renderable
        .as_mut()
        .unwrap()
        .color = [1.0, 0.0, 0.0, 1.0];
    assert!(Arc::ptr_eq(&original, &update(&mut cache, &world, false)));

    {
        let mut at = world.world_pose(id).unwrap();
        at.position = Vec3::X * 12.0;
        world.set_object_world_frame(id, "Transform", at).unwrap();
    }
    let moved = update(&mut cache, &world, false);
    assert!(!Arc::ptr_eq(&original, &moved));
    assert_eq!(of(&original, id).collider.position, Vec3::ZERO);
    assert_eq!(of(&moved, id).collider.position, Vec3::X * 12.0);
    assert!(Arc::ptr_eq(&moved, &update(&mut cache, &world, false)));
}

#[test]
fn membership_and_quality_changes_rebuild_occluders() {
    let mut world = World::new();
    let fixed = part(&mut world, true);
    let moving = part(&mut world, false);
    let mut cache = LightOccluderCache::default();
    let low = update(&mut cache, &world, false);
    assert_eq!(low.len(), 1);
    assert_eq!(of(&low, fixed).opacity, 1.0);

    let high = update(&mut cache, &world, true);
    assert_eq!(high.len(), 2);
    assert_eq!(of(&high, moving).opacity, 1.0);

    world
        .object_mut(fixed)
        .unwrap()
        .renderable
        .as_mut()
        .unwrap()
        .transparency = 1.0;
    let hidden = update(&mut cache, &world, true);
    assert_eq!(hidden.len(), 1);
    assert!(
        hidden
            .iter()
            .all(|entry| entry.collider.object != Some(fixed))
    );
    world
        .object_mut(fixed)
        .unwrap()
        .renderable
        .as_mut()
        .unwrap()
        .transparency = 0.5;
    assert_eq!(of(&update(&mut cache, &world, true), fixed).opacity, 0.5);

    world
        .object_mut(fixed)
        .unwrap()
        .renderable
        .as_mut()
        .unwrap()
        .cast_shadow = false;
    assert_eq!(update(&mut cache, &world, true).len(), 1);
    world
        .object_mut(fixed)
        .unwrap()
        .renderable
        .as_mut()
        .unwrap()
        .cast_shadow = true;
    {
        let object = world.object_mut(fixed).unwrap();
        object.renderable.as_mut().unwrap().material = MATERIAL_WATER;
        if let Some(collider) = object.collider.as_mut() {
            collider.material = MATERIAL_WATER;
        }
    }
    assert_eq!(update(&mut cache, &world, true).len(), 1);
    world.delete_objects(&[moving]);
    assert!(update(&mut cache, &world, true).is_empty());
    let added = part(&mut world, true);
    let rebuilt = update(&mut cache, &world, false);
    assert_eq!(rebuilt.len(), 1);
    assert_eq!(of(&rebuilt, added).opacity, 1.0);
    world.try_set_instance_parent(added, None).unwrap();
    assert!(update(&mut cache, &world, false).is_empty());
}

#[test]
fn moving_viewmodel_keeps_snapshot() {
    let mut world = World::new();
    let wall = part(&mut world, true);
    let held = part(&mut world, true);
    let look = |world: &mut World, layer| {
        let object = world.object_mut(held).unwrap();
        object.renderable.as_mut().unwrap().render_layer = layer;
    };
    look(&mut world, RENDER_LAYER_VIEWMODEL);
    let mut cache = LightOccluderCache::default();
    let before = update(&mut cache, &world, true);
    assert_eq!(of(&before, wall).opacity, 1.0);
    let mut at = world.world_pose(held).unwrap();
    at.position = Vec3::X * 12.0;
    world.set_object_world_frame(held, "Transform", at).unwrap();
    assert!(Arc::ptr_eq(&before, &update(&mut cache, &world, true)));

    look(&mut world, 0);
    let dropped = update(&mut cache, &world, true);
    assert_eq!(of(&dropped, held).collider.position, Vec3::X * 12.0);
}

#[test]
fn mesh_cells_survive_unrelated_writes_and_follow_geometry_changes() {
    let mut world = World::new();
    let mesh_id = part(&mut world, true);
    let other = part(&mut world, true);
    let mut mesh = asterune_runtime::instance::geometry::EditableMesh::new();
    mesh.positions = vec![Vec3::ZERO, Vec3::X, Vec3::Z];
    mesh.add_face(&[0, 1, 2]);
    world
        .object_mut(mesh_id)
        .unwrap()
        .geometry
        .as_mut()
        .unwrap()
        .source = asterune_runtime::instance::object::GeometrySource::Mesh(Box::new(
        GeometryComponent::from_mesh(mesh),
    ));
    let mut cache = LightOccluderCache::default();
    let original = update(&mut cache, &world, false);
    let cells = &of(&original, mesh_id).surface.as_ref().unwrap().0;

    {
        let mut at = world.world_pose(other).unwrap();
        at.position += Vec3::X;
        world
            .set_object_world_frame(other, "Transform", at)
            .unwrap();
    }
    let changed = update(&mut cache, &world, false);
    assert!(Arc::ptr_eq(
        cells,
        &of(&changed, mesh_id).surface.as_ref().unwrap().0
    ));
    {
        let mut at = world.world_pose(mesh_id).unwrap();
        at.position += Vec3::X * 20.0;
        world
            .set_object_world_frame(mesh_id, "Transform", at)
            .unwrap();
    }
    let moved = update(&mut cache, &world, false);
    assert!(!Arc::ptr_eq(
        cells,
        &of(&moved, mesh_id).surface.as_ref().unwrap().0
    ));
    world
        .object_mut(mesh_id)
        .unwrap()
        .renderable
        .as_mut()
        .unwrap()
        .transparency = 1.0;
    update(&mut cache, &world, false);
    assert!(!cache.surfaces.cells.contains_key(&mesh_id));
}

#[test]
fn expired_mutation_log_rebuilds_from_current_parts() {
    let mut world = World::new();
    let id = part(&mut world, true);
    let mut cache = LightOccluderCache::default();
    let original = update(&mut cache, &world, false);
    for _ in 0..70_000 {
        {
            let mut at = world.world_pose(id).unwrap();
            at.position += Vec3::X;
            world.set_object_world_frame(id, "Transform", at).unwrap();
        }
    }
    let rebuilt = update(&mut cache, &world, false);
    assert!(!Arc::ptr_eq(&original, &rebuilt));
    assert_eq!(of(&rebuilt, id).collider.position.x, 70_000.0);
    assert!(Arc::ptr_eq(&rebuilt, &update(&mut cache, &world, false)));
}

#[test]
fn thin_surface_cells_cover_long_triangles_and_bound_huge_meshes() {
    let mut cells = rustc_hash::FxHashSet::default();
    let mut budget = 20_000;
    assert!(rasterize_surface_triangle(
        [
            Vec3::ZERO,
            Vec3::new(2048.0, 0.0, 0.0),
            Vec3::new(2048.0, 0.0, 0.01)
        ],
        &mut cells,
        &mut budget
    ));
    for x in 0..=2048 {
        assert!(cells.contains(&glam::IVec3::new(x, 0, 0)), "gap at {x}");
    }
    assert!(!rasterize_surface_triangle(
        [Vec3::ZERO, Vec3::X * 1e9, Vec3::Z * 1e9],
        &mut cells,
        &mut budget
    ));
}

#[test]
fn invisible_meshes_do_not_keep_surface_cells() {
    let mut mesh = asterune_runtime::instance::geometry::EditableMesh::new();
    mesh.positions = vec![
        Vec3::new(-4.0, 0.0, -4.0),
        Vec3::new(4.0, 0.0, -4.0),
        Vec3::new(4.0, 0.0, 4.0),
    ];
    mesh.add_face(&[0, 1, 2]);
    let mut world = World::new();
    let id = world.spawn(
        asterune_runtime::world_api::Object::block()
            .size(Vec3::new(8.0, 0.001, 8.0))
            .anchored(),
    );
    world.instances_mut().edit_builtin(
        id,
        asterune_runtime::instance::object::ComponentKind::Geometry,
        |object| {
            if let Some(geometry) = object.geometry.as_mut() {
                geometry.source = asterune_runtime::instance::object::GeometrySource::Mesh(
                    Box::new(GeometryComponent::from_mesh(mesh)),
                );
            }
        },
    );
    let mut cache = SurfaceCellCache::default();
    cache.prepare(&world, world.drawable(id).into_iter(), false);
    assert!(
        cache.get(&world.drawable(id).unwrap()).is_some(),
        "a simple triangle also needs its surface traced"
    );
    world
        .object_mut(id)
        .unwrap()
        .renderable
        .as_mut()
        .unwrap()
        .transparency = 1.0;
    cache.prepare(&world, world.drawable(id).into_iter(), false);
    assert!(cache.cells.is_empty());
}

#[test]
fn moving_mesh_uses_box_until_stationary() {
    let mut world = World::new();
    let mesh_id = part(&mut world, true);
    let mut mesh = asterune_runtime::instance::geometry::EditableMesh::new();
    mesh.positions = vec![Vec3::ZERO, Vec3::X, Vec3::Z];
    mesh.add_face(&[0, 1, 2]);
    world
        .object_mut(mesh_id)
        .unwrap()
        .geometry
        .as_mut()
        .unwrap()
        .source = asterune_runtime::instance::object::GeometrySource::Mesh(Box::new(
        GeometryComponent::from_mesh(mesh),
    ));
    let mut cache = LightOccluderCache::default();
    assert!(
        of(&update(&mut cache, &world, false), mesh_id)
            .surface
            .is_some()
    );
    for step in 0..6 {
        {
            let mut at = world.world_pose(mesh_id).unwrap();
            at.position += Vec3::X * 3.0;
            world
                .set_object_world_frame(mesh_id, "Transform", at)
                .unwrap();
        }
        let moved = update(&mut cache, &world, false);
        assert_eq!(
            of(&moved, mesh_id).surface.is_some(),
            step == 0,
            "step {step}"
        );
        assert_eq!(
            of(&moved, mesh_id).collider.position,
            world.world_pose(mesh_id).unwrap().position
        );
    }
    let mut settled = None;
    for _ in 0..super::STILL_UPDATES + 1 {
        settled = Some(update(&mut cache, &world, false));
    }
    let settled = settled.unwrap();
    assert!(of(&settled, mesh_id).surface.is_some(), "traced once still");
    assert!(cache.surfaces.moving.is_empty());
}

#[test]
fn added_and_removed_parts_match_fresh_gather() {
    let sorted = |occluders: &[LightOccluder]| {
        let mut held: Vec<(Option<u64>, [u32; 3], u32)> = occluders
            .iter()
            .map(|occluder| {
                let at = occluder.collider.position;
                (
                    occluder.collider.object,
                    [at.x.to_bits(), at.y.to_bits(), at.z.to_bits()],
                    occluder.opacity.to_bits(),
                )
            })
            .collect();
        held.sort();
        held
    };
    let mut world = World::new();
    let parts: Vec<u64> = (0..6).map(|_| part(&mut world, true)).collect();
    let mut cache = LightOccluderCache::default();
    let first = update(&mut cache, &world, false);
    assert_eq!(first.len(), 6);

    world.instances_mut().destroy(parts[1]).unwrap();
    world.instances_mut().destroy(parts[4]).unwrap();
    let added = part(&mut world, true);
    {
        let mut at = world.world_pose(added).unwrap();
        at.position = Vec3::Y * 20.0;
        world
            .set_object_world_frame(added, "Transform", at)
            .unwrap();
    }
    let changed = update(&mut cache, &world, false);
    assert_eq!(changed.len(), 5);
    assert!(
        changed
            .iter()
            .all(|occluder| occluder.collider.object != Some(parts[1]))
    );
    assert_eq!(of(&changed, added).collider.position, Vec3::Y * 20.0);
    assert_eq!(
        sorted(&changed),
        sorted(&update(&mut LightOccluderCache::default(), &world, false))
    );

    {
        let mut at = world.world_pose(parts[5]).unwrap();
        at.position = Vec3::X * 30.0;
        world
            .set_object_world_frame(parts[5], "Transform", at)
            .unwrap();
    }
    let moved = update(&mut cache, &world, false);
    assert_eq!(of(&moved, parts[5]).collider.position, Vec3::X * 30.0);
    assert_eq!(
        sorted(&moved),
        sorted(&update(&mut LightOccluderCache::default(), &world, false))
    );
}

#[test]
fn reused_world_matches_fresh_gather() {
    use asterune_runtime::datamodel::RuntimeContext;
    let sorted = |occluders: &[LightOccluder]| {
        let mut held: Vec<(Option<u64>, [u32; 3])> = occluders
            .iter()
            .map(|occluder| {
                let at = occluder.collider.position;
                (
                    occluder.collider.object,
                    [at.x.to_bits(), at.y.to_bits(), at.z.to_bits()],
                )
            })
            .collect();
        held.sort();
        held
    };
    let mut seed = World::new();
    let parts: Vec<u64> = (0..5).map(|_| part(&mut seed, true)).collect();
    let before =
        World::from_instance_arena(RuntimeContext::Studio, seed.instances().share()).unwrap();
    let mut cache = LightOccluderCache::default();
    update(&mut cache, &before, false);

    let mut edited =
        World::from_instance_arena(RuntimeContext::Studio, before.instances().share()).unwrap();
    edited.instances_mut().destroy(parts[2]).unwrap();
    let added = part(&mut edited, true);
    {
        let mut at = edited.world_pose(added).unwrap();
        at.position = Vec3::Z * 25.0;
        edited
            .set_object_world_frame(added, "Transform", at)
            .unwrap();
    }
    {
        let mut at = edited.world_pose(parts[0]).unwrap();
        at.position = Vec3::X * 9.0;
        edited
            .set_object_world_frame(parts[0], "Transform", at)
            .unwrap();
    }
    let after =
        World::from_instance_arena(RuntimeContext::Studio, edited.instances().share()).unwrap();
    let differences = after.instances().differences(before.instances());
    let changed: Vec<(u64, bool)> = differences
        .written
        .into_iter()
        .chain(differences.only_here)
        .chain(differences.only_there)
        .map(|id| (id, true))
        .collect();

    cache.carry_over(&before, &after, &changed);
    let carried = update(&mut cache, &after, false);
    assert_eq!(of(&carried, parts[0]).collider.position, Vec3::X * 9.0);
    assert!(
        carried
            .iter()
            .all(|occluder| occluder.collider.object != Some(parts[2]))
    );
    assert_eq!(
        sorted(&carried),
        sorted(&update(&mut LightOccluderCache::default(), &after, false))
    );
}

#[test]
fn recorded_changes_apply_on_next_update() {
    let mut world = World::new();
    let parts: Vec<u64> = (0..4).map(|_| part(&mut world, true)).collect();
    let mut cache = LightOccluderCache::default();
    update(&mut cache, &world, false);
    let move_to = |world: &mut World, id: u64, at: Vec3| {
        let mut pose = world.world_pose(id).unwrap();
        pose.position = at;
        world.set_object_world_frame(id, "Transform", pose).unwrap();
    };
    move_to(&mut world, parts[0], Vec3::X * 9.0);
    cache.note(&world);
    world.instances_mut().destroy(parts[1]).unwrap();
    cache.note(&world);
    move_to(&mut world, parts[0], Vec3::X * 11.0);
    let added = part(&mut world, true);
    cache.note(&world);
    assert_eq!(cache.count(), 4, "as last updated");
    move_to(&mut world, parts[2], Vec3::Z * 7.0);

    let places = |occluders: &[LightOccluder]| {
        let mut places: Vec<_> = occluders
            .iter()
            .map(|occluder| {
                let at = occluder.collider.position.to_array().map(f32::to_bits);
                (occluder.collider.object, at)
            })
            .collect();
        places.sort_unstable();
        places
    };
    let noted = update(&mut cache, &world, false);
    assert_eq!(of(&noted, parts[0]).collider.position, Vec3::X * 11.0);
    assert_eq!(of(&noted, parts[2]).collider.position, Vec3::Z * 7.0);
    assert_eq!(of(&noted, added).collider.position, Vec3::ZERO);
    assert_eq!(
        places(&noted),
        places(&update(&mut LightOccluderCache::default(), &world, false))
    );
}
