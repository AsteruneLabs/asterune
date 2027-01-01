#[cfg(feature = "foliage")]
use asterune_game_core::entities::Transform;
use asterune_game_core::instance::{ClassId, InstanceComponent, InstanceId};
use asterune_game_core::system_phase::SystemPhase;
use asterune_game_core::*;
#[cfg(feature = "foliage")]
use glam::Quat;
use glam::Vec3;

fn frame(world: &mut World, dt: f32) {
    for phase in SystemPhase::ALL {
        world.run_entity_phase(phase, dt);
    }
}

fn forest(world: &mut World, cells: i32, per_cell: usize, stream: f32) -> InstanceId {
    use crate::instance::{FoliageComponent, FoliageType, foliage_scatter};
    let mut foliage = FoliageComponent {
        types: vec![FoliageType::tree("Oak", 9.0), FoliageType::default()],
        stream_distance: stream,
        ..Default::default()
    };
    let half = cells as f32 * crate::instance::FOLIAGE_CELL * 0.5;
    for kind in 0..2u8 {
        let rows = foliage_scatter(
            kind,
            &foliage.types[kind as usize],
            Vec3::ZERO,
            half,
            (cells * cells) as usize * per_cell / 2,
            7 + u64::from(kind),
            |_, _| Some((2.0, Vec3::Y)),
            |_| true,
        );
        foliage.add(rows);
    }
    let root = world.world_root_id();
    let arena = world.instances_mut();
    let id = arena.allocate(
        ClassId::Foliage,
        "Forest",
        InstanceComponent::Foliage(Box::new(foliage)),
    );
    arena.set_parent(id, Some(root)).unwrap();
    id
}

#[cfg(feature = "foliage")]
#[test]
fn foliage_entity_lifetime_tracks_owner() {
    let mut world = World::new();
    let id = forest(&mut world, 4, 200, 0.0);
    let saved = match &world.node(id).unwrap().component {
        InstanceComponent::Foliage(f) => f.count(),
        _ => unreachable!(),
    };
    assert_eq!(saved, 16 * 200);
    frame(&mut world, 1.0 / 60.0);
    assert_eq!(
        world.entities().count_for(id),
        saved,
        "every placement is in"
    );
    assert_eq!(world.entities().foliage_cells_loaded(id), 16);
    let report = world.entities().report(world.instances());
    assert_eq!(report.owners.len(), 1, "cells count as their Foliage's");
    assert_eq!(report.owners[0].entities, saved as u64);
    let ids = world.entities().ids();
    assert!(
        report
            .archetypes
            .iter()
            .any(|a| a.components.contains(&"Collider".to_owned())
                && a.components.contains(&"Wind".to_owned()))
    );
    let _ = ids;
    world.instances_mut().destroy(id).unwrap();
    frame(&mut world, 1.0 / 60.0);
    assert_eq!(world.entities().len(), 0);
}

#[test]
fn foliage_cells_round_trip() {
    let mut world = World::new();
    forest(&mut world, 3, 100, 0.0);
    let saved = crate::serialize::save_astx(world.instances()).unwrap();
    let loaded = crate::serialize::load_astx(&saved).unwrap();
    let (before, after) = (
        world.instances().iter().find_map(|n| match &n.component {
            InstanceComponent::Foliage(f) => Some((**f).clone()),
            _ => None,
        }),
        loaded.iter().find_map(|n| match &n.component {
            InstanceComponent::Foliage(f) => Some((**f).clone()),
            _ => None,
        }),
    );
    let (before, after) = (before.unwrap(), after.unwrap());
    assert_eq!(after.types, before.clone().sanitized().types);
    assert_eq!(after.cells, before.cells, "the blobs are saved as they are");
    let text = crate::place::save_place(world.instances()).unwrap();
    let back = crate::place::load_place(&text).unwrap();
    let again = back
        .iter()
        .find_map(|n| match &n.component {
            InstanceComponent::Foliage(f) => Some((**f).clone()),
            _ => None,
        })
        .unwrap();
    assert_eq!(again.cells, before.cells);
}

