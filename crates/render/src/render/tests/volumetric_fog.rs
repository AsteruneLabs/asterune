use bytemuck::Zeroable;

use asterune_runtime::instance::object::FogVolume;

use crate::mesh;
use crate::render::GpuFogVolume;
use crate::render::depth::perspective_infinite_reverse_z;
use crate::render::effects;
use crate::render::geometry::mesh::{Geometry, GpuMesh};
use crate::render::gfx::Gfx;
use crate::render::gui::GuiRenderData;
use crate::render::particles::particle_batch::ParticleBatcher;
use crate::render::uniforms::{CameraUniforms, SkyUniforms, sky_ray_matrix};

#[test]
fn fog_volume_shows_in_front_of_surface() {
    let Ok(mut gfx) = Gfx::new_offscreen(64, 36) else {
        eprintln!("skipping fog test: no compatible GPU adapter");
        return;
    };
    let (vertices, indices) = mesh::cuboid(glam::Vec3::splat(2.0));
    let cube = Geometry::new(&gfx, &vertices, &indices);
    let particles = ParticleBatcher::new(cube.clone());
    let mesh = GpuMesh::new(&gfx, cube, None, [0.2, 0.2, 0.2, 1.0], [1.0; 2], false, 0);
    let forward = glam::Vec3::new(0.8, -0.1, 0.5).normalize();
    let eye = glam::Vec3::new(-26.0, 10.0, -16.0);
    mesh.write_model(&gfx, glam::Mat4::from_translation(eye + forward * 20.0));
    let projection = perspective_infinite_reverse_z(70f32.to_radians(), 64.0 / 36.0, 0.1);
    let sky_view_proj =
        projection * glam::camera::rh::view::look_to_mat4(glam::Vec3::ZERO, forward, glam::Vec3::Y);
    let view_proj = projection * glam::camera::rh::view::look_to_mat4(eye, forward, glam::Vec3::Y);
    let mut camera = CameraUniforms::zeroed();
    camera.view_proj = view_proj.to_cols_array_2d();
    camera.camera_pos = eye.extend(2048.0).to_array();
    camera.ambient = [0.2, 0.2, 0.2, 0.0];
    camera.indoor_ambient = camera.ambient;
    camera.key_color = [0.0, 0.0, 0.0, 1.0];
    camera.fog_params = [1.0e6, 1.0e6, 0.0, 0.0];
    let frame = |gfx: &mut Gfx| {
        gfx.write_frame_uniforms(
            &camera,
            &SkyUniforms {
                ndc_to_ray: sky_ray_matrix(sky_view_proj),
                ..Default::default()
            },
        );
        gfx.render(
            std::iter::once(&mesh),
            None,
            &particles,
            &GuiRenderData::default(),
            eye,
            view_proj,
            effects::PostProcess::default(),
            None,
        )
        .expect("offscreen frame")
        .expect("pixels")
    };
    let mean = |pixels: &[u8]| {
        let at = (18 * 64 + 32) * 4;
        f32::from(pixels[at]) + f32::from(pixels[at + 1]) + f32::from(pixels[at + 2])
    };
    let clear = mean(&frame(&mut gfx));
    let fog = FogVolume {
        density: 0.15,
        emission: [1.0, 0.6, 0.2],
        emission_brightness: 2.0,
        edge_fade: 0.0,
        ..Default::default()
    };
    gfx.set_fog_volumes(vec![GpuFogVolume::new(
        &fog,
        eye + forward * 10.0,
        glam::Quat::IDENTITY,
        glam::Vec3::splat(30.0),
    )]);
    let mut fogged = 0.0;
    for _ in 0..4 {
        fogged = mean(&frame(&mut gfx));
    }
    assert!(fogged.is_finite());
    assert!(
        fogged > clear + 60.0,
        "a dense glowing FogVolume round the camera shows: {clear} -> {fogged}"
    );
}

