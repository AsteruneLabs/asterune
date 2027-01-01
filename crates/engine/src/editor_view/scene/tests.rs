use asterune_game_core::assets;
use asterune_game_core::enums::LIGHTING_STYLE_REALISTIC;
use asterune_game_core::instance::{FaceAppearanceComponent, InstanceArena};

use super::*;
use crate::editor_view::EditorViewport;
use crate::editor_view::camera::EDITOR_FOV_Y;
use crate::project_assets::PROJECT_ROOT_LOCK;

#[test]
fn overlapping_model_selections_keep_part_order_without_duplicates() {
    let mut scene = EditorScene::new();
    scene.selected_parts = vec![vec![4, 2, 8], vec![2, 9], vec![4, 12]];
    assert_eq!(scene.selection_parts(), vec![4, 2, 8, 9, 12]);
    scene.selected_parts = vec![vec![4, 2, 8]];
    assert_eq!(scene.selection_parts(), vec![4, 2, 8]);
}

#[test]
fn editor_marker_cache_follows_edits_reparenting_and_visibility() {
    let mut world = World::new_with_context(RuntimeContext::Studio);
    let part = world.spawn(asterune_game_core::world_api::Object::block());
    world.set_instance_parent(part, Some(world.world_root_id()));
    let light = world.create_instance(ClassId::PointLight).unwrap();
    world.set_instance_parent(light, Some(part));
    let mut scene = EditorScene::new();
    scene.world = Some(world);
    let before = scene.markers();
    assert_eq!(before.len(), 1);
    assert_eq!(scene.markers(), before);
    let world = scene.world.as_mut().unwrap();
    let mut position = world.world_pose(part).unwrap().position;
    position.x += 10.0;
    let rotation = world.world_pose(part).unwrap().rotation;
    world.instances_mut().set_world_frame(
        part,
        asterune_game_core::instance::object::Pose::new(position, rotation),
    );
    assert_ne!(scene.markers()[0].position, before[0].position);
    scene.set_markers_visible(false);
    assert!(scene.markers().is_empty());
    scene.set_markers_visible(true);
    assert_eq!(scene.markers().len(), 1);
    scene
        .world
        .as_mut()
        .unwrap()
        .set_instance_parent(light, None);
    assert!(scene.markers().is_empty());
}

#[test]
fn markers_keep_nearest_and_selected() {
    let mut world = World::new_with_context(RuntimeContext::Studio);
    let mut lamps = Vec::new();
    for index in 0..300 {
        let part = world.spawn(asterune_game_core::world_api::Object::block().at(Vec3::new(
            0.0,
            0.0,
            -(index as f32) * 0.5,
        )));
        world.set_instance_parent(part, Some(world.world_root_id()));
        let light = world.create_instance(ClassId::PointLight).unwrap();
        world.set_instance_parent(light, Some(part));
        lamps.push(light);
    }
    let mut scene = EditorScene::new();
    scene.world = Some(world);
    scene.camera.set_size(1600, 900);
    scene
        .camera
        .place(Vec3::new(0.0, 0.0, -75.0), 85.0, 0.0, -0.05);
    let drawn = |scene: &EditorScene| -> Vec<InstanceId> {
        scene
            .marker_positions()
            .into_iter()
            .map(|(id, _, _)| id)
            .collect()
    };
    let all = drawn(&scene);
    assert_eq!(all.len(), 256);
    assert!(
        all.contains(&lamps[0]) && !all.contains(&lamps[299]),
        "the nearest are kept"
    );

    scene.set_selected([lamps[299]]);
    let with_selected = drawn(&scene);
    assert!(
        with_selected.contains(&lamps[299]),
        "a far selected lamp stays"
    );
    assert_eq!(with_selected.len(), 257);
}

#[test]
fn coincident_markers_render_side_by_side() {
    use asterune_game_core::instance::object::{BuiltinComponent, Recipe};
    use asterune_game_core::world_api::Object;

    let mut world = World::new_with_context(RuntimeContext::Studio);
    let probe = world.spawn(Object::recipe(Recipe::ReflectionProbe));
    let volume = BuiltinComponent::LightProbeVolume(Default::default());
    world.instances_mut().add_builtin(probe, volume).unwrap();
    let lamp = world.create_instance(ClassId::PointLight).unwrap();
    world.set_instance_parent(lamp, Some(probe));
    let apart = world.spawn(Object::recipe(Recipe::ReflectionProbe).at(Vec3::Y * 4.0));
    let mut scene = EditorScene::new();
    scene.world = Some(world);
    scene.camera.set_size(1600, 900);
    scene.camera.place(Vec3::ZERO, 20.0, 0.0, 0.0);
    let centre = scene.world_to_screen(Vec3::ZERO).unwrap();

    let (lone, mut row): (Vec<_>, Vec<_>) = scene
        .marker_positions()
        .into_iter()
        .partition(|(id, _, _)| *id == apart);
    assert_eq!(
        lone[0].2,
        scene.world_to_screen(Vec3::Y * 4.0).unwrap(),
        "a marker with its point to itself stays on it"
    );
    row.sort_by(|a, b| a.2[0].total_cmp(&b.2[0]));
    let offsets: Vec<[f32; 2]> = row
        .iter()
        .map(|(_, _, [x, y])| [(x - centre[0]).round(), (y - centre[1]).round()])
        .collect();
    assert_eq!(offsets, [[-26.0, 0.0], [0.0, 0.0], [26.0, 0.0]]);
    for (id, icon, [x, y]) in row {
        assert_eq!(scene.marker_at(x, y), Some(id), "a click on {icon}");
    }
}

#[test]
fn onion_skin_ghosts_draw_and_clear() {
    use asterune_game_core::{DocumentGhost, DocumentTransform};

    let limb = |offset: f32| DocumentTransform {
        id: 1,
        position: Vec3::new(offset, 3.0, 0.0),
        rotation: Quat::IDENTITY,
        size: Vec3::ONE,
        component: None,
    };
    let mut scene = EditorScene::new();
    let (before, _) = scene.overlay_counts();

    scene.set_ghosts(vec![
        DocumentGhost {
            offset: -1,
            parts: vec![limb(-1.0), limb(-0.5)],
        },
        DocumentGhost {
            offset: 1,
            parts: vec![limb(1.0), limb(0.5)],
        },
    ]);
    assert_eq!(scene.ghost_counts(), (2, 4));
    let (occluded, unoccluded) = scene.overlay_counts();
    assert_eq!(occluded, before, "a ghost is not part of the grid");
    assert_eq!(
        unoccluded,
        4 * 24,
        "four limbs, twelve edges each, two vertices an edge"
    );

    scene.set_ghosts(Vec::new());
    assert_eq!(scene.ghost_counts(), (0, 0));
    assert_eq!(
        scene.overlay_counts().1,
        0,
        "turning it off takes them away"
    );
}

#[test]
fn motion_path_draws_tick_per_frame() {
    let mut scene = EditorScene::new();
    let points: Vec<Vec3> = (0..5)
        .map(|frame| Vec3::new(frame as f32, 1.0, 0.0))
        .collect();
    scene.set_paths(vec![asterune_game_core::DocumentPath {
        id: 1,
        points,
        now: 2,
    }]);
    let (_, unoccluded) = scene.overlay_counts();
    assert_eq!(
        unoccluded,
        4 * 2 + 5 * 3 * 2,
        "four segments, and a three-line tick at each of five frames"
    );
    scene.set_paths(Vec::new());
    assert_eq!(scene.overlay_counts().1, 0, "hiding them takes them away");
}

