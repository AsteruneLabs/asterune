use asterune_game_core::devtools;
use asterune_game_core::world_api::{Material, Object};

use super::*;
use crate::editor_view::EditorViewport;

const WIDTH: u32 = 160;
const HEIGHT: u32 = 120;

fn viewport_with(objects: impl FnOnce(&mut World)) -> EditorViewport {
    let mut viewport = EditorViewport::new(WIDTH, HEIGHT).expect("GPU adapter");
    let mut world = World::new_with_context(RuntimeContext::Studio);
    objects(&mut world);
    viewport.scene.set_world(&viewport.gfx, world);
    viewport.scene.set_grid_visible(false);
    viewport.scene.set_markers_visible(false);
    viewport
        .scene
        .look_at(Vec3::new(0.0, 0.0, 6.0), Vec3::new(0.0, 0.0, 0.0));
    viewport.settle_camera();
    viewport
}

fn spawn(world: &mut World, spec: asterune_game_core::world_api::ObjectSpec) -> InstanceId {
    let id = world.spawn(spec);
    world.set_instance_parent(id, Some(world.world_root_id()));
    id
}

fn pixel(frame: &super::super::EditorFrame, x: u32, y: u32) -> [u8; 4] {
    let at = ((y * frame.width + x) * 4) as usize;
    frame.rgba[at..at + 4].try_into().unwrap()
}

fn centre(frame: &super::super::EditorFrame, size: u32) -> Vec<[u8; 4]> {
    let (x0, y0) = (frame.width / 2 - size / 2, frame.height / 2 - size / 2);
    (y0..y0 + size)
        .flat_map(|y| (x0..x0 + size).map(move |x| (x, y)))
        .map(|(x, y)| pixel(frame, x, y))
        .collect()
}

fn luma(p: [u8; 4]) -> u32 {
    (u32::from(p[0]) * 3 + u32::from(p[1]) * 6 + u32::from(p[2])) / 10
}

fn render_view(viewport: &mut EditorViewport, view: u32) -> super::super::EditorFrame {
    viewport.scene.set_render_view(view);
    let frame = viewport.render().unwrap();
    if let Some(dir) = asterune_env::CAPTURE.os() {
        let name = format!("view-{view}-{}.png", viewport.scene.meshes.len());
        image::RgbaImage::from_raw(frame.width, frame.height, frame.rgba.clone())
            .unwrap()
            .save(std::path::Path::new(&dir).join(name))
            .unwrap();
    }
    frame
}

#[test]
fn uv_checker_alternates_light_and_dark_cells() {
    let mut viewport = viewport_with(|world| {
        spawn(
            world,
            Object::block().size(Vec3::new(3.0, 3.0, 0.5)).anchored(),
        );
    });
    let frame = render_view(&mut viewport, devtools::VIEW_UV_CHECKER);
    let lumas: Vec<u32> = centre(&frame, 40).into_iter().map(luma).collect();
    let light = lumas.iter().filter(|l| **l > 150).count();
    let dark = lumas.iter().filter(|l| **l < 90).count();
    assert!(light > 100 && dark > 100, "light {light}, dark {dark}");
}

#[test]
fn wireframe_draws_dark_edges_over_clay() {
    let mut viewport = viewport_with(|world| {
        spawn(
            world,
            Object::block().size(Vec3::new(3.0, 3.0, 0.5)).anchored(),
        );
    });
    if !viewport.gfx.supports_wireframe() {
        tracing::warn!("skipping: the device has no line fill mode");
        return;
    }
    let dark_pixels = |frame: &super::super::EditorFrame| {
        centre(frame, 60)
            .into_iter()
            .filter(|p| luma(*p) < 80)
            .count()
    };
    let clay = render_view(&mut viewport, devtools::VIEW_COLLISION);
    let wire = render_view(&mut viewport, devtools::VIEW_WIREFRAME);
    assert_eq!(dark_pixels(&clay), 0, "clay alone is light grey");
    assert!(dark_pixels(&wire) > 20, "edges: {}", dark_pixels(&wire));
}

