use bytemuck::Zeroable;

use asterune_runtime::instance::FogEffect;

use crate::mesh;
use crate::render::depth::perspective_infinite_reverse_z;
use crate::render::effects;
use crate::render::geometry::mesh::{Geometry, GpuMesh};
use crate::render::gfx::Gfx;
use crate::render::gui::GuiRenderData;
use crate::render::particles::particle_batch::ParticleBatcher;
use crate::render::sky::fog_layer::FogSettings;
use crate::render::uniforms::{CameraUniforms, SkyUniforms, sky_ray_matrix};
use crate::settings::Quality;

const WIDTH: u32 = 96;
const HEIGHT: u32 = 54;

fn draw(gfx: &mut Gfx, meshes: &[&GpuMesh], ambient: f32, frames: usize) -> Vec<u8> {
    let projection =
        perspective_infinite_reverse_z(60f32.to_radians(), WIDTH as f32 / HEIGHT as f32, 0.1);
    let view_proj = projection
        * glam::camera::rh::view::look_to_mat4(glam::Vec3::ZERO, -glam::Vec3::Z, glam::Vec3::Y);
    let mut camera = CameraUniforms::zeroed();
    camera.view_proj = view_proj.to_cols_array_2d();
    camera.camera_pos = [0.0, 0.0, 0.0, 2048.0];
    camera.ambient = [ambient, ambient, ambient, 0.0];
    camera.indoor_ambient = camera.ambient;
    camera.key_color = [0.0, 0.0, 0.0, 1.0];
    camera.fog_params = [1.0e6, 1.0e6, 0.0, 0.0];
    let particles = ParticleBatcher::new(meshes[0].geometry.clone());
    let mut pixels = Vec::new();
    for _ in 0..frames {
        gfx.write_frame_uniforms(
            &camera,
            &SkyUniforms {
                ndc_to_ray: sky_ray_matrix(view_proj),
                ..Default::default()
            },
        );
        pixels = gfx
            .render(
                meshes.iter().copied(),
                None,
                &particles,
                &GuiRenderData::default(),
                glam::Vec3::ZERO,
                view_proj,
                effects::PostProcess::default(),
                None,
            )
            .expect("offscreen frame")
            .expect("pixels");
    }
    pixels
}

fn luminance(pixels: &[u8], x: u32, y: u32) -> f32 {
    let at = ((y * WIDTH + x) * 4) as usize;
    pixels[at..at + 3]
        .iter()
        .map(|&value| f32::from(value))
        .sum()
}

fn block(gfx: &Gfx, size: glam::Vec3, at: glam::Vec3, color: f32) -> GpuMesh {
    let (vertices, indices) = mesh::cuboid(size);
    let mesh = GpuMesh::new(
        gfx,
        Geometry::new(gfx, &vertices, &indices),
        None,
        [color, color, color, 1.0],
        [1.0; 2],
        false,
        0,
    );
    mesh.write_model(gfx, glam::Mat4::from_translation(at));
    mesh
}

/// Fog lit by nothing but its own glow: what it shows is only its depth, so
/// the froxels and the smooth layer must agree.
fn glowing_fog(volumetric: bool) -> FogSettings {
    FogSettings::new(
        &FogEffect {
            density: 0.03,
            height: 100.0,
            height_falloff: 0.0,
            emission: [1.0, 0.5, 0.25],
            emission_brightness: 1.0,
            sun_scattering: 0.0,
            light_scattering: 0.0,
            ambient_scattering: 0.0,
            diffusion: 0.0,
            volumetric,
            ..Default::default()
        },
        0.0,
    )
    .expect("an enabled Fog")
}

#[test]
fn froxel_and_smooth_fog_layers_match() {
    let Ok(mut gfx) = Gfx::new_offscreen(WIDTH, HEIGHT) else {
        eprintln!("skipping fog layer test: no compatible GPU adapter");
        return;
    };
    gfx.apply_quality(Quality::Ultra.profile());
    let wall = block(
        &gfx,
        glam::Vec3::new(400.0, 200.0, 1.0),
        glam::Vec3::new(0.0, 0.0, -60.0),
        0.0,
    );
    let near = block(
        &gfx,
        glam::Vec3::new(6.0, 6.0, 1.0),
        glam::Vec3::new(-3.0, 0.0, -10.0),
        0.0,
    );
    let meshes = [&wall, &near];
    let (far, close) = ((WIDTH * 3 / 4, HEIGHT / 2), (WIDTH / 2 - 8, HEIGHT / 2));
    let clear = draw(&mut gfx, &meshes, 0.0, 2);
    gfx.set_place_fog(Some(glowing_fog(true)));
    let froxels = draw(&mut gfx, &meshes, 0.0, 40);
    gfx.set_place_fog(Some(glowing_fog(false)));
    let smooth = draw(&mut gfx, &meshes, 0.0, 8);
    let at = |pixels: &[u8], (x, y): (u32, u32)| luminance(pixels, x, y);
    assert!(
        at(&froxels, far) > at(&clear, far) + 150.0,
        "the far wall is hidden in the fog's glow: {} -> {}",
        at(&clear, far),
        at(&froxels, far)
    );
    assert!(
        at(&froxels, close) < at(&froxels, far) * 0.9,
        "a near wall shows through more: {} against {}",
        at(&froxels, close),
        at(&froxels, far)
    );
    for point in [far, close] {
        let (volumetric, analytic) = (at(&froxels, point), at(&smooth, point));
        assert!(
            (volumetric - analytic).abs() < 0.05 * volumetric.max(analytic),
            "froxels and smooth fog agree at {point:?}: {volumetric} against {analytic}"
        );
    }
}