#[test]
fn retained_editor_meshes_match_cold_render() {
    use asterune_game_core::DocumentTransform;

    let mut viewport = EditorViewport::new(320, 180).expect("GPU adapter");
    let mut world = World::new_with_context(RuntimeContext::Studio);
    let id = world.spawn(asterune_game_core::world_api::Object::block());
    world.set_instance_parent(id, Some(world.world_root_id()));
    viewport.scene.set_world(&viewport.gfx, world);
    viewport.scene.set_selected([id]);
    let identity = viewport.scene.meshes[0].draw_identity();
    let geometry = Rc::clone(&viewport.scene.meshes[0].geometry);
    viewport.scene.update_transforms(
        &viewport.gfx,
        vec![DocumentTransform {
            id,
            position: Vec3::new(2.0, 3.0, 0.0),
            rotation: glam::Quat::from_rotation_y(0.4),
            size: Vec3::new(4.0, 2.0, 3.0),
            component: None,
        }],
    );
    assert_eq!(identity, viewport.scene.meshes[0].draw_identity());
    assert!(Rc::ptr_eq(&geometry, &viewport.scene.meshes[0].geometry));
    let transform = viewport.scene.part_transform(id).unwrap();
    assert_eq!(transform.position, [2.0, 3.0, 0.0]);
    let camera = viewport.scene.camera;
    let retained = viewport.render().unwrap();
    let world = viewport.scene.world.take().unwrap();
    viewport.scene = EditorScene::new();
    viewport.scene.set_world(&viewport.gfx, world);
    viewport.scene.camera = camera;
    viewport.scene.set_selected([id]);
    assert_eq!(
        retained,
        viewport.render().unwrap(),
        "incremental transforms preserve pixels"
    );

    let mut world = viewport.scene.world.take().unwrap();
    world
        .object_mut(id)
        .unwrap()
        .geometry
        .as_mut()
        .unwrap()
        .source = asterune_game_core::instance::object::GeometrySource::Primitive(Shape::Ball);
    world
        .object_mut(id)
        .unwrap()
        .renderable
        .as_mut()
        .unwrap()
        .color = [0.8, 0.2, 0.1, 1.0];
    viewport.scene.set_world(&viewport.gfx, world);
    assert!(!Rc::ptr_eq(&geometry, &viewport.scene.meshes[0].geometry));
    let retained = viewport.render().unwrap();
    let mut world = viewport.scene.world.take().unwrap();
    viewport.scene = EditorScene::new();
    viewport.scene.set_world(&viewport.gfx, world);
    viewport.scene.camera = camera;
    viewport.scene.set_selected([id]);
    assert_eq!(retained, viewport.render().unwrap());
    world = viewport.scene.world.take().unwrap();
    world
        .object_mut(id)
        .unwrap()
        .renderable
        .as_mut()
        .unwrap()
        .transparency = 1.0;
    viewport.scene.set_world(&viewport.gfx, world);
    assert!(viewport.scene.meshes.is_empty());
    assert!(viewport.scene.mesh_sources.is_empty());
}

/// A part a drag moves keeps its mesh, which reports the move as motion for
/// the frame it moved: temporal anti-aliasing then carries its history along
/// rather than smearing it where the part was.
#[test]
fn moved_part_reports_motion() {
    use asterune_game_core::DocumentTransform;

    let mut viewport = EditorViewport::new(160, 90).expect("GPU adapter");
    let mut world = World::new_with_context(RuntimeContext::Studio);
    let id = world.spawn(asterune_game_core::world_api::Object::block());
    world.set_instance_parent(id, Some(world.world_root_id()));
    viewport.scene.set_world(&viewport.gfx, world);
    viewport.render().unwrap();
    let placed = viewport.scene.meshes[0].model().expect("placed");
    assert_eq!(viewport.scene.meshes[0].previous_model(), Some(placed));

    let moved = |x: f32| DocumentTransform {
        id,
        position: Vec3::new(x, 3.0, 0.0),
        rotation: glam::Quat::IDENTITY,
        size: Vec3::new(4.0, 1.0, 2.0),
        component: None,
    };
    viewport
        .scene
        .update_transforms(&viewport.gfx, vec![moved(1.0)]);
    viewport
        .scene
        .update_transforms(&viewport.gfx, vec![moved(2.0)]);
    let mesh = &viewport.scene.meshes[0];
    let at = mesh.model().expect("placed").transform_point3(Vec3::ZERO);
    assert_eq!(at, Vec3::new(2.0, 3.0, 0.0), "drawn where the drag left it");
    assert_eq!(
        mesh.previous_model(),
        Some(placed),
        "moved from where the last frame drew it, however many moves came between"
    );

    viewport.render().unwrap();
    viewport.render().unwrap();
    let mesh = &viewport.scene.meshes[0];
    assert_eq!(
        mesh.previous_model(),
        mesh.model(),
        "still once the drag stops"
    );
}

#[test]
fn scene_reload_redraws_only_changed_parts() {
    let mut viewport = EditorViewport::new(320, 180).expect("GPU adapter");
    let mut world = World::new_with_context(RuntimeContext::Studio);
    let world_root = world.world_root_id();
    let still = world.spawn(asterune_game_core::world_api::Object::block());
    let moved = world.spawn(asterune_game_core::world_api::Object::block());
    world.set_instance_parent(still, Some(world_root));
    world.set_instance_parent(moved, Some(world_root));
    let mut document = world.data_model.instances;
    let scene = |document: &InstanceArena| asterune_game_core::DocumentScene {
        arena: document.share(),
        frame: false,
    };
    viewport
        .scene
        .set_scene(&viewport.gfx, scene(&document))
        .unwrap();
    let made_from = |viewport: &EditorViewport, id| {
        viewport
            .scene
            .mesh_sources
            .iter()
            .find(|source| source.id == id)
            .and_then(|source| source.node.clone())
            .expect("a mesh for the part")
    };
    let still_node = made_from(&viewport, still);
    let still_mesh = viewport.scene.meshes[viewport
        .scene
        .mesh_sources
        .iter()
        .position(|source| source.id == still)
        .unwrap()]
    .draw_identity();

    document.set_world_frame(
        moved,
        asterune_game_core::instance::object::Pose::at(Vec3::new(5.0, 1.0, 0.0)),
    );
    viewport
        .scene
        .set_scene(&viewport.gfx, scene(&document))
        .unwrap();
    assert!(
        std::sync::Arc::ptr_eq(&still_node, &made_from(&viewport, still)),
        "the untouched part's mesh is the one made from its unchanged node"
    );
    let index = viewport
        .scene
        .mesh_sources
        .iter()
        .position(|source| source.id == still)
        .unwrap();
    assert_eq!(viewport.scene.meshes[index].draw_identity(), still_mesh);
    assert_eq!(
        viewport.scene.part_transform(moved).unwrap().position,
        [5.0, 1.0, 0.0],
        "the moved one follows"
    );
}