#[cfg(feature = "foliage")]
#[test]
fn foliage_streams_around_camera() {
    use crate::datamodel::RuntimeContext;
    let mut world = World::new_with_context(RuntimeContext::Client);
    let id = forest(&mut world, 16, 20, 150.0);
    let camera = world.current_camera().expect("a camera");
    let at = |world: &mut World, x: f32| {
        if let Some(InstanceComponent::Camera(c)) = world.node_mut(camera).map(|n| &mut n.component)
        {
            c.position = Vec3::new(x, 10.0, 0.0);
        }
    };
    at(&mut world, 0.0);
    frame(&mut world, 1.0 / 60.0);
    let near = world.entities().foliage_cells_loaded(id);
    assert!(near > 0 && near < 256, "only cells within reach: {near}");
    at(&mut world, 480.0);
    for _ in 0..20 {
        frame(&mut world, 1.0 / 60.0);
    }
    let there = world.entities().foliage_cells_loaded(id);
    assert!(there > 0 && there < 256);
    let report = world.entities().report(world.instances());
    let positions_near = {
        let f = world.entities().fields();
        let mut q = world
            .entities_mut()
            .world_mut()
            .query()
            .read::<Transform>()
            .build();
        let mut far = 0;
        q.for_each_chunk_ref(world.entities().world(), |chunk| {
            for p in chunk.read(f.position) {
                if (p.x - 480.0).abs() > 150.0 * 1.15 + 64.0 * 1.5 {
                    far += 1;
                }
            }
        });
        far
    };
    assert_eq!(
        positions_near, 0,
        "nothing far from the camera stays: {report:?}"
    );
}

#[cfg(feature = "physics")]
#[cfg(feature = "foliage")]
#[test]
fn chopped_tree_becomes_falling_model_and_stays_chopped() {
    let mut world = World::new();
    world.add_floor();
    let storage = world.data_model.root;
    let arena = world.instances_mut();
    let model = arena.allocate(ClassId::Object, "OakTemplate", InstanceComponent::None);
    arena.set_parent(model, Some(storage)).unwrap();
    let trunk = world.spawn(asterune_game_core::world_api::Object::block());
    world
        .object_mut(trunk)
        .unwrap()
        .geometry
        .as_mut()
        .unwrap()
        .size = Vec3::new(0.6, 4.0, 0.6);
    {
        let mut at = world.world_pose(trunk).unwrap();
        at.position = Vec3::new(0.0, 2.0, 0.0);
        world
            .set_object_world_frame(trunk, "Transform", at)
            .unwrap();
    }
    let _ = world.remove_builtin(
        trunk,
        asterune_game_core::instance::object::ComponentKind::RigidBody,
    );
    assert!(world.set_instance_parent(trunk, Some(model)));
    let id = forest(&mut world, 2, 50, 0.0);
    if let Some(InstanceComponent::Foliage(f)) = world.node_mut(id).map(|n| &mut n.component) {
        f.types[0].template = "OakTemplate".to_owned();
        f.revision += 1;
    }
    frame(&mut world, 1.0 / 60.0);
    let before = world.entities().count_for(id);
    let promoted = world
        .promote_foliage(id, Vec3::new(0.0, 2.0, 0.0), 200.0)
        .expect("a tree");
    assert_eq!(world.entities().count_for(id), before - 1);
    let parts = world.instances().descendants(promoted);
    assert!(!parts.is_empty());
    assert!(
        parts.iter().all(|p| world
            .object(*p)
            .is_none_or(|_| world.instances().owning_body(*p).is_some())),
        "it falls"
    );
    let trunk = parts
        .iter()
        .copied()
        .find(|p| {
            world
                .object(*p)
                .is_some_and(|object| object.geometry.is_some())
        })
        .expect("the Model has a part");
    let base = world.world_pose(trunk).unwrap().position;
    let (height, at) = (world.object(trunk).unwrap().size().y, base.y);
    assert!(
        (at - height * 0.5 - 2.0).abs() < 1e-3,
        "the trunk's foot is on the ground: {height} tall at {at}"
    );
    for _ in 0..180 {
        world.step(1.0 / 60.0);
    }
    let after = world.world_pose(trunk).unwrap();
    let tilt = (after.rotation * Vec3::Y)
        .angle_between(Vec3::Y)
        .to_degrees();
    assert!(tilt > 60.0, "the trunk is down, tilted {tilt:.0} degrees");
    let away = Vec3::new(base.x, 0.0, base.z)
        .try_normalize()
        .unwrap_or(Vec3::X);
    assert!(
        (after.position - base).dot(away) > 0.5,
        "away from the blow: {base} to {}",
        after.position
    );
    assert_eq!(
        world
            .entities()
            .foliage_removed(id)
            .iter()
            .map(|(_, r)| r.len())
            .sum::<usize>(),
        1
    );
    frame(&mut world, 1.0 / 60.0);
    assert_eq!(
        world.entities().count_for(id),
        before - 1,
        "it stays chopped"
    );
}

