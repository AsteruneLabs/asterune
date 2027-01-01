use bytemuck::Zeroable;

use crate::render::depth::perspective_reverse_z;
use crate::render::effects;
use crate::render::geometry::bundle::{StaticBatchGroup, StaticCellInput, StaticInstance};
use crate::render::geometry::mesh::{Geometry, GpuMesh};
use crate::render::gfx::Gfx;
use crate::render::gpu_lease::GpuLease;
use crate::render::gui::GuiRenderData;
use crate::render::particles::particle_batch::ParticleBatcher;
use crate::render::scene::BoundingSphere;
#[cfg(feature = "render-shadows")]
use crate::render::scene::Frustum;
use crate::render::uniforms::{CameraUniforms, SkyUniforms, sky_ray_matrix};
use crate::{mesh, settings};

#[test]
fn opaque_bundle_invalidates_changed_draws() {
    let Ok(mut gfx) = Gfx::new_offscreen(64, 64) else {
        eprintln!("skipping opaque bundle regression: no compatible GPU adapter");
        return;
    };
    gfx.set_offscreen_readback(true);
    let (vertices, indices) = mesh::cuboid(glam::Vec3::ONE);
    let cube = Geometry::new(&gfx, &vertices, &indices);
    let particles = ParticleBatcher::new(cube.clone());
    let mut red = GpuMesh::new(
        &gfx,
        cube.clone(),
        None,
        [1.0, 0.0, 0.0, 1.0],
        [1.0; 2],
        false,
        0,
    );
    let blue = GpuMesh::new(&gfx, cube, None, [0.0, 0.0, 1.0, 1.0], [1.0; 2], false, 0);
    let model = glam::Mat4::from_translation(glam::Vec3::new(0.0, 0.0, -3.0));
    red.write_model(&gfx, model);
    blue.write_model(&gfx, model);
    let mut camera = CameraUniforms::zeroed();
    camera.view_proj = perspective_reverse_z(1.0, 1.0, 0.05, 100.0).to_cols_array_2d();
    camera.ambient = [1.0, 1.0, 1.0, 0.0];
    camera.indoor_ambient = camera.ambient;
    camera.key_color = [0.0, 0.0, 0.0, 1.0];
    camera.fog_params = [1.0e6, 1.0e6, 0.0, 0.0];
    gfx.write_frame_uniforms(
        &camera,
        &SkyUniforms {
            ndc_to_ray: sky_ray_matrix(glam::Mat4::from_cols_array_2d(&camera.view_proj)),
            ..Default::default()
        },
    );

    let draw = |gfx: &mut Gfx, meshes: &[&GpuMesh]| {
        gfx.render(
            meshes.iter().copied(),
            None,
            &particles,
            &GuiRenderData::default(),
            glam::Vec3::ZERO,
            glam::Mat4::from_cols_array_2d(&camera.view_proj),
            effects::PostProcess::default(),
            None,
        )
        .unwrap()
        .unwrap()
    };
    let check = |gfx: &mut Gfx, meshes: &[&GpuMesh]| {
        let reused = draw(gfx, meshes);
        assert!(gfx.opaque_bundles[gfx.active_environment.get()].matches(meshes));
        gfx.opaque_bundles = Default::default();
        let rebuilt = draw(gfx, meshes);
        assert_eq!(
            reused, rebuilt,
            "cached commands differ from freshly encoded commands"
        );
        reused
    };
    let initial = check(&mut gfx, &[&red]);
    assert!(
        initial.as_chunks::<4>().0.iter().any(|p| p[0] > p[2] + 30),
        "red mesh must be visible"
    );
    red.set_color([0.0, 1.0, 0.0, 1.0]);
    red.write_model(&gfx, model * glam::Mat4::from_scale(glam::Vec3::splat(1.5)));
    assert!(
        gfx.opaque_bundles[0].matches(&[&red]),
        "uniform writes do not invalidate commands"
    );
    let changed = check(&mut gfx, &[&red]);
    assert_ne!(initial, changed);
    assert!(
        changed
            .as_chunks::<4>()
            .0
            .iter()
            .any(|p| p[1] > p[0].saturating_add(30)),
        "updated green color must reach the GPU"
    );

    let (vertices, indices) = mesh::cuboid(glam::Vec3::new(0.3, 2.0, 1.0));
    red.geometry = Geometry::new(&gfx, &vertices, &indices);
    red.write_model(&gfx, model);
    assert!(!gfx.opaque_bundles[0].matches(&[&red]));
    check(&mut gfx, &[&red]);
    assert!(!gfx.opaque_bundles[0].matches(&[&blue]));
    check(&mut gfx, &[&blue]);
    check(&mut gfx, &[&red, &blue]);
    assert!(!gfx.opaque_bundles[0].matches(&[&blue, &red]));
    check(&mut gfx, &[&blue, &red]);
    check(&mut gfx, &[]);
    check(&mut gfx, &[&red]);

    // Differing eye frusta must keep independent command caches. Draw both
    // eye sets twice: the right eye must not evict the left eye's bundle.
    gfx.set_secondary_view(false);
    draw(&mut gfx, &[&red]);
    gfx.set_secondary_view(true);
    draw(&mut gfx, &[&blue]);
    assert!(gfx.opaque_bundles[0].matches(&[&red]));
    assert!(gfx.opaque_bundles[2].matches(&[&blue]));
    let right_bundle = gfx.opaque_bundles[2].bundle.clone();
    gfx.set_secondary_view(false);
    draw(&mut gfx, &[&red]);
    assert_eq!(gfx.opaque_bundles[2].bundle, right_bundle);

    gfx.active_environment.set(1);
    check(&mut gfx, &[&red]);
    gfx.resize(128, 64);
    gfx.set_world_viewport(Some([32.0, 0.0, 64.0, 64.0]));
    check(&mut gfx, &[&red]);
    let mut quality = settings::current().profile();
    quality.texture_anisotropy = if quality.texture_anisotropy == 1 {
        4
    } else {
        1
    };
    assert!(gfx.apply_quality(quality));
    assert!(
        gfx.opaque_bundles
            .iter()
            .all(|cache| cache.bundle.is_none())
    );
    check(&mut gfx, &[&red]);
}