#[test]
fn incremental_reload_matches_full_reload() {
    let mut viewport = EditorViewport::new(64, 48).expect("GPU adapter");
    let mut world = World::new_with_context(RuntimeContext::Studio);
    let root = world.world_root_id();
    let group = world.spawn(asterune_game_core::world_api::Object::empty());
    world.set_instance_parent(group, Some(root));
    let inner = world.spawn_under(
        asterune_game_core::world_api::Object::block().at(Vec3::new(2.0, 0.0, 0.0)),
        group,
    );
    let gone = world.spawn(asterune_game_core::world_api::Object::block());
    let painted = world.spawn(asterune_game_core::world_api::Object::block());
    let kept = world.spawn(asterune_game_core::world_api::Object::block());
    let mut document = world.data_model.instances;
    let scene = |document: &InstanceArena| asterune_game_core::DocumentScene {
        arena: document.share(),
        frame: false,
    };
    viewport
        .scene
        .set_scene(&viewport.gfx, scene(&document))
        .unwrap();
    let kept_mesh = |viewport: &EditorViewport| {
        let at = viewport
            .scene
            .mesh_sources
            .iter()
            .position(|source| source.id == kept)
            .unwrap();
        viewport.scene.meshes[at].draw_identity()
    };
    let before = kept_mesh(&viewport);

    document.set_world_frame(
        group,
        asterune_game_core::instance::object::Pose::at(Vec3::new(0.0, 7.0, 0.0)),
    );
    document.destroy(gone).unwrap();
    document
        .object_mut(painted)
        .unwrap()
        .renderable
        .as_mut()
        .unwrap()
        .color = [0.1, 0.8, 0.2, 1.0];
    let added = {
        let mut grown =
            World::from_instance_arena(RuntimeContext::Studio, document.share()).unwrap();
        let added = grown
            .spawn(asterune_game_core::world_api::Object::block().at(Vec3::new(-3.0, 0.0, 0.0)));
        document = grown.data_model.instances;
        added
    };
    viewport
        .scene
        .set_scene(&viewport.gfx, scene(&document))
        .unwrap();
    assert!(viewport.scene.part_index.is_some(), "fitted incrementally");
    assert_eq!(
        kept_mesh(&viewport),
        before,
        "an untouched part keeps its mesh"
    );

    let look = |scene: &EditorScene| {
        let mut parts: Vec<_> = scene
            .mesh_sources
            .iter()
            .zip(&scene.meshes)
            .map(|(source, mesh)| {
                (
                    source.id,
                    source.key,
                    mesh.model().map(|model| model.to_cols_array()),
                    mesh.base_color,
                    mesh.material_word(),
                )
            })
            .collect();
        parts.sort_by_key(|part| part.0);
        format!("{parts:?}")
    };
    let mut fresh = EditorScene::new();
    fresh.set_scene(&viewport.gfx, scene(&document)).unwrap();
    assert_eq!(look(&viewport.scene), look(&fresh));
    let ids: Vec<_> = viewport
        .scene
        .mesh_sources
        .iter()
        .map(|source| source.id)
        .collect();
    assert!(ids.contains(&added) && !ids.contains(&gone) && ids.contains(&inner));

    let before = kept_mesh(&viewport);
    document
        .object_mut(painted)
        .unwrap()
        .renderable
        .as_mut()
        .unwrap()
        .color = [0.9, 0.1, 0.1, 1.0];
    viewport
        .scene
        .set_scene(&viewport.gfx, scene(&document))
        .unwrap();
    assert!(
        viewport.scene.part_index.is_some(),
        "fitted incrementally again"
    );
    assert_eq!(kept_mesh(&viewport), before);
    let mut fresh = EditorScene::new();
    fresh.set_scene(&viewport.gfx, scene(&document)).unwrap();
    assert_eq!(look(&viewport.scene), look(&fresh));
}

#[test]
fn swept_box_slab_test() {
    let unit = Vec3::splat(1.0);
    assert_eq!(
        box_entry(
            Vec3::ZERO,
            Vec3::X,
            Vec3::new(4.0, -1.0, -1.0),
            Vec3::new(6.0, 1.0, 1.0)
        ),
        Some(4.0)
    );
    assert_eq!(
        box_entry(
            Vec3::ZERO,
            Vec3::X,
            Vec3::new(0.0, -1.0, -1.0),
            Vec3::new(2.0, 1.0, 1.0)
        ),
        Some(0.0)
    );
    assert_eq!(
        box_entry(
            Vec3::ZERO,
            Vec3::X,
            Vec3::new(-6.0, -1.0, -1.0),
            Vec3::new(-4.0, 1.0, 1.0)
        ),
        None
    );
    assert_eq!(
        box_entry(Vec3::ZERO, Vec3::X, -unit * 2.0, unit * 2.0),
        None
    );
    assert_eq!(
        box_entry(Vec3::new(0.0, 9.0, 0.0), Vec3::X, -unit, unit),
        None
    );
}

#[test]
fn center_screen_ray_points_at_camera_focus() {
    let mut camera = super::EditorCamera::new();
    camera.set_size(1600, 900);
    camera.place(Vec3::new(3.0, 2.0, -7.0), 24.0, 0.8, 0.35);
    let (origin, direction) = camera.screen_ray(800.0, 450.0).unwrap();
    assert!(direction.dot((camera.focus() - origin).normalize()) > 0.9999);
}

#[test]
fn screen_ray_rejects_invalid_viewports() {
    let mut camera = super::EditorCamera::new();
    camera.set_size(1600, 900);
    assert!(camera.screen_ray(f32::NAN, 0.0).is_none());
    assert!(camera.screen_ray(0.0, f32::INFINITY).is_none());
}

#[test]
fn axis_drag_recovers_world_distance() {
    let eye = Vec3::new(10.0, 8.0, 12.0);
    let focus = Vec3::ZERO;
    let view_projection =
        glam::camera::rh::proj::directx::perspective(EDITOR_FOV_Y, 16.0 / 9.0, 0.1, 1000.0)
            * glam::camera::rh::view::look_at_mat4(eye, focus, Vec3::Y);
    let project = |position: Vec3| {
        let clip = view_projection * position.extend(1.0);
        let ndc = clip.truncate() / clip.w;
        Vec3::new(
            (ndc.x * 0.5 + 0.5) * 1600.0,
            (0.5 - ndc.y * 0.5) * 900.0,
            0.0,
        )
    };
    let screen_axis = project(Vec3::X) - project(Vec3::ZERO);
    let recovered = axis_drag_metres(
        [screen_axis.x, screen_axis.y],
        [screen_axis.x, screen_axis.y],
    )
    .unwrap();
    assert!((recovered - 1.0).abs() < 1e-5);
    assert_eq!(axis_drag_metres([0.0, 0.0], [10.0, 2.0]), None);
}