#[test]
fn density_texture_shapes_fog_volume() {
    let Ok(mut gfx) = Gfx::new_offscreen(64, 36) else {
        eprintln!("skipping fog test: no compatible GPU adapter");
        return;
    };
    let (vertices, indices) = mesh::cuboid(glam::Vec3::new(60.0, 40.0, 1.0));
    let wall = Geometry::new(&gfx, &vertices, &indices);
    let particles = ParticleBatcher::new(wall.clone());
    let mesh = GpuMesh::new(&gfx, wall, None, [0.2, 0.2, 0.2, 1.0], [1.0; 2], false, 0);
    mesh.write_model(&gfx, glam::Mat4::from_translation(-glam::Vec3::Z * 30.0));
    let eye = glam::Vec3::ZERO;
    let forward = -glam::Vec3::Z;
    let projection = perspective_infinite_reverse_z(70f32.to_radians(), 64.0 / 36.0, 0.1);
    let sky_view_proj =
        projection * glam::camera::rh::view::look_to_mat4(eye, forward, glam::Vec3::Y);
    let view_proj = sky_view_proj;
    let mut camera = CameraUniforms::zeroed();
    camera.view_proj = view_proj.to_cols_array_2d();
    camera.camera_pos = eye.extend(2048.0).to_array();
    camera.ambient = [0.2, 0.2, 0.2, 0.0];
    camera.indoor_ambient = camera.ambient;
    camera.key_color = [0.0, 0.0, 0.0, 1.0];
    camera.fog_params = [1.0e6, 1.0e6, 0.0, 0.0];
    let frames = |gfx: &mut Gfx| {
        let mut pixels = Vec::new();
        for _ in 0..40 {
            gfx.write_frame_uniforms(
                &camera,
                &SkyUniforms {
                    ndc_to_ray: sky_ray_matrix(sky_view_proj),
                    ..Default::default()
                },
            );
            pixels = gfx
                .render(
                    std::iter::once(&mesh),
                    None,
                    &particles,
                    &GuiRenderData::default(),
                    eye,
                    view_proj,
                    effects::PostProcess::default(),
                    None,
                )
                .expect("offscreen frame")
                .expect("pixels");
        }
        pixels
    };
    let brightness = |pixels: &[u8], column: usize| {
        let at = (18 * 64 + column) * 4;
        f32::from(pixels[at]) + f32::from(pixels[at + 1]) + f32::from(pixels[at + 2])
    };
    let fog = FogVolume {
        density: 0.15,
        emission: [1.0, 0.6, 0.2],
        emission_brightness: 2.0,
        edge_fade: 0.0,
        ..Default::default()
    };
    let at = |center: glam::Vec3| {
        GpuFogVolume::new(
            &fog,
            center,
            glam::Quat::IDENTITY,
            glam::Vec3::new(24.0, 24.0, 12.0),
        )
    };
    let volume = at(-glam::Vec3::Z * 12.0);
    let fogged = |gfx: &mut Gfx, volume: GpuFogVolume| {
        gfx.set_fog_volumes(vec![volume]);
        frames(gfx)
    };
    let clear = fogged(&mut gfx, at(glam::Vec3::Z * 100.0));
    let untextured = fogged(&mut gfx, volume);
    let (left, right) = (16, 48);
    let added = |pixels: &[u8], column| brightness(pixels, column) - brightness(&clear, column);
    let full = added(&untextured, left).min(added(&untextured, right));
    assert!(full > 300.0, "the untextured volume fills the view: {full}");
    let waiting = fogged(&mut gfx, volume.with_density_texture(7));
    for column in [left, right] {
        assert!(
            added(&waiting, column) < full * 0.1,
            "a texture not yet there draws nothing (column {column}): {}",
            added(&waiting, column)
        );
    }
    let mut density = vec![0u8; 8 * 2 * 2];
    for (index, value) in density.iter_mut().enumerate() {
        if index % 8 >= 4 {
            *value = 255;
        }
    }
    gfx.set_fog_density_texture(
        7,
        &asterune_texture::volume::DensityVolume {
            size: [8, 2, 2],
            density,
        },
    );
    let shaped = fogged(&mut gfx, volume.with_density_texture(7));
    assert!(
        added(&shaped, left) < full * 0.1,
        "the empty half is clear: {}",
        added(&shaped, left)
    );
    assert!(
        added(&shaped, right) > full * 0.7,
        "the full half is fog: {} of {full}",
        added(&shaped, right)
    );
    gfx.forget_fog_density_textures(&[7]);
    let forgotten = fogged(&mut gfx, volume.with_density_texture(7));
    assert!(
        added(&forgotten, right) < full * 0.1,
        "a forgotten texture draws nothing"
    );
}