#[cfg(feature = "particles")]
#[test]
fn particle_batches_split_on_state_change() {
    let Ok(gfx) = Gfx::new_offscreen(64, 64) else {
        eprintln!("skipping particle batch regression: no compatible GPU adapter");
        return;
    };
    let (vertices, indices) = mesh::billboard_quad();
    let mut batcher = ParticleBatcher::new(Geometry::new(&gfx, &vertices, &indices));
    for _ in 0..3 {
        batcher.begin();
        for (texture, blend) in [
            (1, effects::BlendMode::Alpha),
            (1, effects::BlendMode::Alpha),
            (1, effects::BlendMode::Additive),
            (2, effects::BlendMode::Alpha),
            (1, effects::BlendMode::Alpha),
        ] {
            batcher.push(
                texture,
                blend,
                StaticInstance::particle(glam::Mat4::IDENTITY, [1.0; 4], 0, 0.0, glam::Vec3::ZERO),
            );
        }
        assert_eq!(batcher.instance_count(), 5);
        assert_eq!(
            batcher
                .batches
                .iter()
                .map(|b| (b.texture, b.blend.index(), b.instances.len()))
                .collect::<Vec<_>>(),
            vec![(1, 1, 1)]
        );
        batcher.upload(&gfx);
        assert_eq!(
            batcher.ordered.tags,
            vec![
                (1, effects::BlendMode::Alpha),
                (1, effects::BlendMode::Alpha),
                (2, effects::BlendMode::Alpha),
                (1, effects::BlendMode::Alpha),
            ]
        );
        assert_eq!(batcher.ordered.runs.len(), 3);
    }
}

