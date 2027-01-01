use asterune_game_core::instance::geometry::EditableMesh;
use asterune_game_core::instance::object::{Geometry, GeometrySource};
use asterune_game_core::instance::{GeometryComponent, SurfaceAppearanceComponent};
use asterune_game_core::world_api::Object;

use super::*;
use crate::editor_view::EditorViewport;

fn grid(cells: u32) -> EditableMesh {
    let mut mesh = EditableMesh::with_capacity(
        ((cells + 1) * (cells + 1)) as usize,
        (cells * cells) as usize,
    );
    let step = 2.0 / cells as f32;
    for z in 0..=cells {
        for x in 0..=cells {
            mesh.add_vertex(Vec3::new(
                -1.0 + x as f32 * step,
                0.0,
                -1.0 + z as f32 * step,
            ));
        }
    }
    let at = |x: u32, z: u32| z * (cells + 1) + x;
    for z in 0..cells {
        for x in 0..cells {
            mesh.add_face(&[at(x, z), at(x, z + 1), at(x + 1, z + 1), at(x + 1, z)]);
        }
    }
    mesh
}

fn spawn(world: &mut World, spec: asterune_game_core::world_api::ObjectSpec) -> InstanceId {
    let id = world.spawn(spec);
    world.set_instance_parent(id, Some(world.world_root_id()));
    id
}

fn viewport() -> (EditorViewport, InstanceId, InstanceId) {
    let mut viewport = EditorViewport::new(160, 120).expect("GPU adapter");
    let mut world = World::new_with_context(RuntimeContext::Studio);
    let size = Vec3::new(4.0, 0.2, 4.0);
    let geometry = Geometry {
        stamp: 0,
        size,
        source: GeometrySource::Mesh(Box::new(GeometryComponent::from_mesh(grid(24)))),
    };
    let sheet = spawn(
        &mut world,
        Object::block().size(size).anchored().with(geometry),
    );
    let block = spawn(
        &mut world,
        Object::block()
            .size(Vec3::new(1.0, 2.0, 3.0))
            .at(Vec3::new(5.0, 0.0, 0.0))
            .anchored(),
    );
    viewport.scene.set_world(&viewport.gfx, world);
    viewport.scene.look_at(Vec3::new(0.0, 6.0, 6.0), Vec3::ZERO);
    viewport.settle_camera();
    (viewport, sheet, block)
}

fn settle(viewport: &mut EditorViewport) {
    let until = std::time::Instant::now() + std::time::Duration::from_secs(10);
    while viewport.scene.sync_lods(&viewport.gfx) {
        assert!(std::time::Instant::now() < until, "chains still pending");
        std::thread::sleep(std::time::Duration::from_millis(2));
    }
}

#[test]
fn mesh_stats_count_selection_and_force_level() {
    let (mut viewport, sheet, block) = viewport();
    assert!(viewport.scene.mesh_stats().is_none(), "nothing selected");

    viewport.scene.set_selected([sheet]);
    settle(&mut viewport);
    let stats = viewport.scene.mesh_stats().expect("stats");
    assert_eq!(stats.objects, 1);
    assert_eq!(stats.full.triangles, 24 * 24 * 2, "two triangles a cell");
    assert_eq!(
        stats.drawn, stats.full,
        "drawn whole unless a level is shown"
    );
    assert_eq!(stats.size, [4.0, 0.2, 4.0], "one Object: its size");
    assert_eq!(stats.materials, 1);
    assert!(
        stats.full.bytes >= stats.full.vertices * 32 + stats.full.triangles * 12,
        "{:?}",
        stats.full
    );
    let lod = stats.lod.expect("levels measured");
    assert!(lod.levels > 1, "a flat grid simplifies: {lod:?}");
    assert_eq!((lod.level, lod.forced), (Some(0), None));

    viewport.scene.set_forced_lod(Some(1));
    settle(&mut viewport);
    let forced = viewport.scene.mesh_stats().expect("stats");
    assert!(
        forced.drawn.triangles < forced.full.triangles / 2 + 1,
        "level 1 sheds half: {:?}",
        forced.drawn
    );
    assert_eq!(forced.full, stats.full, "full detail is unchanged");
    let lod = forced.lod.expect("levels");
    assert_eq!((lod.level, lod.forced), (Some(1), Some(1)));
    viewport.scene.set_forced_lod(Some(99));
    settle(&mut viewport);
    assert_eq!(
        viewport.scene.mesh_stats().unwrap().lod.unwrap().level,
        Some(lod.levels - 1),
        "clamped to the last level"
    );

    viewport.scene.set_forced_lod(None);
    settle(&mut viewport);
    assert_eq!(
        viewport.scene.mesh_stats().unwrap().drawn,
        stats.full,
        "back to whole"
    );

    viewport.scene.set_selected([sheet, block]);
    settle(&mut viewport);
    let both = viewport.scene.mesh_stats().expect("stats");
    assert_eq!(both.objects, 2);
    assert_eq!(both.materials, 2, "the grid's and the block's");
    assert_eq!(both.size, [7.5, 2.0, 4.0]);
    assert_eq!(both.lod.expect("levels").level, Some(0));
}

