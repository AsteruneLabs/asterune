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

fn green_quad(center: Vec3, half: f32, alpha: f32, on_top: bool) -> RibbonInput {
    let green = Vec4::new(0.0, 1.0, 0.0, alpha);
    RibbonInput {
        points: vec![
            RibbonPoint::new(center - Vec3::X * half, half, Vec3::Y, 0.0, green),
            RibbonPoint::new(center + Vec3::X * half, half, Vec3::Y, 1.0, green),
        ],
        texture: RIBBON_PLAIN_TEXTURE,
        on_top,
        ..Default::default()
    }
}

#[test]
fn highlight_on_top_shows_through_wall() {
    let Ok(mut gfx) = Gfx::new_offscreen(SIZE, SIZE) else {
        eprintln!("skipping: no compatible GPU adapter");
        return;
    };
    gfx.set_offscreen_readback(true);
    let white = vec![255_u8; (SKYBOX_SIZE * SKYBOX_SIZE * 4) as usize];
    gfx.set_skybox(Some(&std::array::from_fn(|_| white.clone())));
    let (vertices, indices) = mesh::cuboid(Vec3::ONE);
    let cube = Geometry::new(&gfx, &vertices, &indices);
    let mut particles = ParticleBatcher::new(cube.clone());
    particles.insert_texture(&gfx, RIBBON_PLAIN_TEXTURE, &[255; 4], 1);
    let view_proj = perspective_reverse_z(0.9, 1.0, 0.1, 100.0);
    let mut camera = CameraUniforms::zeroed();
    camera.view_proj = view_proj.to_cols_array_2d();
    camera.lighting_params = [1.0, 0.0, 1.0, 1.0];
    camera.key_color = [0.0, 0.0, 0.0, 0.5];
    camera.fog_params = [1.0e6, 1.0e6, 0.0, 0.0];
    camera.local_meta = [0.0, 0.0, 1.0, 0.0];
    let sky = SkyUniforms {
        ndc_to_ray: sky_ray_matrix(view_proj),
        settings: [1.0, 0.0, 0.0, 0.0],
        ..Default::default()
    };
    let mut wall = GpuMesh::new(&gfx, cube.clone(), None, [1.0; 4], [1.0; 2], false, 0);
    wall.set_material(1, "");
    wall.write_model(
        &gfx,
        glam::Mat4::from_translation(Vec3::new(0.0, 0.0, -3.0))
            * glam::Mat4::from_scale(Vec3::splat(2.0)),
    );
    let mut centre = |ribbons: &[RibbonInput]| {
        let mut pixels = Vec::new();
        for _ in 0..2 {
            gfx.write_frame_uniforms(&camera, &sky);
            gfx.set_ribbons(ribbons, Vec3::ZERO);
            pixels = gfx
                .render(
                    std::iter::once(&wall),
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
        let (first, green, third) = (
            i32::from(pixels[at]),
            i32::from(pixels[at + 1]),
            i32::from(pixels[at + 2]),
        );
        green - first.max(third)
    };
    let behind = Vec3::new(0.0, 0.0, -6.0);
    let hidden = centre(&[green_quad(behind, 1.0, 1.0, false)]);
    let shown = centre(&[green_quad(behind, 1.0, 1.0, true)]);
    let aside = green_quad(Vec3::new(2.5, 2.5, -6.0), 0.2, 0.5, false);
    let shown_with_oit = centre(&[green_quad(behind, 1.0, 1.0, true), aside]);
    eprintln!("green lead: hidden {hidden}, on top {shown}, on top beside OIT {shown_with_oit}");
    assert!(hidden < 30, "the wall hides a ribbon behind it: {hidden}");
    assert!(
        shown > 80,
        "a ribbon on top shows through the wall: {shown}"
    );
    assert!(
        shown_with_oit > 80,
        "and still does when the frame has order-independent ribbons: {shown_with_oit}"
    );
}