#[test]
fn rotation_ring_placed_on_model() {
    use asterune_game_core::instance::ClassId;

    let mut world = World::new_with_context(RuntimeContext::Studio);
    let model = world
        .create_instance(ClassId::Object)
        .expect("a Model is a class the arena knows");
    world.set_instance_parent(model, Some(world.world_root_id()));
    for offset in [-3.0f32, 3.0] {
        let part = world.spawn(asterune_game_core::world_api::Object::block());
        world.set_instance_parent(part, Some(model));
        {
            let mut at = world.world_pose(part).unwrap();
            at.position = Vec3::new(offset, 2.0, 0.0);
            world.set_object_world_frame(part, "Transform", at).unwrap();
        }
        world
            .object_mut(part)
            .unwrap()
            .geometry
            .as_mut()
            .unwrap()
            .size = Vec3::splat(2.0);
    }
    let mut scene = EditorScene::new();
    scene.set_size(1600, 900);
    scene.world = Some(world);

    scene.set_selected([model]);
    let anchor = scene.primary_anchor().expect("a group has an anchor");
    assert_eq!(anchor, Vec3::ZERO);
    let layout = scene
        .gizmo_layout_for(GizmoTool::Rotate, false)
        .expect("a model gets rotation rings");
    let ring = layout
        .handles
        .iter()
        .find(|shape| shape.handle.name() == "Y")
        .expect("and one is about Y");
    let crate::editor_view::gizmo::layout::Shape::Ring { points, front, .. } = &ring.shape else {
        panic!("the Y handle is a ring: {:?}", ring.shape);
    };
    assert!(points.len() >= 3, "the ring is a polyline: {points:?}");
    assert!(
        front.iter().any(|near| *near),
        "half of it faces the camera"
    );

    let part = scene.world.as_ref().unwrap().drawables().next().unwrap().id;
    scene.set_selected([part]);
    assert!(scene.gizmo_layout_for(GizmoTool::Rotate, false).is_some());
}

#[test]
fn projector_and_light_show_handles() {
    use asterune_game_core::instance::ClassId;
    use asterune_game_core::instance::object::DecalProjector;

    let mut world = World::new_with_context(RuntimeContext::Studio);
    let world_root = world.world_root_id();
    let lamp = world.spawn(asterune_game_core::world_api::Object::block());
    world.set_instance_parent(lamp, Some(world_root));
    {
        let mut at = world.world_pose(lamp).unwrap();
        at.position = Vec3::new(4.0, 6.0, 0.0);
        world.set_object_world_frame(lamp, "Transform", at).unwrap();
    }
    let light = world.create_instance(ClassId::PointLight).unwrap();
    world.set_instance_parent(light, Some(lamp));
    let decal = world.spawn(
        asterune_game_core::world_api::Object::empty()
            .at(Vec3::new(-3.0, 1.0, 2.0))
            .size(Vec3::new(6.0, 2.0, 4.0))
            .with(DecalProjector::default()),
    );
    world.set_instance_parent(decal, Some(world_root));
    let mut scene = EditorScene::new();
    scene.set_size(1600, 900);
    scene.world = Some(world);

    scene.set_selected([decal]);
    let transform = scene
        .selected_transform()
        .expect("a projector has a transform");
    assert_eq!(transform.position, [-3.0, 1.0, 2.0]);
    assert_eq!(transform.size, [6.0, 2.0, 4.0]);
    assert_eq!(scene.primary_anchor(), Some(Vec3::new(-3.0, 1.0, 2.0)));
    assert!(
        !scene.is_part(decal),
        "so a drag of it stops against nothing"
    );

    scene.set_selected([light]);
    let transform = scene
        .selected_transform()
        .expect("a lamp moves by its part");
    assert_eq!(transform.position, [4.0, 6.0, 0.0]);
}

#[test]
fn editor_viewport_draws_decals() {
    use asterune_game_core::instance::{ClassId, InstanceComponent};

    let _root = PROJECT_ROOT_LOCK
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    let Ok(mut viewport) = EditorViewport::new(320, 180) else {
        eprintln!("skipping: no compatible GPU adapter");
        return;
    };
    let root = asterune_testkit::scratch_path("editor-decal");
    std::fs::create_dir_all(root.join("images")).unwrap();
    image::RgbaImage::from_pixel(8, 8, image::Rgba([220, 30, 30, 255]))
        .save(root.join("images/Sign.png"))
        .unwrap();
    assets::set_project_root(Some(root.clone()));

    fn settled(viewport: &mut EditorViewport) -> Vec<u8> {
        let mut last = viewport.render().unwrap().rgba;
        for _ in 0..120 {
            let next = viewport.render().unwrap().rgba;
            if next == last {
                return next;
            }
            last = next;
        }
        panic!("the editor camera never settled");
    }

    let mut world = World::new_with_context(RuntimeContext::Studio);
    let part = world.spawn(asterune_game_core::world_api::Object::block());
    world.set_instance_parent(part, Some(world.world_root_id()));
    world
        .object_mut(part)
        .unwrap()
        .renderable
        .as_mut()
        .unwrap()
        .color = [0.1, 0.1, 0.9, 1.0];
    viewport.scene.set_world(&viewport.gfx, world);
    assert_eq!(viewport.scene.meshes().count(), 1, "the part alone");
    let bare = settled(&mut viewport);

    let mut world = viewport.scene.world.take().unwrap();
    let decal = world.instances_mut().allocate(
        ClassId::Decal,
        "Decal",
        InstanceComponent::FaceAppearance(FaceAppearanceComponent::new(false)),
    );
    let _ = world.instances_mut().set_parent(decal, Some(part));
    let dress = |world: &mut World, texture: &str, face: u8| {
        if let Some(node) = world.node_mut(decal)
            && let InstanceComponent::FaceAppearance(value) = &mut node.component
        {
            value.texture = texture.to_owned();
            value.face = face;
        }
    };
    viewport.scene.set_world(&viewport.gfx, world);
    assert_eq!(
        viewport.scene.meshes().count(),
        1,
        "a decal with no texture draws nothing"
    );

    let mut seen = 0;
    for face in 0u8..6 {
        let mut world = viewport.scene.world.take().unwrap();
        dress(&mut world, "asset://images/Sign.png", face);
        viewport.scene.set_world(&viewport.gfx, world);
        assert_eq!(
            viewport.scene.meshes().count(),
            2,
            "face {face}: the part, and the picture on it"
        );
        if settled(&mut viewport) != bare {
            seen += 1;
        }
    }
    assert!(
        seen >= 3,
        "a box shows three of its faces; {seen} of them drew the decal"
    );

    let mut world = viewport.scene.world.take().unwrap();
    dress(&mut world, "asset://images/Gone.png", 5);
    viewport.scene.set_world(&viewport.gfx, world);
    assert_eq!(
        viewport.scene.meshes().count(),
        1,
        "nothing to draw, and the part is still drawn"
    );

    let mut world = viewport.scene.world.take().unwrap();
    dress(&mut world, "asset://images/Sign.png", 5);
    viewport.scene.set_world(&viewport.gfx, world);
    assert_eq!(viewport.scene.meshes().count(), 2);
    let mut world = World::from_instance_arena(
        RuntimeContext::Studio,
        viewport.scene.world.as_ref().unwrap().instances().share(),
    )
    .unwrap();
    world
        .object_mut(part)
        .unwrap()
        .renderable
        .as_mut()
        .unwrap()
        .transparency = 1.0;
    viewport.scene.set_world(&viewport.gfx, world);
    assert_eq!(
        viewport.scene.meshes().count(),
        0,
        "the decal is hidden with its part"
    );
    std::fs::remove_dir_all(&root).ok();
}

