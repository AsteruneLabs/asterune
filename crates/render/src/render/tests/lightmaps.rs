use std::sync::Arc;

use asterune_runtime::baked_lighting::{BakeQuality, LightmapBake, ProbeGridOrCube};
use bytemuck::Zeroable;

use crate::mesh::{self, Vertex};
use crate::render::gfx::Gfx;
use crate::render::gui::GuiRenderData;
use crate::render::particles::particle_batch::ParticleBatcher;
use crate::render::pipelines::SKYBOX_SIZE;
use crate::render::uniforms::{CameraUniforms, SkyUniforms, sky_ray_matrix};
use crate::render::{
    BoundingSphere, Geometry, GpuMesh, StaticBatchGroup, StaticCellInput, StaticInstance, effects,
    perspective_reverse_z,
};

const SIZE: u32 = 32;

fn page(light: [f32; 3]) -> Vec<[u16; 4]> {
    let texel =
        [light[0], light[1], light[2], 0.0].map(|value| half::f16::from_f32(value).to_bits());
    vec![texel; 16]
}

fn centre(gfx: &mut Gfx, page: Option<u32>) -> [u8; 3] {
    draw_centre(gfx, page, false, true)
}

fn draw_centre(gfx: &mut Gfx, page: Option<u32>, batched: bool, realistic: bool) -> [u8; 3] {
    let (mut vertices, indices) = mesh::cuboid(glam::Vec3::ONE);
    if let Some(page) = page {
        for vertex in &mut vertices {
            vertex.uv2 = Vertex::lightmap_uv(page, [0.5, 0.5]);
        }
    }
    let cube = Geometry::new(gfx, &vertices, &indices);
    let particles = ParticleBatcher::new(cube.clone());
    let model = glam::Mat4::from_translation(glam::Vec3::new(0., 0., -2.5));
    let bundle = batched.then(|| {
        gfx.create_world_bundle(vec![StaticCellInput {
            bounds: BoundingSphere {
                center: glam::Vec3::new(0., 0., -2.5),
                radius: 1.0,
            },
            groups: vec![StaticBatchGroup {
                geometry: cube.clone(),
                instances: vec![StaticInstance::part(model, [1.; 4], 0, "", [0; 6], 0.0)],
                caster_count: 1,
            }],
        }])
    });
    let mesh = GpuMesh::new(gfx, cube, None, [1.; 4], [1.; 2], false, 0);
    mesh.write_model(gfx, model);
    let view_proj = perspective_reverse_z(0.9, 1.0, 0.1, 100.0);
    let mut camera = CameraUniforms::zeroed();
    camera.view_proj = view_proj.to_cols_array_2d();
    camera.lighting_params = [if realistic { 1. } else { 0. }, 0., 1., 1.];
    camera.fog_params = [1e6, 1e6, 0., 0.];
    camera.key_color = [0., 0., 0., 1.];
    let sky = SkyUniforms {
        ndc_to_ray: sky_ray_matrix(view_proj),
        settings: [1., 0., 0., 0.],
        ..Default::default()
    };
    let mut pixels = Vec::new();
    for _ in 0..3 {
        gfx.write_frame_uniforms(&camera, &sky);
        pixels = gfx
            .render(
                [&mesh].into_iter().filter(|_| !batched),
                bundle.as_ref(),
                &particles,
                &GuiRenderData::default(),
                glam::Vec3::ZERO,
                view_proj,
                effects::PostProcess::default(),
                None,
            )
            .unwrap()
            .unwrap();
    }
    let at = ((SIZE / 2 * SIZE + SIZE / 2) * 4) as usize;
    [pixels[at], pixels[at + 1], pixels[at + 2]]
}

