use glam::{Mat4, Vec3};

use super::temporal::{camera_at, offscreen, write_frame};
use crate::mesh;
use crate::render::depth::perspective_reverse_z;
use crate::render::effects;
use crate::render::geometry::mesh::{Geometry, GpuMesh};
use crate::render::gui::GuiRenderData;
use crate::render::particles::particle_batch::ParticleBatcher;
use crate::render::post::screen_space::SCREEN_OCCLUSION;

const OCCLUSION_VIEW: f32 = 11.0;

#[test]
fn open_floor_is_unoccluded_at_screen_edges() {
    let _quality = crate::settings::TestQuality::new("ultra");
    for (width, height) in [(192_u32, 128_u32), (191, 127)] {
        let Some(mut gfx) = offscreen(width, height) else {
            return;
        };
        gfx.set_temporal_accumulation(false);
        let (vertices, indices) = mesh::cuboid(Vec3::new(80.0, 0.1, 80.0));
        let floor = Geometry::new(&gfx, &vertices, &indices);
        let particles = ParticleBatcher::new(floor.clone());
        let floor = GpuMesh::new(&gfx, floor, None, [0.6, 0.6, 0.6, 1.0], [1.0; 2], false, 0);
        floor.write_model(&gfx, Mat4::from_translation(Vec3::Y * -0.05));
        let eye = Vec3::new(0.0, 0.8, 2.5);
        let view = perspective_reverse_z(0.3, width as f32 / height as f32, 0.05, 100.0)
            * glam::camera::rh::view::look_at_mat4(eye, Vec3::ZERO, Vec3::new(0.7, 0.7, 0.0));
        let mut camera = camera_at(view);
        camera.camera_pos = eye.extend(gfx.shadow_resolution()).to_array();
        camera.lighting_params = [1.0, 0.0, 0.0, 0.0];
        camera.local_meta = [0.0, 1000.0, 0.0, OCCLUSION_VIEW];
        let mut pixels = Vec::new();
        for _ in 0..16 {
            write_frame(&gfx, &camera);
            pixels = gfx
                .render(
                    std::iter::once(&floor),
                    None,
                    &particles,
                    &GuiRenderData::default(),
                    eye,
                    view,
                    effects::PostProcess::default(),
                    None,
                )
                .unwrap()
                .unwrap();
        }
        if !gfx.screen_space.frame.get().has(SCREEN_OCCLUSION) {
            eprintln!("skipping: this device draws no occlusion");
            return;
        }
        let edge = 3;
        let (mut darkest_edge, mut darkest_inside) = (255_u8, 255_u8);
        for (index, pixel) in pixels.as_chunks::<4>().0.iter().enumerate() {
            let (x, y) = (index as u32 % width, index as u32 / width);
            let outer = x < edge || y < edge || x + edge >= width || y + edge >= height;
            let darkest = if outer {
                &mut darkest_edge
            } else {
                &mut darkest_inside
            };
            *darkest = pixel[0].min(*darkest);
        }
        assert!(
            darkest_inside > 225 && darkest_edge + 5 > darkest_inside,
            "{width}x{height}: edge {darkest_edge}, inside {darkest_inside}"
        );
    }
}