#[test]
fn editor_viewport_draws_local_lights() {
    use asterune_game_core::instance::{ClassId, InstanceComponent};

    let Ok(mut viewport) = EditorViewport::new(320, 180) else {
        eprintln!("skipping: no compatible GPU adapter");
        return;
    };
    let scene = |lit: bool| {
        let mut world = World::new_with_context(RuntimeContext::Studio);
        world.lighting.style = LIGHTING_STYLE_REALISTIC;
        world.lighting.clock_time = 0.0;
        world.lighting.brightness = 0.0;
        world.lighting.ambient = [0.0; 3];
        world.lighting.outdoor_ambient = [0.0; 3];
        let floor = world.spawn(asterune_game_core::world_api::Object::block());
        world.set_instance_parent(floor, Some(world.world_root_id()));
        {
            {
                let pose = asterune_game_core::instance::object::Pose::new(
                    Vec3::new(0.0, -0.14, 0.0),
                    world.world_pose(floor).unwrap().rotation,
                );
                world.instances_mut().set_world_frame(floor, pose);
            }
            world
                .object_mut(floor)
                .unwrap()
                .geometry
                .as_mut()
                .unwrap()
                .size = Vec3::new(6.72, 0.28, 6.72);
            world
                .object_mut(floor)
                .unwrap()
                .renderable
                .as_mut()
                .unwrap()
                .color = [0.8, 0.8, 0.8, 1.0];
            world.object_mut(floor).unwrap().body = None;
        }
        let fixture = world.spawn(asterune_game_core::world_api::Object::block());
        world.set_instance_parent(fixture, Some(world.world_root_id()));
        {
            {
                let pose = asterune_game_core::instance::object::Pose::new(
                    Vec3::new(0.0, 1.12, 0.0),
                    world.world_pose(fixture).unwrap().rotation,
                );
                world.instances_mut().set_world_frame(fixture, pose);
            }
            world
                .object_mut(fixture)
                .unwrap()
                .geometry
                .as_mut()
                .unwrap()
                .size = Vec3::splat(0.14);
            world.object_mut(fixture).unwrap().body = None;
        }
        let lamp = world.create_instance(ClassId::PointLight).unwrap();
        let _ = world.instances_mut().set_parent(lamp, Some(fixture));
        if let Some(node) = world.node_mut(lamp)
            && let InstanceComponent::Light(light) = &mut node.component
        {
            light.enabled = lit;
            light.brightness = 4.0;
            light.range = 4.48;
            light.shadows = false;
        }
        world
    };
    let mut mean = |lit: bool| {
        viewport.scene.set_world(&viewport.gfx, scene(lit));
        viewport.scene.frame_all();
        viewport.settle_camera();
        let frame = viewport.render().unwrap();
        frame
            .rgba
            .as_chunks::<4>()
            .0
            .iter()
            .map(|pixel| u64::from(pixel[1]))
            .sum::<u64>() as f64
            / (frame.rgba.len() / 4) as f64
    };
    let dark = mean(false);
    let lit = mean(true);
    assert!(
        lit > dark + 5.0,
        "the lamp adds light: {dark:.1} unlit, {lit:.1} lit"
    );
}

fn scene_with_a_part() -> EditorScene {
    let mut world = World::new_with_context(RuntimeContext::Studio);
    let part = world.spawn(asterune_game_core::world_api::Object::block());
    world.set_instance_parent(part, Some(world.world_root_id()));
    {
        let mut at = world.world_pose(part).unwrap();
        at.position = Vec3::ZERO;
        world.set_object_world_frame(part, "Transform", at).unwrap();
    }
    let mut scene = EditorScene::new();
    scene.set_size(1600, 900);
    scene.world = Some(world);
    scene.set_selected([part]);
    scene.camera_mut().place(Vec3::ZERO, 30.0, 0.7, 0.45);
    scene
}

fn pixel(scene: &EditorScene, point: Vec3) -> (f32, f32) {
    let [x, y] = scene.world_to_screen(point).expect("in view");
    (x, y)
}

#[test]
fn axis_drag_keeps_grabbed_point_under_pointer() {
    let scene = scene_with_a_part();
    let from = pixel(&scene, Vec3::X * 2.0);
    let to = pixel(&scene, Vec3::X * 9.0);
    let amount = scene
        .axis_drag_exact(Vec3::ZERO, Vec3::X, from, to)
        .expect("X lies across the view");
    assert!((amount - 7.0).abs() < 1e-2, "perspective and all: {amount}");
}

#[test]
fn plane_drag_tracks_pointer() {
    let scene = scene_with_a_part();
    let from = pixel(&scene, Vec3::new(1.0, 0.0, 1.0));
    let to = pixel(&scene, Vec3::new(6.0, 0.0, -3.0));
    let (a, b) = scene
        .plane_drag_exact(Vec3::ZERO, Vec3::X, Vec3::Z, from, to)
        .expect("the ground plane faces the camera");
    assert!((a - 5.0).abs() < 1e-2 && (b + 4.0).abs() < 1e-2, "{a}, {b}");
}

#[test]
fn ring_rotation_matches_pointer_arc() {
    let scene = scene_with_a_part();
    let radius = 4.0;
    let start = Vec3::X * radius;
    let at = |degrees: f32| pixel(&scene, Quat::from_rotation_y(degrees.to_radians()) * start);
    let turned = scene
        .rotation_drag_exact(Vec3::ZERO, Vec3::Y, radius, at(0.0), at(40.0), 0.0)
        .expect("Y faces the camera well enough");
    assert!((turned - 40.0).abs() < 0.5, "{turned}");
    let mut previous = 0.0;
    for degrees in (20..=300).step_by(20) {
        previous = scene
            .rotation_drag_exact(
                Vec3::ZERO,
                Vec3::Y,
                radius,
                at(0.0),
                at(degrees as f32),
                previous,
            )
            .unwrap();
    }
    assert!(
        (previous - 300.0).abs() < 1.0,
        "the turn kept counting: {previous}"
    );
    let back = scene
        .rotation_drag_exact(Vec3::ZERO, Vec3::Y, radius, at(0.0), at(-30.0), 0.0)
        .unwrap();
    assert!(
        (back + 30.0).abs() < 0.5,
        "and turns the other way too: {back}"
    );
}

#[test]
fn edge_on_ring_supports_rotation() {
    let mut scene = scene_with_a_part();
    scene.camera_mut().place(Vec3::ZERO, 30.0, 0.3, 0.0);
    let from = pixel(&scene, Vec3::new(0.0, 0.0, 4.0).normalize() * 4.0);
    let turned = scene
        .rotation_drag_exact(Vec3::ZERO, Vec3::Y, 4.0, from, (from.0 + 60.0, from.1), 0.0)
        .expect("a drag along the line turns it");
    assert!(turned.abs() > 5.0, "{turned}");
}