#[cfg(feature = "render-shadows")]
#[test]
fn static_cells_culled_per_pass() {
    let Ok(mut gfx) = Gfx::new_offscreen(64, 64) else {
        eprintln!("skipping static cell regression: no compatible GPU adapter");
        return;
    };
    let (vertices, indices) = mesh::cuboid(glam::Vec3::ONE);
    let cube = Geometry::new(&gfx, &vertices, &indices);
    let instance = |at: glam::Vec3| {
        StaticInstance::part(
            glam::Mat4::from_translation(at),
            [1.0; 4],
            0,
            "",
            [0; 6],
            0.0,
        )
    };
    let cell = |at: glam::Vec3, caster_count: u32| StaticCellInput {
        bounds: BoundingSphere {
            center: at,
            radius: 2.0,
        },
        groups: vec![StaticBatchGroup {
            geometry: cube.clone(),
            instances: vec![instance(at), instance(at + glam::Vec3::X)],
            caster_count,
        }],
    };
    let ahead = glam::Vec3::new(0.0, 0.0, -20.0);
    let behind = glam::Vec3::new(0.0, 0.0, 20.0);
    let beside = glam::Vec3::new(60.0, 0.0, 0.0);
    let bundle = gfx.create_world_bundle(vec![cell(ahead, 2), cell(behind, 0), cell(beside, 1)]);
    assert_eq!(bundle.cell_count(), 3);
    assert_eq!(bundle.batch_count(), 3);
    assert_eq!(
        bundle.instance_bytes(),
        6 * std::mem::size_of::<StaticInstance>() as u64
    );

    let view_projection = perspective_reverse_z(1.0, 1.0, 0.05, 100.0);
    let frustum = Frustum::from_view_projection(view_projection);
    let visible = bundle.visible_cells(&frustum, glam::Vec3::ZERO, f32::INFINITY);
    assert_eq!(visible, vec![0]);
    assert_eq!(bundle.visible_instances(&visible), 2);
    assert!(
        bundle
            .visible_cells(&frustum, glam::Vec3::ZERO, 10.0)
            .is_empty()
    );

    let everywhere =
        glam::camera::rh::proj::directx::orthographic(-100.0, 100.0, -100.0, 100.0, -100.0, 100.0);
    assert_eq!(bundle.cascade_cell_count(everywhere), 2);

    let near_ahead = bundle.local_shadow_key(ahead, 5.0, None);
    let near_behind = bundle.local_shadow_key(behind, 5.0, None);
    let nowhere = bundle.local_shadow_key(glam::Vec3::new(1000.0, 0.0, 0.0), 5.0, None);
    assert_ne!(near_ahead, nowhere);
    assert_eq!(near_behind, nowhere);
    assert_ne!(
        near_ahead,
        bundle.local_shadow_key(ahead, 100.0, None),
        "reach changes the set"
    );

    gfx.set_offscreen_readback(true);
    let particles = ParticleBatcher::new(cube.clone());
    let mut camera = CameraUniforms::zeroed();
    camera.view_proj = view_projection.to_cols_array_2d();
    camera.ambient = [1.0, 1.0, 1.0, 0.0];
    camera.indoor_ambient = camera.ambient;
    camera.key_color = [0.0, 0.0, 0.0, 1.0];
    camera.fog_params = [1.0e6, 1.0e6, 0.0, 0.0];
    gfx.write_frame_uniforms(
        &camera,
        &SkyUniforms {
            ndc_to_ray: sky_ray_matrix(view_projection),
            ..Default::default()
        },
    );
    gfx.write_point_shadow_casters(&[effects::PointShadowLight {
        position: ahead + glam::Vec3::Y * 3.0,
        range: 12.0,
        near: 0.05,
        layers: Default::default(),
    }]);
    gfx.write_projected_shadow_casters(&[effects::ProjectedShadowLight {
        view: glam::camera::rh::proj::directx::orthographic(-10.0, 10.0, -10.0, 10.0, 0.1, 40.0)
            * glam::camera::rh::view::look_at_mat4(
                ahead + glam::Vec3::Y * 10.0,
                ahead,
                glam::Vec3::Z,
            ),
        position: ahead,
        range: 12.0,
        layers: Default::default(),
    }]);
    let error_scope = gfx.device.push_error_scope(wgpu::ErrorFilter::Validation);
    for _ in 0..2 {
        gfx.render(
            std::iter::empty(),
            Some(&bundle),
            &particles,
            &GuiRenderData::default(),
            glam::Vec3::ZERO,
            view_projection,
            effects::PostProcess::default(),
            None,
        )
        .expect("offscreen frame with a static bundle");
    }
    let left = bundle.opaque_bundle(&gfx, &[0]).unwrap();
    assert_eq!(left, bundle.opaque_bundle(&gfx, &[0]).unwrap());
    gfx.set_secondary_view(true);
    let right = bundle.opaque_bundle(&gfx, &[1]).unwrap();
    assert_ne!(left, right);
    gfx.set_secondary_view(false);
    assert_eq!(left, bundle.opaque_bundle(&gfx, &[0]).unwrap());
    assert_ne!(left, bundle.opaque_bundle(&gfx, &[0, 2]).unwrap());
    let previous_bindings = bundle.opaque_bundle(&gfx, &[0]).unwrap();
    gfx.rebuild_world_bind_groups();
    assert_ne!(previous_bindings, bundle.opaque_bundle(&gfx, &[0]).unwrap());
    let error = pollster::block_on(error_scope.pop());
    assert!(
        error.is_none(),
        "the static passes failed validation: {error:?}"
    );
    assert_eq!(
        gfx.render_timings().static_instances,
        2,
        "the visible cell's instances"
    );
}