#[test]
fn fog_diffusion_spreads_local_light() {
    let Ok(mut gfx) = Gfx::new_offscreen(WIDTH, HEIGHT) else {
        eprintln!("skipping fog diffusion test: no compatible GPU adapter");
        return;
    };
    gfx.apply_quality(Quality::Ultra.profile());
    let wall = block(
        &gfx,
        glam::Vec3::new(400.0, 200.0, 1.0),
        glam::Vec3::new(0.0, 0.0, -41.0),
        0.0,
    );
    let lamp = block(
        &gfx,
        glam::Vec3::new(4.0, 4.0, 1.0),
        glam::Vec3::new(0.0, 0.0, -40.0),
        1.0,
    );
    let near = block(
        &gfx,
        glam::Vec3::new(4.0, 4.0, 1.0),
        glam::Vec3::new(-5.0, 0.0, -10.0),
        0.005,
    );
    let meshes = [&wall, &lamp, &near];
    let fog = |diffusion: f32| {
        FogSettings::new(
            &FogEffect {
                density: 0.04,
                height: 100.0,
                height_falloff: 0.0,
                start_distance: 20.0,
                color: [0.0; 3],
                ambient_scattering: 0.0,
                diffusion,
                diffusion_size: 1.0,
                ..Default::default()
            },
            0.0,
        )
    };
    gfx.set_place_fog(fog(0.0));
    let sharp = draw(&mut gfx, &meshes, 50.0, 24);
    gfx.set_place_fog(fog(1.0));
    let spread = draw(&mut gfx, &meshes, 50.0, 24);
    let (centre, beside) = ((WIDTH / 2, HEIGHT / 2), (WIDTH / 2 + 10, HEIGHT / 2));
    let clear = (WIDTH / 2 - 22, HEIGHT / 2);
    let at = |pixels: &[u8], (x, y): (u32, u32)| luminance(pixels, x, y);
    assert!(
        at(&sharp, centre) > at(&sharp, beside) + 150.0,
        "the block shows bright against the dark wall: {} against {}",
        at(&sharp, centre),
        at(&sharp, beside)
    );
    assert!(
        at(&spread, beside) > at(&sharp, beside) + 30.0,
        "its light spreads beside it: {} -> {}",
        at(&sharp, beside),
        at(&spread, beside)
    );
    assert!(
        at(&sharp, clear) > 30.0 && (at(&spread, clear) - at(&sharp, clear)).abs() <= 3.0,
        "the near block, short of the fog, is as it was: {} -> {}",
        at(&sharp, clear),
        at(&spread, clear)
    );
}

#[cfg(feature = "render-atmosphere")]
#[test]
fn thin_fog_box_preserves_optical_depth() {
    use crate::render::GpuFogVolume;
    use asterune_runtime::instance::object::FogVolume;
    let Ok(mut gfx) = Gfx::new_offscreen(WIDTH, HEIGHT) else {
        return;
    };
    gfx.apply_quality(Quality::Ultra.profile());
    let wall = block(
        &gfx,
        glam::Vec3::new(400.0, 200.0, 1.0),
        -glam::Vec3::Z * 120.0,
        0.0,
    );
    let mut settings = glowing_fog(true);
    settings.density = 0.0;
    settings.smoothing = 0.0;
    gfx.set_place_fog(Some(settings));
    let meshes = [&wall];
    let clear = draw(&mut gfx, &meshes, 0.0, 4);
    let mut slab = |depth, thickness, density| {
        let fog = FogVolume {
            density,
            albedo: [0.0; 3],
            emission: [1.0, 0.5, 0.25],
            emission_brightness: 1.0,
            edge_fade: 0.0,
            ..Default::default()
        };
        gfx.set_fog_volumes(vec![GpuFogVolume::new(
            &fog,
            -glam::Vec3::Z * depth,
            glam::Quat::IDENTITY,
            glam::Vec3::new(200.0, 150.0, thickness),
        )]);
        draw(&mut gfx, &meshes, 0.0, 12)
    };
    let thick = slab(16.0, 10.0, 0.1);
    let thin = slab(75.0, 0.2, 5.0);
    for x in [WIDTH / 4, WIDTH / 2, WIDTH * 3 / 4] {
        let at = |pixels: &[u8]| luminance(pixels, x, HEIGHT / 2);
        assert!(at(&thick) > at(&clear) + 100.0);
        assert!(
            (at(&thin) - at(&thick)).abs() < 15.0,
            "column {x}: {} vs {}",
            at(&thin),
            at(&thick)
        );
    }
}