#[test]
fn collider_overlay_shows_empty_object_axes() {
    let mut world = World::new_with_context(RuntimeContext::Studio);
    let root = world.world_root_id();
    let wall = world.spawn(asterune_game_core::world_api::Object::collider(Vec3::new(
        4.0, 2.0, 0.5,
    )));
    world.set_instance_parent(wall, Some(root));
    let point = world.create_object("Point");
    world.set_instance_parent(point, Some(root));
    let mut scene = EditorScene::new();
    scene.world = Some(world);
    scene.set_grid_visible(false);
    scene.set_markers_visible(false);
    let (hidden, _) = scene.overlay_counts();
    scene.set_colliders_visible(true);
    let (shown, _) = scene.overlay_counts();
    assert_eq!(shown - hidden, 24, "the invisible wall's box: 12 edges");
    scene.set_colliders_visible(false);
    let (_, before) = scene.overlay_counts();
    scene.set_selected([point]);
    let (_, selected) = scene.overlay_counts();
    assert_eq!(selected - before, 6, "three axes");
}

#[test]
fn composition_marks_follow_selection_and_focus() {
    use asterune_game_core::instance::object::ComponentKind;
    let mut world = World::new_with_context(RuntimeContext::Studio);
    let block = world.spawn(asterune_game_core::world_api::Object::block());
    world.set_instance_parent(block, Some(world.world_root_id()));
    let point = world.create_object("Point");
    world.set_instance_parent(point, Some(world.world_root_id()));
    let mut scene = EditorScene::new();
    scene.world = Some(world);
    scene.set_grid_visible(false);
    let (bare, marks) = scene.overlay_counts();

    scene.set_selected([block]);
    scene.set_grid_visible(false);
    let (occluded, selected) = scene.overlay_counts();
    assert!(
        occluded > bare,
        "its collider is drawn: {occluded} > {bare}"
    );

    scene.set_component_focus(vec![(block, ComponentKind::RigidBody)]);
    assert!(
        scene.overlay_counts().1 > selected,
        "the body's centre of mass"
    );
    scene.set_component_focus(Vec::new());
    assert_eq!(scene.overlay_counts().1, selected);

    scene.set_points_visible(true);
    assert_eq!(
        scene.overlay_counts().1,
        selected + 6,
        "the point's three axes"
    );
    let _ = marks;
}

#[test]
fn rig_selection_draws_shot_and_rail_curve() {
    use asterune_game_core::instance::object::{
        BuiltinComponent, CameraRig, Composer, Dolly, Orbit,
    };
    use asterune_game_core::world_api::Object;
    let mut world = World::new_with_context(RuntimeContext::Studio);
    let root = world.world_root_id();
    let target = world.spawn(Object::empty().at(Vec3::new(0.0, 1.0, 0.0)));
    world.set_instance_parent(target, Some(root));
    let rig = world.spawn(Object::empty());
    world.set_instance_parent(rig, Some(root));
    world
        .add_builtin(rig, BuiltinComponent::CameraRig(CameraRig::default()))
        .unwrap();
    world
        .add_builtin(
            rig,
            BuiltinComponent::Orbit(Orbit {
                target: Some(target),
                distance: 8.0,
                pitch: 0.0,
                height: 0.0,
                ..Default::default()
            }),
        )
        .unwrap();
    world
        .add_builtin(
            rig,
            BuiltinComponent::Composer(Composer {
                target: Some(target),
                ..Default::default()
            }),
        )
        .unwrap();
    let path = world.create_object("Rail");
    world.set_instance_parent(path, Some(root));
    let rail = asterune_game_core::instance::object::Curve::through(
        [0.0, 5.0, 10.0].map(|x| Vec3::new(x, 2.0, 20.0)),
    );
    world
        .add_builtin(path, BuiltinComponent::Curve(rail))
        .unwrap();
    let dolly = world.spawn(Object::empty());
    world.set_instance_parent(dolly, Some(root));
    world
        .add_builtin(dolly, BuiltinComponent::CameraRig(CameraRig::default()))
        .unwrap();
    world
        .add_builtin(
            dolly,
            BuiltinComponent::Dolly(Dolly {
                path: Some(path),
                ..Default::default()
            }),
        )
        .unwrap();
    let shot = world.preview_rig_shot(rig).expect("an orbit's shot");
    assert!(
        shot.position.distance(Vec3::new(0.0, 1.0, 8.0)) < 1e-3,
        "{}",
        shot.position
    );

    let mut scene = EditorScene::new();
    scene.set_size(1600, 900);
    scene.world = Some(world);
    scene.set_grid_visible(false);
    scene.set_markers_visible(false);
    let (_, bare) = scene.overlay_counts();
    scene.set_selected([rig]);
    let (_, marked) = scene.overlay_counts();
    assert!(marked - bare >= 20, "a frustum at least: {bare} → {marked}");
    let lines = scene.lines.borrow().1.clone();
    assert!(
        lines
            .iter()
            .any(|vertex| Vec3::from_array(vertex.position).distance(shot.position) < 1e-3),
        "the frustum starts at the shot"
    );
    scene.set_selected([path]);
    scene.overlay_counts();
    let lines = scene.lines.borrow().1.clone();
    for x in [0.0, 5.0, 10.0] {
        let point = Vec3::new(x, 2.0, 20.0);
        assert!(
            lines
                .iter()
                .any(|vertex| Vec3::from_array(vertex.position).distance(point) < 1e-3),
            "the rail's line, drawn as its Curve, runs through {point}"
        );
    }
}

#[test]
fn rig_supports_preview_and_pilot() {
    use asterune_game_core::instance::object::{BuiltinComponent, CameraRig, Follow};
    use asterune_game_core::world::RigWrite;
    use asterune_game_core::world_api::Object;
    let mut world = World::new_with_context(RuntimeContext::Studio);
    let root = world.world_root_id();
    let target = world.spawn(Object::empty().at(Vec3::new(0.0, 1.0, 0.0)));
    world.set_instance_parent(target, Some(root));
    let rig = world.spawn(Object::empty());
    world.set_instance_parent(rig, Some(root));
    world
        .add_builtin(
            rig,
            BuiltinComponent::CameraRig(CameraRig {
                field_of_view: 35.0,
                ..Default::default()
            }),
        )
        .unwrap();
    world
        .add_builtin(
            rig,
            BuiltinComponent::Follow(Follow {
                target: Some(target),
                offset: Vec3::new(0.0, 2.0, 10.0),
                ..Default::default()
            }),
        )
        .unwrap();
    let mut scene = EditorScene::new();
    scene.set_size(1600, 900);
    scene.world = Some(world);
    assert_eq!(scene.previewed_rig(), None, "nothing selected");
    scene.set_selected([rig, target]);
    assert_eq!(scene.previewed_rig(), None, "one rig alone");
    scene.set_selected([rig]);
    assert_eq!(scene.previewed_rig(), Some(rig));
    let view = scene.rig_preview_view(rig, (480, 270)).expect("a picture");
    assert_eq!(view.world, Some(u32::MAX));
    assert!(Vec3::from_array(view.eye).distance(Vec3::new(0.0, 3.0, 10.0)) < 1e-3);
    let [x, y, w, h] = EditorScene::rig_preview_rect(1600.0, 900.0).unwrap();
    assert!(
        x + w < 1600.0 && y + h < 900.0 && (w / h - 16.0 / 9.0).abs() < 1e-3,
        "a corner at the view's shape"
    );

    assert!(scene.pilot(Some(rig)));
    assert_eq!(scene.piloted_rig(), Some(rig));
    assert_eq!(scene.previewed_rig(), None, "the view is the rig now");
    assert!(
        scene.camera_ref().eye().distance(Vec3::new(0.0, 3.0, 10.0)) < 1e-2,
        "{}",
        scene.camera_ref().eye()
    );
    assert!(
        (scene.camera_ref().field_of_view().to_degrees() - 35.0).abs() < 1e-3,
        "its lens"
    );
    assert!(
        scene.pilot_writes().is_none(),
        "nothing written until the camera moves"
    );
    scene.camera_mut().pan(40.0, 0.0);
    let (written, writes) = scene.pilot_writes().expect("moved");
    assert_eq!(written, rig);
    let offset = writes
        .iter()
        .find_map(|(name, value)| match (*name, value) {
            ("Follow.Offset", RigWrite::Vector(v)) => Some(*v),
            _ => None,
        });
    let eye = scene.camera_ref().eye();
    assert!(
        offset.is_some_and(|offset| (Vec3::new(0.0, 1.0, 0.0) + offset).distance(eye) < 1e-3),
        "{writes:?}"
    );
    assert!(
        writes.iter().any(|(name, _)| *name == "Rotation"),
        "nothing aims it: it takes the camera's turn"
    );
    assert!(scene.pilot_writes().is_none(), "told once");
    scene.pilot(None);
    assert_eq!(scene.piloted_rig(), None);
    assert!(
        (scene.camera_ref().field_of_view().to_degrees() - 35.0).abs() > 1e-3,
        "the editor's lens again"
    );
}