#[test]
fn surface_samples_assigned_lightmap_page() {
    let Ok(mut gfx) = Gfx::new_offscreen(SIZE, SIZE) else {
        eprintln!("skipping: no compatible GPU adapter");
        return;
    };
    gfx.world_variants.build_synchronously();
    gfx.set_offscreen_readback(true);
    let black = vec![0; (SKYBOX_SIZE * SKYBOX_SIZE * 4) as usize];
    gfx.set_skybox(Some(&std::array::from_fn(|_| black.clone())));
    gfx.set_lightmaps(Some(Arc::new(ProbeGridOrCube::Lightmaps(LightmapBake {
        inputs: 0,
        quality: BakeQuality::Preview,
        bounces: 1,
        page_size: 4,
        pages: vec![page([0.0, 0.8, 0.0]), page([0.8, 0.0, 0.0])],
        objects: Vec::new(),
    }))));
    assert_eq!(gfx.lightmap_pages(), 0, "pages go up with the next frame");

    let unlit = centre(&mut gfx, None);
    assert_eq!(gfx.lightmap_pages(), 2);
    let green = centre(&mut gfx, Some(0));
    let red = centre(&mut gfx, Some(1));
    assert!(
        unlit.iter().all(|&channel| channel < 24),
        "no lightmap, no light: {unlit:?}"
    );
    assert!(
        green[1] > 96 && green[0] < 24 && green[2] < 24,
        "page 0: {green:?}"
    );
    assert!(red[0] > 96 && red[1] < 24 && red[2] < 24, "page 1: {red:?}");

    gfx.set_lightmaps(None);
    let cleared = centre(&mut gfx, Some(0));
    assert_eq!(gfx.lightmap_pages(), 0);
    assert!(
        cleared.iter().all(|&channel| channel < 24),
        "lightmaps let go of: {cleared:?}"
    );
}

#[test]
fn batched_surface_samples_assigned_lightmap_page() {
    let Ok(mut gfx) = Gfx::new_offscreen(SIZE, SIZE) else {
        eprintln!("skipping: no compatible GPU adapter");
        return;
    };
    gfx.world_variants.build_synchronously();
    gfx.set_offscreen_readback(true);
    let black = vec![0; (SKYBOX_SIZE * SKYBOX_SIZE * 4) as usize];
    gfx.set_skybox(Some(&std::array::from_fn(|_| black.clone())));
    gfx.set_lightmaps(Some(Arc::new(ProbeGridOrCube::Lightmaps(LightmapBake {
        inputs: 0,
        quality: BakeQuality::Preview,
        bounces: 1,
        page_size: 4,
        pages: vec![page([0.0, 0.0, 0.8])],
        objects: Vec::new(),
    }))));
    let unlit = draw_centre(&mut gfx, None, true, true);
    let blue = draw_centre(&mut gfx, Some(0), true, true);
    assert!(
        unlit.iter().all(|&channel| channel < 24),
        "drawn, but no lightmap, no light: {unlit:?}"
    );
    assert!(
        blue[2] > 96 && blue[0] < 24 && blue[1] < 24,
        "page 0: {blue:?}"
    );
}

#[test]
fn classic_style_samples_assigned_lightmap_page() {
    let Ok(mut gfx) = Gfx::new_offscreen(SIZE, SIZE) else {
        eprintln!("skipping: no compatible GPU adapter");
        return;
    };
    gfx.world_variants.build_synchronously();
    gfx.set_offscreen_readback(true);
    let black = vec![0; (SKYBOX_SIZE * SKYBOX_SIZE * 4) as usize];
    gfx.set_skybox(Some(&std::array::from_fn(|_| black.clone())));
    gfx.set_lightmaps(Some(Arc::new(ProbeGridOrCube::Lightmaps(LightmapBake {
        inputs: 0,
        quality: BakeQuality::Preview,
        bounces: 1,
        page_size: 4,
        pages: vec![page([0.0, 0.8, 0.0])],
        objects: Vec::new(),
    }))));
    let unlit = draw_centre(&mut gfx, None, false, false);
    let green = draw_centre(&mut gfx, Some(0), false, false);
    assert!(unlit.iter().all(|&channel| channel < 24), "{unlit:?}");
    assert!(green[1] > 96 && green[0] < 24 && green[2] < 24, "{green:?}");
}