#[test]
fn gpu_culled_glow_matches_cell_glow() {
    let Ok(mut gfx) = Gfx::new_offscreen(96, 96) else {
        eprintln!("skipping glow regression: no compatible GPU adapter");
        return;
    };
    gfx.set_offscreen_readback(true);
    let (vertices, indices) = mesh::cuboid(glam::Vec3::ONE);
    let cube = Geometry::new(&gfx, &vertices, &indices);
    let particles = ParticleBatcher::new(cube.clone());
    let cells = || {
        [
            (glam::Vec3::new(-0.8, 0.0, -4.0), 2, [1.0, 0.1, 0.0, 1.0]),
            (glam::Vec3::new(0.8, 0.0, -5.0), 2, [1.0, 0.1, 0.0, 1.0]),
            (glam::Vec3::new(0.8, 0.0, -3.0), 0, [0.05, 0.05, 0.05, 1.0]),
        ]
        .into_iter()
        .map(|(position, material, color)| StaticCellInput {
            bounds: BoundingSphere {
                center: position,
                radius: 0.9,
            },
            groups: vec![StaticBatchGroup {
                geometry: cube.clone(),
                instances: vec![StaticInstance::part(
                    glam::Mat4::from_translation(position),
                    color,
                    material,
                    "",
                    [0; 6],
                    0.0,
                )],
                caster_count: 0,
            }],
        })
        .collect()
    };
    let gpu_bundle = gfx.create_world_bundle(cells());
    if gpu_bundle.gpu().is_none() {
        eprintln!("skipping indirect glow comparison: GPU culling unavailable");
        return;
    }
    let culling = gfx.gpu_cull.take();
    let cpu_bundle = gfx.create_world_bundle(cells());
    gfx.gpu_cull = culling;
    let view_projection = perspective_reverse_z(1.0, 1.0, 0.05, 100.0);
    let mut camera = CameraUniforms::zeroed();
    camera.view_proj = view_projection.to_cols_array_2d();
    camera.ambient = [0.1, 0.1, 0.1, 0.0];
    camera.indoor_ambient = camera.ambient;
    camera.key_color = [0.0, 0.0, 0.0, 1.0];
    camera.fog_params = [1.0e6, 1.0e6, 0.0, 0.0];
    gfx.write_frame_uniforms(
        &camera,
        &SkyUniforms {
            ndc_to_ray: sky_ray_matrix(view_projection),
            ..Default::default()
        },
    );
    let mut render = |bundle| {
        gfx.render(
            std::iter::empty(),
            Some(bundle),
            &particles,
            &GuiRenderData::default(),
            glam::Vec3::ZERO,
            view_projection,
            effects::PostProcess::default(),
            None,
        )
        .unwrap()
        .unwrap()
    };
    let first = render(&gpu_bundle);
    let next = render(&gpu_bundle);
    let reference = render(&cpu_bundle);
    for image in [&first, &next] {
        let difference: usize = image
            .iter()
            .zip(&reference)
            .map(|(a, b)| a.abs_diff(*b) as usize)
            .sum();
        assert!(
            difference < image.len(),
            "glow changed by more than one channel value on average: {difference}"
        );
        assert!(
            image
                .as_chunks::<4>()
                .0
                .iter()
                .any(|p| p[0] > p[2].saturating_add(40)),
            "visible neon must be present"
        );
    }
}

#[test]
fn render_bundle_drop_releases_source_buffers() {
    let _lease = GpuLease::acquire();
    let instance = wgpu::Instance::new(wgpu::InstanceDescriptor::new_without_display_handle());
    let Ok(adapter) = pollster::block_on(instance.request_adapter(&Default::default())) else {
        eprintln!("skipping render bundle lifetime regression: no compatible GPU adapter");
        return;
    };
    let (device, queue) = pollster::block_on(adapter.request_device(&Default::default()))
        .expect("render bundle lifetime test device");
    let live_buffers = || {
        queue.submit([device.create_command_encoder(&Default::default()).finish()]);
        let _ = device.poll(wgpu::PollType::wait_indefinitely());
        device.get_internal_counters().hal.buffers.read()
    };
    let baseline = live_buffers();
    for _ in 0..128 {
        let buffer = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("bundle_lifetime_regression"),
            size: 256,
            usage: wgpu::BufferUsages::VERTEX,
            mapped_at_creation: false,
        });
        let mut encoder =
            device.create_render_bundle_encoder(&wgpu::RenderBundleEncoderDescriptor {
                label: Some("bundle_lifetime_regression"),
                color_formats: &[Some(wgpu::TextureFormat::Rgba8Unorm)],
                depth_stencil: None,
                sample_count: 1,
                multiview: None,
            });
        encoder.set_vertex_buffer(0, buffer.slice(..));
        let bundle = encoder.finish(&Default::default());
        drop(buffer);
        assert_eq!(live_buffers(), baseline + 1, "the bundle keeps its buffer");
        let retained = bundle.clone();
        drop(bundle);
        assert_eq!(
            live_buffers(),
            baseline + 1,
            "a clone keeps its bundle alive"
        );
        drop(retained);
        assert_eq!(
            live_buffers(),
            baseline,
            "the last handle releases its buffer"
        );
    }
}
