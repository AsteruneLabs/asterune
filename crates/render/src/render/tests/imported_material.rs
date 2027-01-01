use asterune_core_types::materials::MaterialChannels;
use bytemuck::Zeroable;

use crate::mesh;
use crate::render::gfx::Gfx;
use crate::render::gui::GuiRenderData;
use crate::render::materials::material_variants::{
    SurfaceAppearanceDescription, surface_appearance_slot,
};
use crate::render::particles::particle_batch::ParticleBatcher;
use crate::render::pipelines::SKYBOX_SIZE;
use crate::render::uniforms::{CameraUniforms, SkyUniforms, sky_ray_matrix};
use crate::render::{
    Geometry, GpuMesh, SURFACE_APPEARANCE, SURFACE_EMISSIVE_MISSING, effects, perspective_reverse_z,
};

#[test]
fn imported_opaque_mask_and_blend_obey_texture_alpha() {
    let Ok(mut gfx) = Gfx::new_offscreen(48, 48) else {
        eprintln!("skipping: no compatible GPU adapter");
        return;
    };
    gfx.world_variants.build_synchronously();
    gfx.set_offscreen_readback(true);
    let white = vec![255; (SKYBOX_SIZE * SKYBOX_SIZE * 4) as usize];
    gfx.set_skybox(Some(&std::array::from_fn(|_| white.clone())));
    let (vertices, indices) = mesh::cuboid(glam::Vec3::ONE);
    let cube = Geometry::new(&gfx, &vertices, &indices);
    let particles = ParticleBatcher::new(cube.clone());
    let view_proj = perspective_reverse_z(0.9, 1.0, 0.1, 100.0);
    let mut camera = CameraUniforms::zeroed();
    camera.view_proj = view_proj.to_cols_array_2d();
    camera.lighting_params = [1., 0., 1., 1.];
    camera.key_color = [0., 0., 0., 0.5];
    camera.fog_params = [1e6, 1e6, 0., 0.];
    camera.local_meta = [0., 0., 1., 0.];
    let sky = SkyUniforms {
        ndc_to_ray: sky_ray_matrix(view_proj),
        settings: [1., 0., 0., 0.],
        ..Default::default()
    };
    let surface = SurfaceAppearanceDescription {
        part: 98765,
        color: [1.; 3],
        roughness: 1.,
        metalness: 0.,
        channels: MaterialChannels {
            emissive_color: [1., 0., 0.],
            emissive_strength: 1000.,
            ..Default::default()
        },
        variant: None,
    };
    let slot = surface_appearance_slot(&surface);
    let background_surface = SurfaceAppearanceDescription {
        part: 98766,
        channels: MaterialChannels {
            emissive_color: [0., 0., 1.],
            emissive_strength: 1000.,
            ..Default::default()
        },
        ..surface.clone()
    };
    let mut background = GpuMesh::new(
        &gfx,
        cube.clone(),
        None,
        [0., 0., 1., 1.],
        [1.; 2],
        false,
        0,
    );
    background.set_surface_appearance_slot(surface_appearance_slot(&background_surface));
    background.write_model(
        &gfx,
        glam::Mat4::from_scale_rotation_translation(
            glam::Vec3::splat(3.),
            glam::Quat::IDENTITY,
            glam::Vec3::new(0., 0., -6.),
        ),
    );
    gfx.set_material_variants(Vec::new(), vec![surface, background_surface]);
    let transparent_white = gfx.upload_texture(&[255, 0, 0, 0], 1);
    let mut mesh = GpuMesh::new(&gfx, cube, None, [1.; 4], [1.; 2], false, 0);
    mesh.set_surface_appearance_slot(slot);
    mesh.write_model(
        &gfx,
        glam::Mat4::from_translation(glam::Vec3::new(0., 0., -3.)),
    );
    let mut centers = Vec::new();
    for mode in [1, 2, 3] {
        let flags = SURFACE_APPEARANCE | (mode << 6) | (16384 << 8);
        mesh.set_surface_maps(&gfx, Some(&transparent_white), None, None, None, flags);
        mesh.rewrite(&gfx);
        let mut pixels = Vec::new();
        for _ in 0..3 {
            gfx.write_frame_uniforms(&camera, &sky);
            pixels = gfx
                .render(
                    [&mesh, &background].into_iter(),
                    None,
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
        let at = (24 * 48 + 24) * 4;
        centers.push([pixels[at], pixels[at + 1], pixels[at + 2]]);
    }
    let [opaque, mask, blend] = <[_; 3]>::try_from(centers).unwrap();
    assert!(
        opaque[0].max(opaque[2]) > opaque[1].saturating_add(40),
        "opaque ignores texture alpha: {opaque:?}"
    );
    assert!(
        mask.iter().zip(opaque).any(|(a, b)| a.abs_diff(b) > 40),
        "mask reveals background: {mask:?} vs {opaque:?}"
    );
    assert!(
        mask.iter().zip(blend).all(|(a, b)| a.abs_diff(b) < 12),
        "zero-alpha blend reveals background: {mask:?} vs {blend:?}"
    );
}

#[test]
fn missing_emissive_mask_disables_glow() {
    let Ok(mut gfx) = Gfx::new_offscreen(32, 32) else {
        eprintln!("skipping: no compatible GPU adapter");
        return;
    };
    gfx.world_variants.build_synchronously();
    gfx.set_offscreen_readback(true);
    let (vertices, indices) = mesh::cuboid(glam::Vec3::ONE);
    let cube = Geometry::new(&gfx, &vertices, &indices);
    let particles = ParticleBatcher::new(cube.clone());
    let view_proj = perspective_reverse_z(0.9, 1.0, 0.1, 100.0);
    let mut camera = CameraUniforms::zeroed();
    camera.view_proj = view_proj.to_cols_array_2d();
    camera.lighting_params = [1., 0., 1., 1.];
    camera.key_color = [0., 0., 0., 0.5];
    camera.fog_params = [1e6, 1e6, 0., 0.];
    camera.local_meta = [0., 0., 1., 0.];
    let sky = SkyUniforms {
        ndc_to_ray: sky_ray_matrix(view_proj),
        settings: [1., 0., 0., 0.],
        ..Default::default()
    };
    let surface = SurfaceAppearanceDescription {
        part: 98767,
        color: [0.2; 3],
        roughness: 1.,
        metalness: 0.,
        channels: MaterialChannels {
            emissive_color: [1., 0., 0.],
            emissive_strength: 1000.,
            ..Default::default()
        },
        variant: None,
    };
    let mut mesh = GpuMesh::new(&gfx, cube, None, [1.; 4], [1.; 2], false, 0);
    mesh.set_surface_appearance_slot(surface_appearance_slot(&surface));
    mesh.write_model(
        &gfx,
        glam::Mat4::from_translation(glam::Vec3::new(0., 0., -3.)),
    );
    gfx.set_material_variants(Vec::new(), vec![surface]);
    let mut red = |flags| {
        mesh.set_surface_maps(&gfx, None, None, None, None, flags);
        mesh.rewrite(&gfx);
        let mut pixels = Vec::new();
        for _ in 0..3 {
            gfx.write_frame_uniforms(&camera, &sky);
            pixels = gfx
                .render(
                    std::iter::once(&mesh),
                    None,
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
        pixels[(16 * 32 + 16) * 4]
    };
    let unmasked = red(SURFACE_APPEARANCE);
    let missing = red(SURFACE_APPEARANCE | SURFACE_EMISSIVE_MISSING);
    eprintln!("red: unmasked {unmasked}, missing mask {missing}");
    assert!(unmasked > 150, "the unmasked glow is {unmasked}");
    assert!(missing < 60, "a missing mask still glows {missing}");
}