fn drawn_in(scene: &EditorScene, colour: [f32; 4]) -> Vec<Vec3> {
    scene.overlay_counts();
    let lines = scene.lines.borrow();
    lines
        .1
        .iter()
        .filter(|vertex| vertex.color == colour)
        .map(|vertex| Vec3::from(vertex.position))
        .collect()
}

#[test]
fn remote_selection_uses_user_color() {
    let mut scene = scene_with_a_part();
    let part = scene.selected[0];
    scene.set_selected([]);
    let red = [0.9, 0.2, 0.3, 1.0];
    assert!(drawn_in(&scene, red).is_empty());
    scene.set_people(vec![PersonMark {
        colour: red,
        selection: vec![part],
        pointer: Some((Vec3::new(1.0, 0.0, 0.0), Vec3::Y)),
        ..Default::default()
    }]);
    let lines = drawn_in(&scene, red);
    assert_eq!(lines.len(), 2 * (12 + 17));
    assert!(
        lines.contains(&Vec3::new(1.0, 0.25, 0.0)),
        "the pointer's stem stands along the normal"
    );
    let on_ring = lines
        .iter()
        .filter(|at| {
            at.y.abs() < 1e-5 && ((**at - Vec3::new(1.0, 0.0, 0.0)).length() - 0.2).abs() < 1e-4
        })
        .count();
    assert_eq!(on_ring, 32, "the ring lies on the surface around the point");

    scene.set_selected([part]);
    assert_eq!(drawn_in(&scene, red).len(), 2 * 17);

    scene.set_selected([]);
    let moved = glam::Affine3A::from_translation(Vec3::new(0.0, 7.0, 0.0));
    scene.set_people(vec![PersonMark {
        colour: red,
        selection: vec![part],
        dragging: vec![(part, moved)],
        ..Default::default()
    }]);
    let lines = drawn_in(&scene, red);
    assert_eq!(lines.len(), 24, "one box, at the drag");
    let lowest = lines.iter().map(|at| at.y).fold(f32::MAX, f32::min);
    assert!(lowest > 5.0, "around y = 7, not the part's rest: {lowest}");

    scene.set_people(Vec::new());
    assert!(drawn_in(&scene, red).is_empty());
}

#[test]
fn remote_group_selection_outlines_parts() {
    use asterune_game_core::world_api::Object;
    let mut scene = scene_with_a_part();
    let part = scene.selected[0];
    scene.set_selected([]);
    let world = scene.world.as_mut().unwrap();
    let root = world.world_root_id();
    let group = world.spawn(Object::empty());
    world.set_instance_parent(group, Some(root));
    let far = world.spawn(Object::block().at(Vec3::new(10.0, 0.0, 0.0)));
    world.set_instance_parent(far, Some(group));
    world.set_instance_parent(part, Some(group));
    let red = [0.9, 0.2, 0.3, 1.0];
    scene.set_people(vec![PersonMark {
        colour: red,
        selection: vec![group],
        ..Default::default()
    }]);
    let lines = drawn_in(&scene, red);
    assert_eq!(lines.len(), 24, "one box round the group");
    let reach = lines.iter().map(|at| at.x).fold(f32::MIN, f32::max);
    assert!(reach > 10.0, "it reaches the far part: {reach}");

    let moved = glam::Affine3A::from_translation(Vec3::new(0.0, 7.0, 0.0));
    scene.set_people(vec![PersonMark {
        colour: red,
        selection: vec![group],
        dragging: vec![(group, moved)],
        ..Default::default()
    }]);
    let lines = drawn_in(&scene, red);
    assert_eq!(lines.len(), 24);
    let lowest = lines.iter().map(|at| at.y).fold(f32::MAX, f32::min);
    assert!(lowest > 5.0, "around y = 7: {lowest}");
}

#[test]
fn hover_tints_target() {
    let mut viewport = EditorViewport::new(64, 48).expect("GPU adapter");
    let mut world = World::new_with_context(RuntimeContext::Studio);
    let pointed = world.spawn(asterune_game_core::world_api::Object::block());
    let other =
        world.spawn(asterune_game_core::world_api::Object::block().at(Vec3::new(4.0, 0.0, 0.0)));
    let last =
        world.spawn(asterune_game_core::world_api::Object::block().at(Vec3::new(8.0, 0.0, 0.0)));
    for part in [pointed, other, last] {
        world
            .object_mut(part)
            .unwrap()
            .renderable
            .as_mut()
            .unwrap()
            .color = [0.5, 0.5, 0.5, 1.0];
    }
    let document = world.data_model.instances;
    viewport
        .scene
        .set_scene(
            &viewport.gfx,
            asterune_game_core::DocumentScene {
                arena: document.share(),
                frame: false,
            },
        )
        .unwrap();
    let colour = |viewport: &EditorViewport, part| {
        viewport.scene.prepare(&viewport.gfx);
        let at = viewport
            .scene
            .mesh_sources
            .iter()
            .position(|source| source.id == part)
            .unwrap();
        viewport.scene.meshes[at].drawn_colour().expect("placed")
    };
    let own = colour(&viewport, pointed);
    let red = [1.0, 0.0, 0.0, 1.0];
    viewport.scene.set_people(vec![PersonMark {
        colour: red,
        hovered: Some(pointed),
        ..Default::default()
    }]);
    let tinted = colour(&viewport, pointed);
    let expected = [
        own[0] + (1.0 - own[0]) * 0.18,
        own[1] * 0.82,
        own[2] * 0.82,
        own[3],
    ];
    for (got, want) in tinted.iter().zip(expected) {
        assert!((got - want).abs() < 1e-4, "{tinted:?} vs {expected:?}");
    }
    assert_eq!(
        colour(&viewport, other),
        own,
        "only what the pointer is over"
    );
    viewport.scene.set_people(vec![PersonMark {
        colour: red,
        hovered: Some(other),
        ..Default::default()
    }]);
    assert_eq!(colour(&viewport, pointed), own, "its own colour again");
    assert_ne!(colour(&viewport, other), own);
    viewport.scene.set_people(Vec::new());
    assert_eq!(colour(&viewport, other), own);

    viewport.scene.set_people(vec![PersonMark {
        colour: red,
        hovered: Some(last),
        ..Default::default()
    }]);
    assert_ne!(colour(&viewport, last), own);
    let mut fewer = document.share();
    fewer.destroy(pointed).unwrap();
    viewport
        .scene
        .set_scene(
            &viewport.gfx,
            asterune_game_core::DocumentScene {
                arena: fewer,
                frame: false,
            },
        )
        .unwrap();
    viewport.scene.set_people(Vec::new());
    assert_eq!(colour(&viewport, last), own, "untinted in its new place");
}