fn drawn_triangles(viewport: &EditorViewport, id: InstanceId) -> u64 {
    drawn_geometry(viewport, id).figures().triangles
}

fn drawn_geometry(viewport: &EditorViewport, id: InstanceId) -> Rc<render::Geometry> {
    let scene = &viewport.scene;
    let index = scene
        .mesh_sources
        .iter()
        .position(|source| source.id == id)
        .expect("a mesh");
    Rc::clone(&scene.meshes[index].geometry)
}

#[test]
fn reselecting_reuses_chain() {
    let (mut viewport, sheet, block) = viewport();
    viewport.scene.set_selected([sheet]);
    viewport.scene.set_forced_lod(Some(1));
    settle(&mut viewport);
    let first = drawn_geometry(&viewport, sheet);
    viewport.scene.set_forced_lod(None);
    viewport.scene.set_selected([block]);
    settle(&mut viewport);
    viewport.scene.set_selected([sheet]);
    viewport.scene.set_forced_lod(Some(1));
    assert!(
        !viewport.scene.sync_lods(&viewport.gfx),
        "nothing to wait for the second time"
    );
    assert!(Rc::ptr_eq(&drawn_geometry(&viewport, sheet), &first));
}

#[test]
fn clearing_forced_lod_restores_unselected_meshes() {
    let (mut viewport, sheet, block) = viewport();
    let whole = drawn_triangles(&viewport, sheet);
    viewport.scene.set_forced_lod(Some(1));
    settle(&mut viewport);
    assert!(drawn_triangles(&viewport, sheet) < whole);
    viewport.scene.set_selected([block]);
    viewport.scene.set_forced_lod(None);
    settle(&mut viewport);
    assert_eq!(drawn_triangles(&viewport, sheet), whole);
}