#[cfg(feature = "render-shadows")]
#[test]
fn roof_shadows_underlying_fog() {
    let Ok(mut gfx) = Gfx::new_offscreen(96, 54) else {
        eprintln!("skipping fog test: no compatible GPU adapter");
        return;
    };
    gfx.apply_quality(crate::settings::Quality::Ultra.profile());
    let reach = gfx.shadow_distance();
    let slab = |size: glam::Vec3, center: glam::Vec3| {
        let (vertices, indices) = mesh::cuboid(size);
        let geometry = Geometry::new(&gfx, &vertices, &indices);
        let mesh = GpuMesh::new(
            &gfx,
            geometry,
            None,
            [0.0, 0.0, 0.0, 1.0],
            [1.0; 2],
            false,
            0,
        );
        mesh.write_model(&gfx, glam::Mat4::from_translation(center));
        mesh
    };
    let roof = slab(
        glam::Vec3::new(2.0 * reach, 1.0, 2.0 * reach),
        glam::Vec3::new(-reach, 12.0, -0.8 * reach),
    );
    let back = 0.6 * reach;
    let wall = slab(
        glam::Vec3::new(4.0 * reach, 200.0, 1.0),
        glam::Vec3::new(0.0, 0.0, -back),
    );
    let particles = ParticleBatcher::new(wall.geometry.clone());
    let eye = glam::Vec3::new(0.0, 2.0, 0.0);
    let forward = -glam::Vec3::Z;
    let fov = 60f32.to_radians();
    let view_proj = perspective_infinite_reverse_z(fov, 96.0 / 54.0, 0.1)
        * glam::camera::rh::view::look_to_mat4(eye, forward, glam::Vec3::Y);
    let sun = glam::Vec3::new(0.0, 1.0, 0.15).normalize();
    let mut camera = CameraUniforms::zeroed();
    camera.view_proj = view_proj.to_cols_array_2d();
    camera.cascade_view_proj = gfx
        .cascade_view_projections(eye, forward, fov, sun)
        .map(|matrix| matrix.to_cols_array_2d());
    camera.camera_pos = eye.extend(gfx.shadow_resolution()).to_array();
    camera.sun_dir = sun.extend(1.0).to_array();
    camera.ambient = [0.0, 0.0, 0.0, 1.0];
    camera.indoor_ambient = [0.0; 4];
    camera.key_color = [4.0, 4.0, 4.0, 1.0];
    camera.lighting_params = [1.0, 0.5, 0.0, 0.0];
    camera.local_meta = [0.0, reach, 0.0, 0.0];
    camera.fog_params = [1.0e6, 1.0e6, 0.0, 0.0];
    let fog = FogVolume {
        density: 0.006,
        albedo: [1.0; 3],
        emission_brightness: 0.0,
        edge_fade: 0.0,
        ..Default::default()
    };
    gfx.set_fog_volumes(vec![GpuFogVolume::new(
        &fog,
        glam::Vec3::new(0.0, 0.0, -0.5 * back),
        glam::Quat::IDENTITY,
        glam::Vec3::new(4.0 * reach, 20.0, back + 4.0),
    )]);
    let mut pixels = Vec::new();
    for _ in 0..40 {
        gfx.write_frame_uniforms(
            &camera,
            &SkyUniforms {
                ndc_to_ray: sky_ray_matrix(view_proj),
                ..Default::default()
            },
        );
        pixels = gfx
            .render(
                [&roof, &wall].into_iter(),
                None,
                &particles,
                &GuiRenderData::default(),
                eye,
                view_proj,
                effects::PostProcess::default(),
                None,
            )
            .expect("offscreen frame")
            .expect("pixels");
    }
    let brightness = |column: usize| {
        let at = (27 * 96 + column) * 4;
        f32::from(pixels[at]) + f32::from(pixels[at + 1]) + f32::from(pixels[at + 2])
    };
    let (shaded, sunlit) = (brightness(20), brightness(76));
    assert!(
        sunlit > 150.0,
        "the fog beside the roof is sunlit: {sunlit}"
    );
    assert!(
        shaded < 0.1 * sunlit,
        "the fog under the roof is in its shadow all the way: {shaded} against {sunlit}"
    );
}

#[test]
fn volumetric_spot_is_steady_at_slice_boundary() {
    use glam::Vec3;
    let Ok(mut gfx) = Gfx::new_offscreen(192, 108) else {
        eprintln!("skipping fog test: no compatible GPU adapter");
        return;
    };
    gfx.apply_quality(crate::settings::Quality::Ultra.profile());
    gfx.set_temporal_accumulation(false);
    gfx.set_screen_space(false);
    let (vertices, indices) = mesh::cuboid(Vec3::new(160.0, 100.0, 1.0));
    let geometry = Geometry::new(&gfx, &vertices, &indices);
    let particles = ParticleBatcher::new(geometry.clone());
    let wall = GpuMesh::new(
        &gfx,
        geometry,
        None,
        [0.0, 0.0, 0.0, 1.0],
        [1.0; 2],
        false,
        0,
    );
    wall.write_model(&gfx, glam::Mat4::from_translation(Vec3::NEG_Z * 60.0));
    let view = perspective_infinite_reverse_z(60f32.to_radians(), 16.0 / 9.0, 0.1);
    let mut camera = super::temporal::camera_at(view);
    camera.ambient = [0.0; 4];
    camera.indoor_ambient = camera.ambient;
    let lamp = effects::LocalLight {
        kind: effects::LightKind::Spot {
            direction: Vec3::NEG_Y,
            angle: 40.0,
        },
        position: Vec3::new(0.0, 0.8, -28.0),
        color: Vec3::ONE,
        range: 4.0,
        brightness: 60.0,
        volumetric: 0.15,
        ..Default::default()
    };
    for count in [1, 17] {
        let mut lights = vec![(lamp, 0.05); count];
        for (other, _) in &mut lights[1..] {
            other.position.x = 100.0;
        }
        gfx.write_local_lights(
            &crate::render::pack_local_lights(&lights, Vec3::ZERO, false).uniforms,
        );
        camera.local_meta[0] = count as f32;
        let (mut low, mut high) = (u8::MAX, 0);
        for _ in 0..24 {
            gfx.note_world_change(true);
            super::temporal::write_frame(&gfx, &camera);
            let pixels = gfx
                .render(
                    std::iter::once(&wall),
                    None,
                    &particles,
                    &GuiRenderData::default(),
                    Vec3::ZERO,
                    view,
                    effects::PostProcess::default(),
                    None,
                )
                .unwrap()
                .unwrap();
            let beam = pixels[(54 * 192 + 96) * 4];
            let above = pixels[(44 * 192 + 96) * 4];
            assert!(
                beam > above.saturating_add(15),
                "{count} lamps: {beam} vs {above}"
            );
            low = low.min(beam);
            high = high.max(beam);
        }
        assert!(high - low <= 3, "{count} lamps: {low}..{high}");
    }
}