#[test]
fn remote_camera_draws_avatar() {
    let Ok(mut viewport) = EditorViewport::new(96, 64) else {
        eprintln!("no GPU adapter; skipping");
        return;
    };
    let world = World::new_with_context(RuntimeContext::Studio);
    let document = world.data_model.instances;
    viewport
        .scene
        .set_scene(
            &viewport.gfx,
            asterune_game_core::DocumentScene {
                arena: document.share(),
                frame: false,
            },
        )
        .unwrap();
    let before = viewport.scene.meshes().count();
    let eye = viewport.scene.camera.eye();
    let ahead = viewport.scene.camera.focus();
    let at = eye + (ahead - eye).normalize() * 6.0;
    let red = [0.9, 0.1, 0.1, 1.0];
    viewport.scene.set_people(vec![PersonMark {
        colour: red,
        camera: Some((at, Quat::IDENTITY)),
        ..Default::default()
    }]);
    assert!(
        viewport.scene.sync_people(&viewport.gfx),
        "a new avatar draws the world again"
    );
    assert!(
        !viewport.scene.sync_people(&viewport.gfx),
        "nothing moved since"
    );
    let avatar: Vec<&GpuMesh> = viewport.scene.meshes().skip(before).collect();
    assert_eq!(avatar.len(), 3, "a body and two eyes, no view cone");
    assert!(
        avatar.iter().all(|mesh| !mesh.is_neon()),
        "self-lit without a glow halo over its eyes"
    );
    let (centre, _) = avatar[0].world_sphere();
    assert!(
        centre.distance(at) < 1e-4,
        "the body is at their eye: {centre}"
    );
    let frame = viewport.render().unwrap();
    let (width, height) = (frame.width as usize, frame.height as usize);
    let middle = (height / 2 * width + width / 2) * 4;
    let [r, g, b] = [
        frame.rgba[middle],
        frame.rgba[middle + 1],
        frame.rgba[middle + 2],
    ];
    assert!(
        r > g.saturating_add(40) && r > b.saturating_add(40),
        "their colour in the middle of the view: {r} {g} {b}"
    );

    viewport.scene.set_people(Vec::new());
    assert!(viewport.scene.sync_people(&viewport.gfx));
    assert_eq!(viewport.scene.meshes().count(), before);
}

#[test]
fn terrain_opens_behind_spawn() {
    use asterune_game_core::instance::terrain::TerrainMaterial;
    let mut world = World::new_with_context(RuntimeContext::Studio);
    let spawn = world.spawn(
        asterune_game_core::world_api::Object::block()
            .anchored()
            .at(Vec3::new(40.0, 20.0, -10.0)),
    );
    let definition = asterune_game_core::instance::ecs::ComponentDef::new("SpawnPoint").field(
        asterune_game_core::world_api::FieldDef::boolean("Enabled", true),
    );
    let arena = world.instances_mut();
    let (key, _) = arena.define_component(definition).unwrap();
    arena.add_component(spawn, key, &[]).unwrap();
    let field = &mut world.terrain_mut().unwrap().field;
    let (low, high) = (glam::IVec2::splat(-300), glam::IVec2::splat(300));
    asterune_game_core::terrain::landscape::flat(field, low, high, 20.0, TerrainMaterial::GRASS);
    let (low, high) = (glam::IVec2::new(-300, 8), glam::IVec2::splat(300));
    asterune_game_core::terrain::landscape::flat(field, low, high, 32.0, TerrainMaterial::ROCK);
    let (feet, _) = world.stand_on(spawn).unwrap();

    let mut scene = EditorScene::new();
    scene.set_size(1600, 900);
    scene.world = Some(world);
    scene.frame_opened();
    let camera = scene.camera_ref();
    assert!((camera.eye() - feet).length() < 30.0, "{}", camera.eye());
    assert!(camera.eye().z > feet.z, "a pad faces -Z: {}", camera.eye());
    assert!(
        camera.eye().y > 32.0,
        "clear of the cliff: {}",
        camera.eye()
    );
}

#[test]
fn camera_targets_framed_terrain() {
    use asterune_game_core::instance::terrain::TerrainMaterial;
    let mut world = World::new_with_context(RuntimeContext::Studio);
    let field = &mut world.terrain_mut().unwrap().field;
    let (low, high) = (glam::IVec2::splat(-300), glam::IVec2::splat(300));
    asterune_game_core::terrain::landscape::flat(field, low, high, 20.0, TerrainMaterial::GRASS);

    let mut scene = EditorScene::new();
    scene.set_size(1600, 900);
    scene.world = Some(world);
    scene.frame_spot(60.0, -80.0);
    while scene.camera_mut().advance(0.1) {}
    let camera = scene.camera_ref();
    let spot = Vec3::new(60.0, 20.0, -80.0);
    assert!(camera.focus().distance(spot) < 0.1, "{}", camera.focus());
    assert!(camera.eye().y > 40.0, "above the land: {}", camera.eye());
}

#[test]
fn terrain_selection_frames_from_above() {
    use asterune_game_core::instance::terrain::TerrainMaterial;
    let mut world = World::new_with_context(RuntimeContext::Studio);
    let field = &mut world.terrain_mut().unwrap().field;
    let (low, high) = (glam::IVec2::splat(-300), glam::IVec2::splat(300));
    asterune_game_core::terrain::landscape::flat(field, low, high, 20.0, TerrainMaterial::GRASS);
    let at = |y: f32| asterune_game_core::world_api::Object::block().at(Vec3::new(0.0, y, 0.0));
    let (house, vault) = (world.spawn(at(22.0)), world.spawn(at(0.0)));

    let mut scene = EditorScene::new();
    scene.set_size(1600, 900);
    scene.world = Some(world);
    let [over, under] = [house, vault].map(|id| {
        scene.camera_mut().place(Vec3::ZERO, 50.0, 0.0, -1.2);
        scene.set_selected([id]);
        assert!(scene.frame_selected());
        while scene.camera_mut().advance(0.1) {}
        scene.camera_ref().eye().y
    });
    assert!(over > 20.0, "the house from over the land: {over}");
    assert!(
        under < 0.0,
        "what is buried from where the view was: {under}"
    );
}