#[cfg(all(feature = "foliage", feature = "astra"))]
#[test]
fn scripts_read_and_promote_foliage() {
    let world = crate::WorldRef::new(World::new());
    let id = forest(&mut world.borrow_mut(), 2, 40, 0.0);
    frame(&mut world.borrow_mut(), 1.0 / 60.0);
    let host = crate::ScriptHost::new(world.clone(), "Test").unwrap();
    host.run(
        r#"
        local forest = world.Forest
        assert(forest.FoliageCount == 160, forest.FoliageCount)
        assert(forest.EntityCount == 160, forest.EntityCount)
        assert(forest.StreamDistance == 0)
        forest.StreamDistance = 300
        assert(forest.StreamDistance == 300)
        assert(not pcall(function() forest.FoliageCount = 3 end), "FoliageCount is read-only")
        -- No type has a template: nothing can be chopped.
        assert(forest:Promote(Vector3.new(0, 2, 0), 100) == nil)
        assert(not pcall(function() world:Promote(Vector3.new(), 1) end), "only a Foliage promotes")
        "#,
        "foliage",
    )
    .unwrap();
    let errors: Vec<_> = host.drain_logs().into_iter().map(|l| l.message).collect();
    assert!(errors.is_empty(), "{errors:?}");
    match &world.borrow().node(id).unwrap().component {
        InstanceComponent::Foliage(f) => assert_eq!(f.stream_distance, 300.0),
        _ => unreachable!(),
    }
}

#[cfg(feature = "physics")]
#[cfg(feature = "foliage")]
#[test]
fn foliage_trunk_supports_falling_part() {
    use crate::instance::{FoliageComponent, FoliagePlacement, FoliageType};
    let mut world = World::new();
    let mut foliage = FoliageComponent {
        types: vec![FoliageType {
            trunk_radius: 1.0,
            trunk_height: 6.0,
            scale_min: 1.0,
            scale_max: 1.0,
            ..FoliageType::tree("Oak", 9.0)
        }],
        ..Default::default()
    };
    foliage.add([FoliagePlacement {
        kind: 0,
        position: Vec3::new(0.0, 0.0, 0.0),
        rotation: Quat::IDENTITY,
        scale: 0,
    }]);
    let root = world.world_root_id();
    let arena = world.instances_mut();
    let id = arena.allocate(
        ClassId::Foliage,
        "Forest",
        InstanceComponent::Foliage(Box::new(foliage)),
    );
    arena.set_parent(id, Some(root)).unwrap();
    frame(&mut world, 1.0 / 60.0);
    let ball = world.spawn(
        asterune_game_core::world_api::Object::block()
            .size(Vec3::splat(0.5))
            .at(Vec3::new(0.0, 12.0, 0.0)),
    );
    for _ in 0..(3 * 60) {
        world.step(1.0 / 60.0);
    }
    assert!(
        world.entity_collider_cells() > 0,
        "the trunk is in the solver"
    );
    let rested = world.world_pose(ball).unwrap().position.y;
    assert!(
        rested > 5.0,
        "the ball rests on the trunk (6 m), not the ground: {rested}"
    );
}

