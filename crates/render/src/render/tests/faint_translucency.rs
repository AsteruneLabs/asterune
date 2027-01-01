use bytemuck::Zeroable;
use glam::{Vec3, Vec4};

use crate::mesh;
use crate::render::depth::perspective_reverse_z;
use crate::render::effects;
use crate::render::geometry::mesh::{Geometry, GpuMesh};
use crate::render::gfx::Gfx;
use crate::render::gui::GuiRenderData;
use crate::render::particles::particle_batch::ParticleBatcher;
use crate::render::pipelines::SKYBOX_SIZE;
use crate::render::uniforms::{CameraUniforms, SkyUniforms, sky_ray_matrix};
use crate::render::{RIBBON_PLAIN_TEXTURE, RibbonInput, RibbonPoint};

const SIZE: u32 = 48;

fn green_quad(center: Vec3, half: f32, alpha: f32) -> RibbonInput {
    let green = Vec4::new(0.0, 1.0, 0.0, alpha);
    RibbonInput {
        points: vec![
            RibbonPoint::new(center - Vec3::X * half, half, Vec3::Y, 0.0, green),
            RibbonPoint::new(center + Vec3::X * half, half, Vec3::Y, 1.0, green),
        ],
        texture: RIBBON_PLAIN_TEXTURE,
        ..Default::default()
    }
}

#[test]
fn faint_translucency_keeps_brightness_far_away() {
    let Ok(mut gfx) = Gfx::new_offscreen(SIZE, SIZE) else {
        eprintln!("skipping: no compatible GPU adapter");
        return;
    };
    gfx.set_offscreen_readback(true);
    let black = vec![0_u8; (SKYBOX_SIZE * SKYBOX_SIZE * 4) as usize];
    gfx.set_skybox(Some(&std::array::from_fn(|_| black.clone())));
    let (vertices, indices) = mesh::cuboid(Vec3::ONE);
    let cube = Geometry::new(&gfx, &vertices, &indices);
    let mut particles = ParticleBatcher::new(cube.clone());
    particles.insert_texture(&gfx, RIBBON_PLAIN_TEXTURE, &[255; 4], 1);
    let view_proj = perspective_reverse_z(0.9, 1.0, 0.1, 5000.0);
    let mut camera = CameraUniforms::zeroed();
    camera.view_proj = view_proj.to_cols_array_2d();
    camera.lighting_params = [1.0, 0.0, 1.0, 1.0];
    camera.key_color = [0.0, 0.0, 0.0, 0.5];
    camera.fog_params = [1.0e7, 1.0e7, 0.0, 0.0];
    camera.local_meta = [0.0, 0.0, 1.0, 0.0];
    let sky = SkyUniforms {
        ndc_to_ray: sky_ray_matrix(view_proj),
        settings: [1.0, 0.0, 0.0, 0.0],
        ..Default::default()
    };
    let mut floor = GpuMesh::new(&gfx, cube.clone(), None, [1.0; 4], [1.0; 2], false, 0);
    floor.set_material(1, "");
    floor.write_model(
        &gfx,
        glam::Mat4::from_translation(Vec3::new(0.0, -1.0e4, 0.0)),
    );
    let mut green_at = |distance: f32| {
        let ribbons = [green_quad(Vec3::new(0.0, 0.0, -distance), distance, 0.05)];
        let mut pixels = Vec::new();
        for _ in 0..2 {
            gfx.write_frame_uniforms(&camera, &sky);
            gfx.set_ribbons(&ribbons, Vec3::ZERO);
            pixels = gfx
                .render(
                    std::iter::once(&floor),
                    None,
                    &particles,
                    &GuiRenderData::default(),
                    Vec3::ZERO,
                    view_proj,
                    effects::PostProcess::default(),
                    None,
                )
                .expect("offscreen frame")
                .expect("pixels");
        }
        let at = ((SIZE / 2 * SIZE + SIZE / 2) * 4) as usize;
        i32::from(pixels[at + 1])
    };
    let near = green_at(3.0);
    let far = green_at(300.0);
    eprintln!("green: near {near}, far {far}");
    assert!(near > 20, "a 5% green layer shows: {near}");
    assert!(
        (far - near).abs() <= near / 10,
        "300 m away it is as bright as 3 m away: near {near}, far {far}"
    );
}
