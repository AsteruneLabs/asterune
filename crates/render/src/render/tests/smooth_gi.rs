use bytemuck::Zeroable;
use glam::{Mat4, Quat, Vec3};

use super::temporal::offscreen;
use crate::mesh;
use crate::render::depth::perspective_reverse_z;
use crate::render::effects;
use crate::render::geometry::mesh::{Geometry, GpuMesh};
use crate::render::gui::GuiRenderData;
use crate::render::particles::particle_batch::ParticleBatcher;
use crate::render::post::screen_space::SCREEN_GI;
use crate::render::uniforms::{CameraUniforms, SkyUniforms, sky_ray_matrix};

const GLOW: u8 = 2;

#[test]
fn faces_with_one_smooth_normal_share_indirect_colour() {
    let _quality = crate::settings::TestQuality::new("ultra");
    let (width, height) = (128, 64);
    let Some(mut gfx) = offscreen(width, height) else {
        return;
    };
    let (vertices, indices) = mesh::cuboid(Vec3::ONE);
    let block = Geometry::new(&gfx, &vertices, &indices);
    let particles = ParticleBatcher::new(block.clone());
    let slab = |y: f32, color: [f32; 4]| {
        let mut slab = GpuMesh::new(&gfx, block.clone(), None, color, [1.0; 2], false, 0);
        slab.set_material(GLOW, "");
        slab.write_model(
            &gfx,
            Mat4::from_translation(Vec3::Y * y) * Mat4::from_scale(Vec3::new(24.0, 1.0, 24.0)),
        );
        slab
    };
    let face = |x: f32, lean: f32| {
        let turn = Quat::from_rotation_x(-lean.to_radians());
        let corners = [[-0.4, -0.4], [0.4, -0.4], [0.4, 0.4], [-0.4, 0.4]];
        let vertices = corners.map(|[x, y]| mesh::Vertex {
            position: (turn * Vec3::new(x, y, 0.0)).to_array(),
            normal: Vec3::Z.to_array(),
            ..vertices[0]
        });
        let face = Geometry::new(&gfx, &vertices, &[0, 1, 2, 0, 2, 3]);
        let face = GpuMesh::new(&gfx, face, None, [0.8, 0.8, 0.8, 1.0], [1.0; 2], false, 1);
        face.write_model(&gfx, Mat4::from_translation(Vec3::X * x));
        face
    };
    let scene = [
        slab(4.0, [0.05, 0.2, 1.0, 1.0]),
        slab(-4.0, [1.0, 0.4, 0.05, 1.0]),
        face(-0.6, 12.0),
        face(0.6, -12.0),
    ];

    let eye = Vec3::Z * 3.0;
    let view_proj = perspective_reverse_z(0.5, 2.0, 0.1, 100.0)
        * glam::camera::rh::view::look_at_mat4(eye, Vec3::ZERO, Vec3::Y);
    let mut camera = CameraUniforms::zeroed();
    camera.view_proj = view_proj.to_cols_array_2d();
    camera.camera_pos = eye.extend(1024.0).to_array();
    camera.lighting_params = [1.0, 0.0, 1.0, 1.0];
    camera.key_color = [0.0, 0.0, 0.0, 0.5];
    camera.fog_params = [1.0e6, 1.0e6, 0.0, 0.0];
    let sky = SkyUniforms {
        ndc_to_ray: sky_ray_matrix(view_proj),
        ..Default::default()
    };
    let mut pixels = Vec::new();
    for frame in 0..96 {
        gfx.set_offscreen_readback(frame == 95);
        gfx.write_frame_uniforms(&camera, &sky);
        let drawn = gfx
            .render(
                scene.iter(),
                None,
                &particles,
                &GuiRenderData::default(),
                eye,
                view_proj,
                effects::PostProcess::default(),
                None,
            )
            .expect("offscreen frame");
        pixels = drawn.unwrap_or_default();
    }
    if gfx.frame_camera.get().screen_space[0] as u32 & SCREEN_GI == 0 {
        eprintln!("skipping: this device gathers no GI on screen");
        return;
    }

    let warmth = |centre: u32| {
        let mut sum = [0.0_f32; 3];
        for y in height / 2 - 6..height / 2 + 6 {
            for x in centre - 6..centre + 6 {
                let at = ((y * width + x) * 4) as usize;
                for (sum, value) in sum.iter_mut().zip(&pixels[at..at + 3]) {
                    *sum += f32::from(*value) / 144.0;
                }
            }
        }
        eprintln!("face at {centre}: {sum:.1?}");
        assert!(sum[0] > 20.0 && sum[2] > 20.0, "face lit by neither glow");
        sum[0] - sum[2]
    };
    let (up, down) = (warmth(width / 2 - 25), warmth(width / 2 + 25));
    assert!(
        (up - down).abs() < 25.0,
        "leaning up {up:.1}, down {down:.1}"
    );
}