#[cfg(feature = "foliage")]
#[test]
fn brush_edit_reloads_affected_cells_only() {
    use crate::instance::foliage_brush::{FoliageBrush, FoliageBrushOp, stamp};
    let mut world = World::new();
    let id = forest(&mut world, 4, 40, 0.0);
    frame(&mut world, 1.0 / 60.0);
    let before = world.entities().count_for(id);
    let far = {
        let f = world.entities().fields();
        let mut q = world
            .entities_mut()
            .world_mut()
            .query()
            .read::<Transform>()
            .build();
        let mut found = None;
        q.for_each_chunk_ref(world.entities().world(), |chunk| {
            for (i, p) in chunk.read(f.position).iter().enumerate() {
                if found.is_none() && p.x > 70.0 && p.z > 70.0 {
                    found = Some(chunk.entities()[i]);
                }
            }
        });
        found.expect("a placement in the far cell")
    };
    let erased =
        if let Some(InstanceComponent::Foliage(f)) = world.node_mut(id).map(|n| &mut n.component) {
            stamp(
                f,
                FoliageBrushOp::Erase { kind: None },
                &FoliageBrush {
                    centre: Vec3::new(-100.0, 0.0, -100.0),
                    radius: 20.0,
                    strength: 1.0,
                    seed: 1,
                },
                &mut |_: f32, _: f32| Some((2.0, Vec3::Y)),
            )
            .removed
        } else {
            unreachable!()
        };
    assert!(erased > 0);
    frame(&mut world, 1.0 / 60.0);
    assert_eq!(world.entities().count_for(id), before - erased);
    assert!(
        world.entities().world().contains(far),
        "a cell the brush didn't touch keeps its entities"
    );
}

#[cfg(feature = "foliage")]
#[test]
fn tree_removal_replicates_to_client() {
    let mut server = World::new();
    let mut client = World::new();
    let on_server = forest(&mut server, 2, 50, 0.0);
    let on_client = forest(&mut client, 2, 50, 0.0);
    assert_eq!(on_server, on_client, "the place gives both the same ids");
    let storage = server.data_model.root;
    let model =
        server
            .instances_mut()
            .allocate(ClassId::Object, "OakTemplate", InstanceComponent::None);
    server
        .instances_mut()
        .set_parent(model, Some(storage))
        .unwrap();
    let trunk = server.spawn(asterune_game_core::world_api::Object::block());
    server
        .object_mut(trunk)
        .unwrap()
        .geometry
        .as_mut()
        .unwrap()
        .size = Vec3::new(0.6, 4.0, 0.6);
    assert!(server.set_instance_parent(trunk, Some(model)));
    if let Some(InstanceComponent::Foliage(f)) =
        server.node_mut(on_server).map(|n| &mut n.component)
    {
        f.types[0].template = "OakTemplate".to_owned();
        f.revision += 1;
    }
    server.entities_mut().publisher_mut().activate();
    frame(&mut server, 1.0 / 60.0);
    frame(&mut client, 1.0 / 60.0);
    let before = client.entities().count_for(on_client);
    assert_eq!(server.entities().count_for(on_server), before);
    server
        .promote_foliage(on_server, Vec3::new(0.0, 2.0, 0.0), 200.0)
        .expect("a tree");
    let payload = server.entities_mut().publisher_mut().take_foliage_payload();
    assert!(
        !payload.is_empty() && payload.len() < 16,
        "{} bytes",
        payload.len()
    );
    let owner = {
        let root = client.world_root_id();
        client.entities_mut().owner_for(root)
    };
    client
        .entities_mut()
        .apply_payload(&payload, owner)
        .unwrap();
    assert_eq!(client.entities().count_for(on_client), before - 1);
    assert_eq!(
        client.entities().foliage_removed(on_client),
        server.entities().foliage_removed(on_server),
        "the same placement, and it stays gone"
    );
    assert!(
        server
            .entities_mut()
            .publisher_mut()
            .take_foliage_payload()
            .is_empty()
    );
}