#[test]
fn overdraw_brightness_tracks_surface_count() {
    let one = render_view(
        &mut viewport_with(|world| {
            spawn(
                world,
                Object::block().size(Vec3::new(3.0, 3.0, 0.5)).anchored(),
            );
        }),
        devtools::VIEW_OVERDRAW,
    );
    let two = render_view(
        &mut viewport_with(|world| {
            spawn(
                world,
                Object::block().size(Vec3::new(3.0, 3.0, 0.5)).anchored(),
            );
            spawn(
                world,
                Object::block()
                    .size(Vec3::new(3.0, 3.0, 0.5))
                    .at(Vec3::new(0.0, 0.0, -2.0))
                    .anchored(),
            );
        }),
        devtools::VIEW_OVERDRAW,
    );
    let middle = |frame: &super::super::EditorFrame| luma(pixel(frame, WIDTH / 2, HEIGHT / 2));
    let corner = luma(pixel(&one, 2, 2));
    assert!(middle(&one) > corner + 10, "one box shows over black");
    assert!(
        middle(&two) > middle(&one) + 10,
        "{} stacked vs {} alone",
        middle(&two),
        middle(&one)
    );
}

#[test]
fn material_id_view_uses_distinct_colours() {
    let mut viewport = viewport_with(|world| {
        spawn(
            world,
            Object::block()
                .size(Vec3::new(1.5, 3.0, 0.5))
                .at(Vec3::new(-1.0, 0.0, 0.0))
                .material(Material::WOOD)
                .anchored(),
        );
        spawn(
            world,
            Object::block()
                .size(Vec3::new(1.5, 3.0, 0.5))
                .at(Vec3::new(1.0, 0.0, 0.0))
                .material(Material::METAL)
                .anchored(),
        );
    });
    let frame = render_view(&mut viewport, devtools::VIEW_MATERIAL_IDS);
    let left = pixel(&frame, WIDTH / 2 - 20, HEIGHT / 2);
    let right = pixel(&frame, WIDTH / 2 + 20, HEIGHT / 2);
    let apart = (0..3)
        .map(|c| (i32::from(left[c]) - i32::from(right[c])).abs())
        .max()
        .unwrap();
    assert!(apart > 30, "{left:?} vs {right:?}");
}

#[test]
fn physics_view_distinguishes_body_types() {
    let mut viewport = viewport_with(|world| {
        spawn(
            world,
            Object::block()
                .size(Vec3::new(1.5, 3.0, 0.5))
                .at(Vec3::new(-1.0, 0.0, 0.0))
                .anchored(),
        );
        spawn(
            world,
            Object::block()
                .size(Vec3::new(1.5, 3.0, 0.5))
                .at(Vec3::new(1.0, 0.0, 0.0))
                .dynamic(),
        );
    });
    let frame = render_view(&mut viewport, devtools::VIEW_PHYSICS_SLEEP);
    let fixed = pixel(&frame, WIDTH / 2 - 20, HEIGHT / 2);
    let body = pixel(&frame, WIDTH / 2 + 20, HEIGHT / 2);
    let grey = |p: [u8; 4]| p[0].abs_diff(p[2]) < 25;
    assert!(grey(fixed), "anchored: {fixed:?}");
    assert!(body[2] > body[0] + 60, "a resting body is blue: {body:?}");
}

#[test]
fn lod_view_tints_whole_meshes_green() {
    let mut viewport = viewport_with(|world| {
        spawn(
            world,
            Object::block().size(Vec3::new(3.0, 3.0, 0.5)).anchored(),
        );
    });
    let frame = render_view(&mut viewport, devtools::VIEW_LOD);
    let p = pixel(&frame, WIDTH / 2, HEIGHT / 2);
    assert!(p[1] > p[0] + 40 && p[1] > p[2] + 40, "{p:?}");
}