fn beam_across_the_view(gfx: &mut Gfx, depths: [f32; 2]) -> [f32; 2] {
    use glam::Vec3;
    let (vertices, indices) = mesh::cuboid(Vec3::new(160.0, 100.0, 1.0));
    let geometry = Geometry::new(gfx, &vertices, &indices);
    let particles = ParticleBatcher::new(geometry.clone());
    let black = [0.0, 0.0, 0.0, 1.0];
    let wall = GpuMesh::new(gfx, geometry, None, black, [1.0; 2], false, 0);
    wall.write_model(gfx, glam::Mat4::from_translation(Vec3::NEG_Z * 60.0));
    let view = perspective_infinite_reverse_z(60f32.to_radians(), 16.0 / 9.0, 0.1);
    let mut camera = super::temporal::camera_at(view);
    camera.ambient = [0.0; 4];
    camera.indoor_ambient = camera.ambient;
    camera.local_meta[0] = 1.0;
    depths.map(|depth| {
        let lamp = effects::LocalLight {
            kind: effects::LightKind::Spot {
                direction: Vec3::X,
                angle: 60.0,
            },
            position: Vec3::new(-3.0, 0.0, -depth),
            color: Vec3::ONE,
            range: 25.0,
            brightness: 240.0,
            volumetric: 0.15,
            ..Default::default()
        };
        gfx.write_local_lights(
            &crate::render::pack_local_lights(&[(lamp, 0.05)], Vec3::ZERO, false).uniforms,
        );
        let mut pixels = Vec::new();
        for _ in 0..40 {
            gfx.note_world_change(true);
            super::temporal::write_frame(gfx, &camera);
            pixels = gfx
                .render(
                    std::iter::once(&wall),
                    None,
                    &particles,
                    &GuiRenderData::default(),
                    Vec3::ZERO,
                    view,
                    effects::PostProcess::default(),
                    None,
                )
                .unwrap()
                .unwrap();
        }
        f32::from(pixels[(54 * 192 + 96) * 4])
    })
}

#[test]
fn local_volumetric_beam_preserves_visibility() {
    let Ok(mut gfx) = Gfx::new_offscreen(192, 108) else {
        eprintln!("skipping fog test: no compatible GPU adapter");
        return;
    };
    gfx.apply_quality(crate::settings::Quality::Ultra.profile());
    let [inside, ahead] = beam_across_the_view(&mut gfx, [0.0, 20.0]);
    assert!(ahead > 40.0, "a beam ahead shows: {ahead}");
    assert!(
        inside < 0.25 * ahead,
        "the beam round the eye washes the view: {inside} against {ahead}"
    );
}

#[test]
fn dense_fog_preserves_nearby_lamp_light() {
    let Ok(mut gfx) = Gfx::new_offscreen(192, 108) else {
        eprintln!("skipping fog test: no compatible GPU adapter");
        return;
    };
    gfx.apply_quality(crate::settings::Quality::Ultra.profile());
    let fog = FogVolume {
        density: 0.06,
        albedo: [1.0; 3],
        emission_brightness: 0.0,
        edge_fade: 0.0,
        ..Default::default()
    };
    gfx.set_fog_volumes(vec![GpuFogVolume::new(
        &fog,
        glam::Vec3::ZERO,
        glam::Quat::IDENTITY,
        glam::Vec3::splat(130.0),
    )]);
    let [inside, ahead] = beam_across_the_view(&mut gfx, [0.0, 20.0]);
    assert!(ahead > 10.0, "a beam ahead shows: {ahead}");
    assert!(
        inside > ahead,
        "the fog round the eye is lit: {inside} against {ahead}"
    );
}