#[cfg(feature = "foliage")]
#[test]
fn missing_template_prevents_tree_removal() {
    let mut world = World::new();
    let storage = world.data_model.root;
    let arena = world.instances_mut();
    let model = arena.allocate(ClassId::Object, "BushTemplate", InstanceComponent::None);
    arena.set_parent(model, Some(storage)).unwrap();
    let id = forest(&mut world, 2, 50, 0.0);
    if let Some(InstanceComponent::Foliage(f)) = world.node_mut(id).map(|n| &mut n.component) {
        f.types[0].template = "NoSuchTemplate".to_owned();
        f.types[1].template = "BushTemplate".to_owned();
        f.revision += 1;
    }
    frame(&mut world, 1.0 / 60.0);
    let before = world.entities().count_for(id);
    let promoted = world
        .promote_foliage(id, Vec3::new(0.0, 2.0, 0.0), 500.0)
        .expect("a bush, which has its template");
    assert_eq!(
        world.instances().get(promoted).unwrap().name,
        "BushTemplate"
    );
    assert_eq!(world.entities().count_for(id), before - 1);
    let oak = {
        let f = world.entities().fields();
        let mut q = world
            .entities_mut()
            .world_mut()
            .query()
            .read::<Transform>()
            .read::<entities::Promotable>()
            .build();
        let mut oaks = Vec::new();
        let mut bushes = Vec::new();
        q.for_each_chunk_ref(world.entities().world(), |chunk| {
            let kinds = chunk.read(f.promotable_template);
            for (p, k) in chunk.read(f.position).iter().zip(kinds) {
                if *k == 0 {
                    oaks.push(*p)
                } else {
                    bushes.push(*p)
                }
            }
        });
        *oaks
            .iter()
            .find(|o| bushes.iter().all(|b| b.distance(**o) > 1.0))
            .expect("an oak with no bush beside it")
    };
    let before = world.entities().count_for(id);
    assert!(world.promote_foliage(id, oak, 0.5).is_none());
    assert_eq!(world.entities().count_for(id), before, "nothing vanished");
}

#[cfg(feature = "foliage")]
#[test]
fn foliage_raycast_identifies_tree_placement() {
    use crate::instance::FoliageCell;
    let mut world = World::new();
    let id = forest(&mut world, 2, 50, 0.0);
    frame(&mut world, 1.0 / 60.0);
    let oak = {
        let f = world.entities().fields();
        let mut q = world
            .entities_mut()
            .world_mut()
            .query()
            .read::<Transform>()
            .read::<entities::Collider>()
            .build();
        let mut found = None;
        q.for_each_chunk_ref(world.entities().world(), |chunk| {
            found = found.or(chunk.read(f.position).first().copied());
        });
        found.expect("an oak")
    };
    let target = oak + Vec3::new(0.0, 6.0, 0.0);
    let origin = target + Vec3::new(30.0, 0.0, 0.0);
    let direction = (target - origin).normalize();
    let (entity, distance) = world
        .entities()
        .pick(origin, direction, 500.0, origin)
        .expect("the ray meets a tree");
    assert!(distance > 20.0 && distance < 31.0, "{distance}");
    let seen = world.entities().inspect(entity).expect("it is there");
    assert_eq!(seen.owner, Some(id));
    let names: Vec<&str> = seen.components.iter().map(|c| c.name.as_str()).collect();
    assert!(
        names.contains(&"Transform") && names.contains(&"Mesh"),
        "{names:?}"
    );
    let transform = &seen.components[names.iter().position(|n| *n == "Transform").unwrap()];
    assert_eq!(transform.fields[0].name, "Position");
    assert!(seen.bounds.is_some(), "it is drawn in a box");
    let placement = seen.foliage.expect("a placement of the Foliage");
    assert_eq!(placement.id, id);
    let saved = match &world.node(id).unwrap().component {
        InstanceComponent::Foliage(f) => f
            .placement(
                FoliageCell {
                    x: placement.cell[0],
                    z: placement.cell[1],
                },
                placement.row as usize,
            )
            .expect("the saved placement"),
        _ => unreachable!(),
    };
    assert!(saved.position.distance(Vec3::from_array(seen.position)) < 0.01);
    assert_eq!(u32::from(saved.kind), placement.kind);
    assert!(
        world
            .entities()
            .pick(origin, Vec3::Y, 500.0, origin)
            .is_none()
    );
}

#[cfg(feature = "foliage")]
fn mesh_handle(world: &World) -> Option<crate::entities::MeshAsset> {
    world
        .entities()
        .meshes()
        .iter()
        .map(|(_, asset)| asset.clone())
        .find(|asset| (0..asset.part_shapes().len()).any(|i| asset.part_geometry(i).is_some()))
}