#[test]
fn far_look_activates_at_configured_lod() {
    use asterune_game_core::instance::object::{BuiltinComponent, FarLook};
    let root = asterune_testkit::scratch_path("editor-far-look");
    std::fs::create_dir_all(root.join("images")).unwrap();
    image::RgbaImage::from_pixel(8, 8, image::Rgba([230, 20, 20, 255]))
        .save(root.join("images/Far.png"))
        .unwrap();
    let _root = crate::project_assets::PROJECT_ROOT_LOCK
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    asterune_game_core::assets::set_project_root(Some(root.clone()));

    let mut viewport = EditorViewport::new(160, 120).expect("GPU adapter");
    let mut world = World::new_with_context(RuntimeContext::Studio);
    let size = Vec3::new(4.0, 0.2, 4.0);
    let geometry = Geometry {
        stamp: 0,
        size,
        source: GeometrySource::Mesh(Box::new(GeometryComponent::from_mesh(grid(24)))),
    };
    let sheet = spawn(
        &mut world,
        Object::block().size(size).anchored().with(geometry),
    );
    world
        .object_mut(sheet)
        .unwrap()
        .renderable
        .as_mut()
        .unwrap()
        .color = [0.1, 0.1, 0.9, 1.0];
    let look = FarLook {
        from_level: 2,
        color_map: Some("asset://images/Far.png".into()),
        ..FarLook::default()
    };
    world
        .add_builtin(sheet, BuiltinComponent::FarLook(look))
        .unwrap();
    viewport.scene.set_world(&viewport.gfx, world);
    viewport.scene.look_at(Vec3::new(0.0, 6.0, 0.5), Vec3::ZERO);
    viewport.settle_camera();

    let middle = |viewport: &mut EditorViewport, level: Option<usize>| -> [u8; 3] {
        viewport.scene.set_forced_lod(level);
        let until = std::time::Instant::now() + std::time::Duration::from_secs(10);
        while viewport.scene.sync_lods(&viewport.gfx) {
            assert!(
                std::time::Instant::now() < until,
                "the chains and the picture arrive"
            );
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
        let mut last = Vec::new();
        for _ in 0..240 {
            let frame = viewport.render().unwrap().rgba;
            if frame == last {
                break;
            }
            last = frame;
        }
        let at = (60 * 160 + 80) * 4;
        [last[at], last[at + 1], last[at + 2]]
    };
    let lead = |[r, g, b]: [u8; 3]| (i32::from(r) - i32::from(g), i32::from(r) - i32::from(b));

    let whole = middle(&mut viewport, None);
    let first = middle(&mut viewport, Some(1));
    assert_eq!(
        first, whole,
        "level 1 comes before the look's level 2: drawn in its own colour"
    );
    let far = middle(&mut viewport, Some(2));
    assert_eq!(
        viewport
            .scene
            .meshes()
            .filter(|mesh| !mesh.is_hidden())
            .count(),
        1,
        "the look in place of the mesh"
    );
    let ((red_over_green, red_over_blue), (_, own_red_over_blue)) = (lead(far), lead(whole));
    assert!(
        red_over_green > 40,
        "level 2 wears the red colour map, not a plain white: {far:?}"
    );
    assert!(
        red_over_blue > own_red_over_blue + 50,
        "red in place of its own blue: {far:?} vs {whole:?}"
    );
    let back = middle(&mut viewport, Some(0));
    assert_eq!(back, whole, "back to the whole mesh");
    asterune_game_core::assets::set_project_root(None);
}

fn save_halves(path: &std::path::Path, side: u32) {
    image::RgbaImage::from_fn(side, side, |x, _| {
        image::Rgba(if x < side / 2 {
            [20, 20, 230, 255]
        } else {
            [230, 20, 20, 255]
        })
    })
    .save(path)
    .unwrap();
}

fn viewport_with_pictures(root: &std::path::Path) -> EditorViewport {
    std::fs::create_dir_all(root.join("images")).unwrap();
    let (mut viewport, sheet, block) = viewport();
    let mut world = viewport.scene.world.take().unwrap();
    for (id, name, transparency) in [(sheet, "Sheet", 0.0), (block, "Block", 0.5)] {
        save_halves(&root.join(format!("images/{name}.png")), 1024);
        let object = world.object_mut(id).unwrap();
        let renderable = object.renderable.as_mut().unwrap();
        renderable.transparency = transparency;
        renderable.surface = Some(Box::new(SurfaceAppearanceComponent {
            color_map: format!("asset://images/{name}.png"),
            ..Default::default()
        }));
    }
    viewport.scene.set_world(&viewport.gfx, world);
    load_pictures(&mut viewport);
    viewport
}

fn load_pictures(viewport: &mut EditorViewport) {
    let until = std::time::Instant::now() + std::time::Duration::from_secs(20);
    while viewport.scene.sync_pictures(&viewport.gfx) {
        assert!(std::time::Instant::now() < until, "the pictures load");
        std::thread::sleep(std::time::Duration::from_millis(2));
    }
}

fn picture_widths(viewport: &EditorViewport) -> Vec<u32> {
    let meshes = viewport.scene.meshes();
    let views = meshes.flat_map(|mesh| mesh.texture_views());
    let mut widths: Vec<u32> = views.map(|view| view.texture().width()).collect();
    widths.sort_unstable();
    widths
}

fn allocated_without_world(viewport: &mut EditorViewport) -> Option<u64> {
    let EditorViewport { gfx, particles, .. } = viewport;
    gfx.set_interface_only(true);
    for _ in 0..4 {
        gfx.render_with_terrain(
            std::iter::empty(),
            None,
            None,
            particles,
            &crate::render::GuiRenderData::default(),
            Vec3::ZERO,
            glam::Mat4::IDENTITY,
            Default::default(),
            None,
        )
        .unwrap();
    }
    gfx.set_interface_only(false);
    gfx.device
        .poll(wgpu::PollType::wait_indefinitely())
        .unwrap();
    let report = gfx.device.generate_allocator_report();
    report.map(|report| report.total_allocated_bytes)
}

#[test]
fn covered_view_releases_and_restores_textures() {
    const PICTURE: i64 = 1024 * 1024 * 4;
    let root = asterune_testkit::scratch("editor-covered");
    let _root = crate::project_assets::PROJECT_ROOT_LOCK
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    asterune_game_core::assets::set_project_root(Some(root.clone()));
    let mut viewport = viewport_with_pictures(&root);
    assert_eq!(picture_widths(&viewport), [1024, 1024]);
    let shown = viewport.render().unwrap().rgba;
    let before = allocated_without_world(&mut viewport);

    viewport.scene.set_covered(&mut viewport.gfx, true);
    assert_eq!(picture_widths(&viewport), [256, 256]);
    assert!(
        !viewport.scene.sync_pictures(&viewport.gfx),
        "nothing loads"
    );
    if let (Some(before), Some(after)) = (before, allocated_without_world(&mut viewport)) {
        assert!(
            before as i64 - after as i64 > 2 * PICTURE,
            "{before} to {after} bytes"
        );
    }

    viewport.scene.set_covered(&mut viewport.gfx, false);
    let again = viewport.render_loaded().unwrap().0.rgba;
    let apart = shown
        .iter()
        .zip(&again)
        .map(|(a, b)| u64::from(a.abs_diff(*b)));
    let mean = apart.sum::<u64>() as f64 / shown.len() as f64;
    assert!(mean < 2.0, "the first frame back is {mean} levels off");
    load_pictures(&mut viewport);
    assert_eq!(picture_widths(&viewport), [1024, 1024]);
    asterune_game_core::assets::set_project_root(None);
}

#[test]
fn background_texture_edit_refreshes_preview() {
    let root = asterune_testkit::scratch("editor-covered-edit");
    let _root = crate::project_assets::PROJECT_ROOT_LOCK
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    asterune_game_core::assets::set_project_root(Some(root.clone()));
    let mut viewport = viewport_with_pictures(&root);

    viewport.scene.set_covered(&mut viewport.gfx, true);
    save_halves(&root.join("images/Sheet.png"), 512);
    asterune_game_core::assets::touch_assets(["asset://images/Sheet.png".to_owned()]);
    viewport.scene.sync_pictures(&viewport.gfx);
    viewport.scene.set_covered(&mut viewport.gfx, false);

    assert!(viewport.scene.sync_pictures(&viewport.gfx), "loading");
    assert_eq!(picture_widths(&viewport), [256, 256]);
    load_pictures(&mut viewport);
    assert_eq!(picture_widths(&viewport), [512, 1024]);
    asterune_game_core::assets::set_project_root(None);
}

#[test]
fn mesh_stats_track_selection_edits() {
    let (mut viewport, _, block) = viewport();
    viewport.scene.set_selected([block]);
    settle(&mut viewport);
    assert_eq!(viewport.scene.mesh_stats().unwrap().size, [1.0, 2.0, 3.0]);
    viewport.scene.update_transforms(
        &viewport.gfx,
        vec![asterune_game_core::DocumentTransform {
            id: block,
            position: Vec3::new(5.0, 0.0, 0.0),
            rotation: glam::Quat::IDENTITY,
            size: Vec3::new(2.0, 2.0, 2.0),
            component: None,
        }],
    );
    settle(&mut viewport);
    assert_eq!(viewport.scene.mesh_stats().unwrap().size, [2.0, 2.0, 2.0]);
}

#[test]
fn mesh_selection_triggers_lod_generation() {
    let mut viewport = EditorViewport::new(160, 120).expect("GPU adapter");
    let mut world = World::new_with_context(RuntimeContext::Studio);
    let size = Vec3::new(4.0, 0.2, 4.0);
    let sheet = |world: &mut World, cells: u32, x: f32| {
        spawn(
            world,
            Object::block()
                .size(size)
                .at(Vec3::new(x, 0.0, 0.0))
                .anchored()
                .with(Geometry {
                    stamp: 0,
                    size,
                    source: GeometrySource::Mesh(Box::new(GeometryComponent::from_mesh(grid(
                        cells,
                    )))),
                }),
        )
    };
    let first = sheet(&mut world, 24, 0.0);
    let second = sheet(&mut world, 16, -6.0);
    viewport.scene.set_world(&viewport.gfx, world);
    viewport.scene.look_at(Vec3::new(0.0, 6.0, 6.0), Vec3::ZERO);
    viewport.settle_camera();
    viewport.scene.set_selected([first]);
    settle(&mut viewport);
    assert!(viewport.scene.mesh_stats().unwrap().lod.is_some());
    viewport.scene.set_selected([second]);
    settle(&mut viewport);
    let lod = viewport.scene.mesh_stats().unwrap().lod;
    assert!(lod.as_ref().is_some_and(|lod| lod.levels > 1), "{lod:?}");
}

#[test]
fn lod_stats_report_cache_hit() {
    let (mut viewport, sheet, block) = viewport();
    viewport.scene.set_selected([sheet]);
    viewport.scene.set_forced_lod(Some(1));
    settle(&mut viewport);
    viewport.scene.set_forced_lod(None);
    viewport.scene.set_selected([block]);
    settle(&mut viewport);
    viewport.scene.take_lods_swapped();
    viewport.scene.sync_lods(&viewport.gfx);
    assert!(!viewport.scene.take_lods_swapped(), "nothing moved level");

    viewport.scene.set_selected([sheet]);
    viewport.scene.set_forced_lod(Some(1));
    assert!(
        !viewport.scene.sync_lods(&viewport.gfx),
        "the chain is kept"
    );
    assert!(
        viewport.scene.take_lods_swapped(),
        "the sheet drew another level"
    );
    assert!(!viewport.scene.take_lods_swapped(), "told once");
}