#[cfg(feature = "foliage")]
#[test]
fn foliage_meshes_track_model_edits() {
    use crate::instance::GeometryComponent;
    let mut world = World::new();
    let storage = world.data_model.root;
    let arena = world.instances_mut();
    let model = arena.allocate(
        ClassId::Object,
        "Fir",
        InstanceComponent::Object(Default::default()),
    );
    arena.set_parent(model, Some(storage)).unwrap();
    let trunk = world.spawn(
        asterune_game_core::world_api::Object::block()
            .size(Vec3::new(0.5, 3.0, 0.5))
            .at(Vec3::new(40.0, 1.5, 40.0)),
    );
    let needles = world.spawn(
        asterune_game_core::world_api::Object::block()
            .size(Vec3::new(3.0, 5.0, 3.0))
            .at(Vec3::new(40.0, 5.5, 40.0)),
    );
    world
        .object_mut(needles)
        .unwrap()
        .geometry
        .as_mut()
        .unwrap()
        .source = asterune_game_core::instance::object::GeometrySource::Mesh(Box::new(
        GeometryComponent::from_mesh(asterune_geometry::part_mesh(
            asterune_geometry::Shape::Ball,
            Vec3::new(3.0, 5.0, 3.0),
        )),
    ));
    assert!(world.set_instance_parent(trunk, Some(model)));
    assert!(world.set_instance_parent(needles, Some(model)));
    let id = forest(&mut world, 2, 20, 0.0);
    if let Some(InstanceComponent::Foliage(f)) = world.node_mut(id).map(|n| &mut n.component) {
        f.types[0].mesh = "Fir".to_owned();
        f.revision += 1;
    }
    frame(&mut world, 1.0 / 60.0);
    let asset = mesh_handle(&world).expect("the type draws the Model's mesh");
    let crate::entities::MeshSource::Parts(parts) = &asset.source else {
        panic!("drawn as parts");
    };
    assert_eq!(parts.len(), 2, "both of the Model's parts");
    let mesh = parts.iter().find(|p| p.geometry.is_some()).unwrap();
    let block = parts.iter().find(|p| p.geometry.is_none()).unwrap();
    assert!(
        (block.offset - Vec3::new(0.0, 1.5, 0.0)).length() < 1e-4,
        "{}",
        block.offset
    );
    assert!(
        (mesh.offset - Vec3::new(0.0, 5.5, 0.0)).length() < 1e-4,
        "{}",
        mesh.offset
    );
    assert!(
        mesh.sways && !block.sways,
        "the needles sway, the trunk holds"
    );
    assert!(world.entities().count_for(id) > 0);

    world
        .object_mut(trunk)
        .unwrap()
        .renderable
        .as_mut()
        .unwrap()
        .color = [1.0, 0.0, 0.0, 1.0];
    frame(&mut world, 1.0 / 60.0);
    let recoloured = world
        .entities()
        .meshes()
        .iter()
        .any(|(_, asset)| match &asset.source {
            crate::entities::MeshSource::Parts(parts) => parts
                .iter()
                .any(|p| p.geometry.is_none() && p.color == [1.0, 0.0, 0.0]),
            _ => false,
        });
    assert!(recoloured, "an edit to the Model reaches the foliage");
}

#[cfg(not(feature = "foliage"))]
#[test]
fn disabled_foliage_preserves_records() {
    let mut world = World::new();
    let id = forest(&mut world, 4, 200, 0.0);
    frame(&mut world, 1.0 / 60.0);
    assert_eq!(world.entities().count_for(id), 0, "nothing streams in");
    let bytes = crate::serialize::save_astx(&world.data_model.instances).unwrap();
    let arena = crate::serialize::load_astx(&bytes).unwrap();
    let kept = arena
        .iter()
        .find_map(|node| match &node.component {
            InstanceComponent::Foliage(foliage) => Some(foliage.count()),
            _ => None,
        })
        .expect("the Foliage is saved");
    assert_eq!(kept, 16 * 200, "every placement is kept");
}
