use bytemuck::Zeroable;
use glam::{Mat4, Vec3};

use crate::mesh;
use crate::render::lighting::shadow;
use crate::render::{
    BoundingSphere, CameraUniforms, Geometry, Gfx, GpuMesh, GuiRenderData, ParticleBatcher,
    SURFACE_APPEARANCE, SkyUniforms, StaticBatchGroup, StaticCellInput, StaticInstance,
    SurfaceBinding, buffers, effects, perspective_reverse_z,
};

fn shadow_depth(gfx: &Gfx) -> Vec<u8> {
    let texture = &gfx.sun_shadows.texture;
    let row = texture.width() * 4;
    let buffer = buffers::readback(
        &gfx.device,
        "shadow_cache_check",
        u64::from(row * texture.height() * texture.depth_or_array_layers()),
    );
    let mut encoder = gfx.device.create_command_encoder(&Default::default());
    encoder.copy_texture_to_buffer(
        wgpu::TexelCopyTextureInfo {
            texture,
            mip_level: 0,
            origin: Default::default(),
            aspect: wgpu::TextureAspect::DepthOnly,
        },
        wgpu::TexelCopyBufferInfo {
            buffer: &buffer,
            layout: wgpu::TexelCopyBufferLayout {
                offset: 0,
                bytes_per_row: Some(row),
                rows_per_image: Some(texture.height()),
            },
        },
        texture.size(),
    );
    gfx.queue.submit([encoder.finish()]);
    let (tx, rx) = std::sync::mpsc::channel();
    buffer
        .slice(..)
        .map_async(wgpu::MapMode::Read, move |result| {
            tx.send(result).unwrap();
        });
    gfx.device
        .poll(wgpu::PollType::wait_indefinitely())
        .unwrap();
    rx.recv().unwrap().unwrap();
    buffer.slice(..).get_mapped_range().unwrap().to_vec()
}

#[test]
fn scene_shadow_cache_matches_rebuild_after_edits() {
    let Ok(mut gfx) = Gfx::new_offscreen(32, 32) else {
        eprintln!("skipping shadow cache validation: no compatible GPU adapter");
        return;
    };
    gfx.set_temporal_accumulation(false);
    gfx.set_screen_space(false);
    let targets = shadow::create_shadow_targets(&gfx.device, 512);
    gfx.sun_shadows.texture = targets.texture;
    gfx.sun_shadows.target_views = targets.cascade_target_views;
    let (vertices, indices) = mesh::cuboid(Vec3::ONE);
    let small = Geometry::new(&gfx, &vertices, &indices);
    let indices: Vec<_> = (0..1500).flat_map(|_| indices.iter().copied()).collect();
    let large = Geometry::new(&gfx, &vertices, &indices);
    let particles = ParticleBatcher::new(small.clone());
    let mut stationary = GpuMesh::new(&gfx, large, None, [1.; 4], [1.; 2], false, 0);
    stationary.static_shadow = true;
    stationary.write_model(&gfx, Mat4::from_translation(Vec3::new(-1., 0., -3.)));
    let moving = GpuMesh::new(&gfx, small, None, [1.; 4], [1.; 2], false, 0);
    moving.write_model(&gfx, Mat4::from_translation(Vec3::new(1., 0., -3.)));
    let view = perspective_reverse_z(1., 1., 0.1, 100.);
    let light = glam::camera::rh::proj::directx::orthographic(-4., 4., -4., 4., 0.1, 20.)
        * glam::camera::rh::view::look_at_mat4(
            Vec3::new(0., 6., 1.),
            Vec3::new(0., 0., -3.),
            Vec3::Y,
        );
    let mut camera = CameraUniforms::zeroed();
    camera.view_proj = view.to_cols_array_2d();
    camera.cascade_view_proj =
        [light.to_cols_array_2d(); crate::render::constants::SHADOW_CASCADES];
    camera.ambient = [1., 1., 1., 1.];
    camera.key_color = [1., 1., 1., 1.];
    camera.fog_params = [1e6, 1e6, 0., 0.];
    let draw = |gfx: &mut Gfx, meshes: &[&GpuMesh], camera: &CameraUniforms| {
        gfx.write_frame_uniforms(camera, &SkyUniforms::default());
        gfx.render(
            meshes.iter().copied(),
            None,
            &particles,
            &GuiRenderData::default(),
            Vec3::ZERO,
            view,
            effects::PostProcess::default(),
            None,
        )
        .unwrap();
        shadow_depth(gfx)
    };
    let check = |gfx: &mut Gfx, meshes: &[&GpuMesh], camera: &CameraUniforms| {
        gfx.sun_shadows.cache.borrow_mut().enabled = true;
        let reused = draw(gfx, meshes, camera);
        gfx.sun_shadows.cache.borrow_mut().enabled = false;
        let fresh = draw(gfx, meshes, camera);
        assert_eq!(reused, fresh, "cached and fresh shadow depths differ");
        gfx.sun_shadows.cache.borrow_mut().enabled = true;
        reused
    };
    check(&mut gfx, &[&stationary, &moving], &camera);
    let initial = check(&mut gfx, &[&stationary, &moving], &camera);
    assert!(
        initial
            .as_chunks::<4>()
            .0
            .iter()
            .any(|bytes| f32::from_le_bytes(*bytes) < 0.99)
    );
    assert_eq!(
        gfx.sun_shadows.cache.borrow().renders,
        crate::render::constants::SHADOW_CASCADES
    );
    gfx.sun_shadows.cache.borrow_mut().enabled = true;
    draw(&mut gfx, &[&stationary, &moving], &camera);
    let stationary_renders = gfx.sun_shadows.cache.borrow().renders;
    moving.write_model(&gfx, Mat4::from_translation(Vec3::new(-2.0, 1.0, -4.0)));
    let restored = draw(&mut gfx, &[&stationary, &moving], &camera);
    assert_eq!(
        gfx.sun_shadows.cache.borrow().renders,
        stationary_renders,
        "moving a caster reuses stationary depth"
    );
    assert!(
        gfx.sun_shadows.cache.borrow().bytes() < 4 * 512 * 512 * 4,
        "small moving footprints must not allocate full cascade backups"
    );
    assert!(
        gfx.sun_shadows.cache.borrow().restores >= 4,
        "moving shadow regions use raster restoration"
    );
    gfx.sun_shadows.cache.borrow_mut().enabled = false;
    assert_eq!(
        restored,
        draw(&mut gfx, &[&stationary, &moving], &camera),
        "restoring removes the old moving shadow exactly"
    );
    gfx.sun_shadows.cache.borrow_mut().enabled = true;
    draw(&mut gfx, &[&stationary, &moving], &camera);
    let removed = draw(&mut gfx, &[&stationary], &camera);
    assert_eq!(
        gfx.sun_shadows.cache.borrow().bytes(),
        0,
        "an entirely stationary scene needs no backup storage"
    );
    gfx.sun_shadows.cache.borrow_mut().enabled = false;
    assert_eq!(
        removed,
        draw(&mut gfx, &[&stationary], &camera),
        "deleting a moving caster leaves no stale depth"
    );
    gfx.sun_shadows.cache.borrow_mut().enabled = true;
    draw(&mut gfx, &[&stationary, &moving], &camera);
    draw(&mut gfx, &[&moving], &camera);
    let reappeared = draw(&mut gfx, &[&stationary, &moving], &camera);
    gfx.sun_shadows.cache.borrow_mut().enabled = false;
    assert_eq!(
        reappeared,
        draw(&mut gfx, &[&stationary, &moving], &camera),
        "crossing the cache threshold restores all stationary depth"
    );
    let at = Vec3::new(2.5, 0.0, -4.0);
    let bundle = gfx.create_world_bundle(vec![StaticCellInput {
        bounds: BoundingSphere {
            center: at,
            radius: 2.0,
        },
        groups: vec![StaticBatchGroup {
            geometry: moving.geometry.clone(),
            instances: vec![StaticInstance::part(
                Mat4::from_translation(at),
                [1.0; 4],
                0,
                "",
                [0; 6],
                0.0,
            )],
            caster_count: 1,
        }],
    }]);
    let bundled = |gfx: &mut Gfx, bundle| {
        gfx.write_frame_uniforms(&camera, &SkyUniforms::default());
        gfx.render(
            [&stationary, &moving].into_iter(),
            bundle,
            &particles,
            &GuiRenderData::default(),
            Vec3::ZERO,
            view,
            effects::PostProcess::default(),
            None,
        )
        .unwrap();
        shadow_depth(gfx)
    };
    gfx.sun_shadows.cache.borrow_mut().enabled = true;
    bundled(&mut gfx, None);
    let with_bundle = bundled(&mut gfx, Some(&bundle));
    let without_bundle = bundled(&mut gfx, None);
    assert_ne!(
        with_bundle, without_bundle,
        "the primitive bundle casts a shadow"
    );
    gfx.sun_shadows.cache.borrow_mut().enabled = false;
    assert_eq!(
        without_bundle,
        bundled(&mut gfx, None),
        "leaving an invalidated cache clears primitive shadow footprints"
    );
    moving.write_model(&gfx, Mat4::from_translation(Vec3::new(0., 1., -2.)));
    assert_ne!(check(&mut gfx, &[&stationary, &moving], &camera), initial);
    draw(&mut gfx, &[&stationary, &moving], &camera);
    let stationary_renders = gfx.sun_shadows.cache.borrow().renders;
    draw(&mut gfx, &[&stationary, &moving], &camera);
    assert_eq!(gfx.sun_shadows.cache.borrow().renders, stationary_renders);
    stationary.write_model(&gfx, Mat4::from_translation(Vec3::new(-0.5, 1., -3.)));
    check(&mut gfx, &[&stationary, &moving], &camera);
    check(&mut gfx, &[&stationary, &moving], &camera);
    check(&mut gfx, &[&stationary, &moving], &camera);
    assert!(gfx.sun_shadows.cache.borrow().renders > stationary_renders);
    let mut faded = vertices.clone();
    for vertex in &mut faded {
        vertex.color[3] = 0;
    }
    let original = stationary.geometry.clone();
    stationary.set_geometry(&gfx, Geometry::new(&gfx, &faded, &indices));
    stationary.set_surface_maps(
        &gfx,
        None,
        None,
        None,
        None,
        SURFACE_APPEARANCE | (2 << 6) | (16384 << 8),
    );
    stationary.rewrite(&gfx);
    let masked = check(&mut gfx, &[&stationary, &moving], &camera);
    let alone = check(&mut gfx, &[&moving], &camera);
    assert!(masked == alone, "discarded vertices cast a shadow");
    stationary.set_geometry(&gfx, original);
    let alpha = gfx.upload_texture(&[255, 255, 255, 0], 1);
    stationary.set_surface_maps(
        &gfx,
        Some(&alpha),
        None,
        None,
        None,
        SURFACE_APPEARANCE | (2 << 6) | (16384 << 8),
    );
    stationary.rewrite(&gfx);
    check(&mut gfx, &[&stationary, &moving], &camera);
    check(&mut gfx, &[&stationary, &moving], &camera);
    camera.cascade_view_proj = [(Mat4::from_translation(Vec3::new(0.2, 0., 0.)) * light)
        .to_cols_array_2d();
        crate::render::constants::SHADOW_CASCADES];
    check(&mut gfx, &[&stationary, &moving], &camera);
    check(&mut gfx, &[&stationary, &moving], &camera);
    check(&mut gfx, &[&moving], &camera);
}

#[test]
fn shadow_cells_match_draws_after_move_and_rebind() {
    let Ok(mut gfx) = Gfx::new_offscreen(32, 32) else {
        eprintln!("skipping shadow cell validation: no compatible GPU adapter");
        return;
    };
    gfx.set_temporal_accumulation(false);
    gfx.set_screen_space(false);
    let targets = shadow::create_shadow_targets(&gfx.device, 512);
    gfx.sun_shadows.texture = targets.texture;
    gfx.sun_shadows.target_views = targets.cascade_target_views;
    let (vertices, indices) = mesh::cuboid(Vec3::splat(2.0));
    let indices: Vec<_> = (0..10).flat_map(|_| indices.iter().copied()).collect();
    let geometry = Geometry::new(&gfx, &vertices, &indices);
    let particles = ParticleBatcher::new(geometry.clone());
    let flags = SURFACE_APPEARANCE | (2 << 6) | (16384 << 8);
    let shared_maps = std::rc::Rc::new(SurfaceBinding {
        color: Some(std::rc::Rc::new(gfx.upload_texture(
            &[
                255, 255, 255, 0, 255, 255, 255, 255, 255, 255, 255, 255, 255, 255, 255, 0,
            ],
            2,
        ))),
        normal: None,
        surface: None,
        emissive: None,
        flags,
        key: 1,
    });
    let mut meshes: Vec<_> = (0..160)
        .map(|index| {
            let mut mesh = GpuMesh::new(&gfx, geometry.clone(), None, [1.0; 4], [1.0; 2], false, 0);
            mesh.set_surface_maps(&gfx, shared_maps.color.as_deref(), None, None, None, flags);
            mesh.surface_residency = Some(shared_maps.clone());
            mesh.static_shadow = true;
            mesh.write_model(
                &gfx,
                Mat4::from_translation(Vec3::new(
                    (index % 16) as f32 * 16.0 - 120.0,
                    0.0,
                    (index / 16) as f32 * 16.0 - 72.0,
                )),
            );
            mesh
        })
        .collect();
    let view = perspective_reverse_z(1.0, 1.0, 0.1, 300.0);
    let mut camera = CameraUniforms::zeroed();
    camera.view_proj = view.to_cols_array_2d();
    camera.ambient = [1.0; 4];
    camera.key_color = [1.0; 4];
    camera.fog_params = [1e6, 1e6, 0.0, 0.0];
    let light = |x, z| {
        let target = Vec3::new(x, 0.0, z);
        (glam::camera::rh::proj::directx::orthographic(-40.0, 40.0, -40.0, 40.0, 0.1, 300.0)
            * glam::camera::rh::view::look_at_mat4(target + Vec3::Y * 100.0, target, Vec3::Z))
        .to_cols_array_2d()
    };
    let draw = |gfx: &mut Gfx, meshes: &[GpuMesh], camera: &CameraUniforms, grouped| {
        gfx.sun_shadows.cells.borrow_mut().enabled = grouped;
        gfx.sun_shadows.cache.borrow_mut().enabled = grouped;
        for batch in gfx.sun_shadows.multi.borrow_mut().iter_mut() {
            batch.enabled = grouped;
        }
        gfx.write_frame_uniforms(camera, &SkyUniforms::default());
        gfx.render(
            meshes.iter(),
            None,
            &particles,
            &GuiRenderData::default(),
            Vec3::ZERO,
            view,
            effects::PostProcess::default(),
            None,
        )
        .unwrap();
        if grouped {
            assert!(
                gfx.sun_shadows.cells.borrow().active
                    || gfx
                        .sun_shadows
                        .multi
                        .borrow()
                        .iter()
                        .any(|batch| batch.active())
            );
        }
        shadow_depth(gfx)
    };
    let check = |gfx: &mut Gfx, meshes: &[GpuMesh], camera: &CameraUniforms| {
        let grouped = draw(gfx, meshes, camera, true);
        assert_eq!(
            grouped,
            draw(gfx, meshes, camera, false),
            "spatial bundles must match individual shadow draws"
        );
        grouped
    };
    let mut rebuilds = None;
    for (x, z) in [(0.0, 0.0), (20.0, 15.0), (-33.0, 60.0)] {
        camera.cascade_view_proj = [light(x, z); crate::render::constants::SHADOW_CASCADES];
        check(&mut gfx, &meshes, &camera);
        let count = gfx.sun_shadows.cells.borrow().rebuilds;
        if let Some(previous) = rebuilds {
            assert_eq!(
                count, previous,
                "moving cameras reuse spatial shadow commands"
            );
        }
        rebuilds = Some(count);
    }
    camera.cascade_view_proj = [light(0.0, 0.0); crate::render::constants::SHADOW_CASCADES];
    let initial = check(&mut gfx, &meshes, &camera);
    assert!(
        initial
            .as_chunks::<4>()
            .0
            .iter()
            .any(|bytes| f32::from_le_bytes(*bytes) < 0.99)
    );
    meshes[87].write_model(&gfx, Mat4::from_translation(Vec3::new(-7.0, 3.0, 7.0)));
    check(&mut gfx, &meshes, &camera);
    meshes[88].write_model(&gfx, Mat4::from_translation(Vec3::new(80.0, 0.0, 80.0)));
    let moved = check(&mut gfx, &meshes, &camera);
    assert_ne!(
        initial, moved,
        "moving between cells updates their bounds and membership"
    );
    let alpha = gfx.upload_texture(&[255, 255, 255, 0], 1);
    meshes[87].set_surface_maps(
        &gfx,
        Some(&alpha),
        None,
        None,
        None,
        SURFACE_APPEARANCE | (2 << 6) | (16384 << 8),
    );
    meshes[87].rewrite(&gfx);
    assert_ne!(
        moved,
        check(&mut gfx, &meshes, &camera),
        "changed bind groups invalidate cells"
    );
    let (vertices, indices) = mesh::cuboid(Vec3::new(2.0, 6.0, 2.0));
    meshes[86].geometry = Geometry::new(&gfx, &vertices, &indices);
    meshes[86].write_model(&gfx, Mat4::from_translation(Vec3::new(-24.0, 0.0, 8.0)));
    check(&mut gfx, &meshes, &camera);
    meshes[89].static_shadow = false;
    check(&mut gfx, &meshes, &camera);
    meshes.remove(86);
    check(&mut gfx, &meshes, &camera);
    camera.cascade_view_proj =
        [(glam::camera::rh::proj::directx::orthographic(-160.0, 160.0, -160.0, 160.0, 0.1, 300.0)
            * glam::camera::rh::view::look_at_mat4(Vec3::Y * 100.0, Vec3::ZERO, Vec3::Z))
        .to_cols_array_2d(); crate::render::constants::SHADOW_CASCADES];
    let individual = draw(&mut gfx, &meshes, &camera, false);
    let accelerated = draw(&mut gfx, &meshes, &camera, true);
    assert_eq!(
        individual, accelerated,
        "indirect shadow depths match individual rendering"
    );
    assert!(
        gfx.sun_shadows
            .multi
            .borrow()
            .iter()
            .any(|batch| batch.active())
    );
    check(&mut gfx, &meshes, &camera);
}

struct RedrawnScene {
    gfx: Gfx,
    stationary: GpuMesh,
    small: std::rc::Rc<Geometry>,
    coarse: std::rc::Rc<Geometry>,
    view: Mat4,
    camera: CameraUniforms,
    time: Option<f32>,
}

impl RedrawnScene {
    fn new() -> Option<Self> {
        let mut gfx = Gfx::new_offscreen(32, 32).ok()?;
        gfx.set_temporal_accumulation(false);
        gfx.set_screen_space(false);
        let targets = shadow::create_shadow_targets(&gfx.device, 512);
        gfx.sun_shadows.texture = targets.texture;
        gfx.sun_shadows.target_views = targets.cascade_target_views;
        let (vertices, indices) = mesh::cuboid(Vec3::ONE);
        let small = Geometry::new(&gfx, &vertices, &indices);
        let indices: Vec<_> = (0..1500).flat_map(|_| indices.iter().copied()).collect();
        let large = Geometry::new(&gfx, &vertices, &indices);
        let mut stationary = GpuMesh::new(&gfx, large, None, [1.; 4], [1.; 2], false, 0);
        stationary.static_shadow = true;
        stationary.write_model(&gfx, Mat4::from_translation(Vec3::new(-2., 0., -3.)));
        let view = perspective_reverse_z(1., 1., 0.1, 100.);
        let light = glam::camera::rh::proj::directx::orthographic(-4., 4., -4., 4., 0.1, 20.)
            * glam::camera::rh::view::look_at_mat4(
                Vec3::new(0., 6., 1.),
                Vec3::new(0., 0., -3.),
                Vec3::Y,
            );
        let mut camera = CameraUniforms::zeroed();
        camera.view_proj = view.to_cols_array_2d();
        camera.cascade_view_proj =
            [light.to_cols_array_2d(); crate::render::constants::SHADOW_CASCADES];
        camera.ambient = [1., 1., 1., 1.];
        camera.key_color = [1., 1., 1., 1.];
        camera.fog_params = [1e6, 1e6, 0., 0.];
        Some(Self {
            gfx,
            stationary,
            coarse: small.clone(),
            small,
            view,
            camera,
            time: None,
        })
    }

    fn draw(
        &mut self,
        entities: &asterune_runtime::entities::Entities,
        particles: &ParticleBatcher,
        cached: bool,
    ) -> Vec<u8> {
        let gfx = &mut self.gfx;
        gfx.sun_shadows.cache.borrow_mut().enabled = cached;
        gfx.sync_entity_meshes(entities, self.time, |_, _| {
            vec![self.small.clone().into(), self.coarse.clone().into()]
        });
        gfx.write_frame_uniforms(&self.camera, &SkyUniforms::default());
        gfx.render(
            [&self.stationary].into_iter(),
            None,
            particles,
            &GuiRenderData::default(),
            Vec3::ZERO,
            self.view,
            effects::PostProcess::default(),
            None,
        )
        .unwrap();
        shadow_depth(gfx)
    }

    fn renders(&self) -> usize {
        self.gfx.sun_shadows.cache.borrow().renders
    }
}

fn cube_entity(
    size: f32,
) -> (
    asterune_runtime::entities::Entities,
    asterune_runtime::entities::storage::Entity,
) {
    use asterune_runtime::entities::{Entities, Mesh, MeshAsset, Transform};
    let mut entities = Entities::new();
    let asset = entities.meshes_mut().intern(MeshAsset::shape(
        asterune_runtime::instance::object::Shape::Block,
        Vec3::splat(size),
        [1.0; 3],
    ));
    let entity = entities.world_mut().spawn((
        Transform::at(Vec3::new(1.5, 0., -3.)),
        Mesh { asset, variant: 0 },
    ));
    (entities, entity)
}

#[test]
fn shadow_cache_clears_moved_entity_shadows() {
    use asterune_runtime::entities::Transform;
    let Some(mut scene) = RedrawnScene::new() else {
        eprintln!("skipping entity shadow cache check: no compatible GPU adapter");
        return;
    };
    let particles = ParticleBatcher::new(scene.small.clone());
    let (mut entities, entity) = cube_entity(1.0);
    scene.draw(&entities, &particles, true);
    let before = scene.draw(&entities, &particles, true);
    if scene.gfx.entity_meshes.is_none() {
        eprintln!("skipping entity shadow cache check: no entity mesh path");
        return;
    }
    let renders = scene.renders();
    for x in [1.0, 0.5, 0.0] {
        entities
            .world_mut()
            .set(entity, Transform::at(Vec3::new(x, 0., -3.)));
        scene.draw(&entities, &particles, true);
    }
    let cached = scene.draw(&entities, &particles, true);
    assert_eq!(
        scene.renders(),
        renders,
        "a moving entity reuses stationary depth"
    );
    assert_ne!(cached, before, "the entity casts a shadow");
    let fresh = scene.draw(&entities, &particles, false);
    assert!(
        cached == fresh,
        "the entity's old shadows stay in the cache"
    );
}

#[test]
fn shadow_cache_waits_for_entity_bounds() {
    use asterune_runtime::entities::Transform;
    let Some(mut scene) = RedrawnScene::new() else {
        eprintln!("skipping entity shadow bounds check: no compatible GPU adapter");
        return;
    };
    let particles = ParticleBatcher::new(scene.small.clone());
    let (mut entities, entity) = cube_entity(1.0);
    let mut show = |scene: &mut RedrawnScene, x: f32, still: bool, cached: bool| {
        entities
            .world_mut()
            .set(entity, Transform::at(Vec3::new(x, 0., -3.)));
        scene.stationary.static_shadow = still;
        scene.draw(&entities, &particles, cached)
    };
    for _ in 0..5 {
        show(&mut scene, 1.5, true, true);
    }
    show(&mut scene, 1.5, false, true);
    show(&mut scene, 0.0, false, true);
    show(&mut scene, 0.0, true, true);
    let kept = show(&mut scene, 2.5, true, true);
    let fresh = show(&mut scene, 2.5, true, false);
    assert!(kept == fresh, "the entity's old shadow is still in the map");
}

#[test]
fn distant_noncasters_preserve_shadow_cache() {
    use asterune_runtime::entities::{Entities, Mesh, MeshAsset, Transform};
    let Some(mut scene) = RedrawnScene::new() else {
        eprintln!("skipping far entity shadow cache check: no compatible GPU adapter");
        return;
    };
    let particles = ParticleBatcher::new(scene.small.clone());
    let mut entities = Entities::new();
    let mut cube = MeshAsset::shape(
        asterune_runtime::instance::object::Shape::Block,
        Vec3::ONE,
        [1.0; 3],
    );
    cube.shadow_distance = 1.0;
    let asset = entities.meshes_mut().intern(cube);
    let mut spawn = |at: Vec3| {
        entities
            .world_mut()
            .spawn((Transform::at(at), Mesh { asset, variant: 0 }))
    };
    let near = spawn(Vec3::new(0.6, 0., -1.2));
    for (x, z) in [(-3.5, -6.), (3.5, -6.), (-3.5, 1.), (3.5, 1.)] {
        spawn(Vec3::new(x, 0., z));
    }
    scene.draw(&entities, &particles, true);
    let before = scene.draw(&entities, &particles, true);
    if scene.gfx.entity_meshes.is_none() {
        eprintln!("skipping far entity shadow cache check: no entity mesh path");
        return;
    }
    let renders = scene.renders();
    assert!(
        renders > 0,
        "far casters keep the cascade from being cached"
    );
    entities
        .world_mut()
        .set(near, Transform::at(Vec3::new(-0.6, 0., -1.2)));
    let cached = scene.draw(&entities, &particles, true);
    assert_eq!(scene.renders(), renders);
    assert_ne!(cached, before, "the near entity casts a shadow");
    let fresh = scene.draw(&entities, &particles, false);
    assert!(cached == fresh, "the near entity's old shadow stays");
}

fn crowd(wind: Option<asterune_runtime::entities::Wind>) -> asterune_runtime::entities::Entities {
    use asterune_runtime::entities::{Entities, Mesh, MeshAsset, MeshPart, Transform};
    let mut entities = Entities::new();
    let asset = entities.meshes_mut().intern(match wind {
        None => MeshAsset::shape(
            asterune_runtime::instance::object::Shape::Block,
            Vec3::splat(0.2),
            [1.0; 3],
        ),
        Some(_) => MeshAsset::parts(vec![MeshPart {
            shape: asterune_runtime::instance::object::Shape::Block,
            size: Vec3::splat(0.2),
            color: [1.0; 3],
            offset: Vec3::Y,
            rotation: glam::Quat::IDENTITY,
            sways: true,
            geometry: None,
            material: None,
            worn: None,
        }]),
    });
    for index in 0..80 {
        let at = Vec3::new(
            (index % 10) as f32 * 0.35,
            0.,
            -5.5 + (index / 10) as f32 * 0.6,
        );
        let entity = entities
            .world_mut()
            .spawn((Transform::at(at), Mesh { asset, variant: 0 }));
        if let Some(wind) = wind {
            entities.world_mut().insert(entity, wind);
        }
    }
    entities
}

fn covered_by_cascade(depth: &[u8]) -> Vec<usize> {
    let layer = depth.len() / crate::render::constants::SHADOW_CASCADES;
    depth
        .chunks_exact(layer)
        .map(|layer| {
            let texels = layer.as_chunks::<4>().0;
            texels
                .iter()
                .filter(|t| f32::from_le_bytes(**t) < 1.0)
                .count()
        })
        .collect()
}

#[test]
fn crowd_shadows_survive_static_caster_change() {
    let Some(mut scene) = RedrawnScene::new() else {
        eprintln!("skipping crowd shadow check: no compatible GPU adapter");
        return;
    };
    let particles = ParticleBatcher::new(scene.small.clone());
    let entities = crowd(None);
    for _ in 0..8 {
        scene.draw(&entities, &particles, true);
    }
    if scene.gfx.entity_meshes.is_none() {
        eprintln!("skipping crowd shadow check: no entity mesh path");
        return;
    }
    scene
        .stationary
        .write_model(&scene.gfx, Mat4::from_translation(Vec3::new(-2., 0., -2.)));
    let changed = covered_by_cascade(&scene.draw(&entities, &particles, true));
    let fresh = covered_by_cascade(&scene.draw(&entities, &particles, false));
    for (cascade, (changed, fresh)) in changed.iter().zip(&fresh).enumerate() {
        assert!(
            changed.abs_diff(*fresh) < fresh / 20,
            "cascade {cascade} covers {changed} texels of {fresh}"
        );
    }
}

#[test]
fn swaying_crowd_shadows_follow_wind() {
    let Some(mut scene) = RedrawnScene::new() else {
        eprintln!("skipping swaying shadow check: no compatible GPU adapter");
        return;
    };
    let particles = ParticleBatcher::new(scene.small.clone());
    let entities = crowd(Some(asterune_runtime::entities::Wind {
        stiffness: 0.3,
        phase: 0.0,
    }));
    for frame in 0..8 {
        scene.time = Some(frame as f32 * 0.1);
        scene.draw(&entities, &particles, true);
    }
    if scene.gfx.entity_meshes.is_none() {
        eprintln!("skipping swaying shadow check: no entity mesh path");
        return;
    }
    scene.time = Some(0.9);
    let cached = scene.draw(&entities, &particles, true);
    let fresh = scene.draw(&entities, &particles, false);
    assert!(
        cached == fresh,
        "a cascade keeps shadows where the wind had them"
    );
}

#[test]
fn minified_cutouts_keep_partial_shadows() {
    let Some(mut scene) = RedrawnScene::new() else {
        return;
    };
    scene
        .stationary
        .set_geometry(&scene.gfx, scene.small.clone());
    let particles = ParticleBatcher::new(scene.small.clone());
    let entities = asterune_runtime::entities::Entities::new();
    let mut depth = |size: u32, alpha: u8, filter: u32| {
        let texels = [255, 255, 255, alpha].repeat((size * size) as usize);
        let view = scene.gfx.upload_texture(&texels, size);
        scene.stationary.set_surface_maps(
            &scene.gfx,
            Some(&view),
            None,
            None,
            None,
            SURFACE_APPEARANCE | (2 << 6) | (16384 << 8) | filter,
        );
        scene.stationary.rewrite(&scene.gfx);
        scene.draw(&entities, &particles, false)
    };
    let filter = crate::render::SURFACE_FILTER_CUTOUT;
    let empty = depth(1, 0, 0);
    let covered = |map: Vec<u8>| {
        map.as_chunks::<4>()
            .0
            .iter()
            .zip(empty.as_chunks::<4>().0)
            .filter(|(a, b)| a != b)
            .count()
    };
    let full = covered(depth(1, 255, 0));
    assert!(full > 500);
    assert_eq!(covered(depth(1, 64, filter)), 0);
    assert_eq!(covered(depth(1024, 64, 0)), 0);
    let partial = covered(depth(1024, 64, filter));
    assert!(
        (full / 10..full * 3 / 4).contains(&partial),
        "{partial} of {full}"
    );
}

#[test]
fn entity_shadow_fades_in_place() {
    use asterune_runtime::entities::{Entities, Mesh, MeshAsset, Transform};
    let Some(mut scene) = RedrawnScene::new() else {
        eprintln!("skipping entity shadow size check: no compatible GPU adapter");
        return;
    };
    let particles = ParticleBatcher::new(scene.small.clone());
    let at = Vec3::new(1.5, 0., -3.);
    let away = at.length() - 3f32.sqrt() / 2.;
    let mut depth = |share: f32| {
        let mut entities = Entities::new();
        let mut cube = MeshAsset::shape(
            asterune_runtime::instance::object::Shape::Block,
            Vec3::ONE,
            [1.0; 3],
        );
        cube.shadow_distance = away / share;
        let asset = entities.meshes_mut().intern(cube);
        entities
            .world_mut()
            .spawn((Transform::at(at), Mesh { asset, variant: 0 }));
        scene.draw(&entities, &particles, false)
    };
    let none = depth(1.1);
    let full = depth(0.5);
    let half = depth(0.85);
    if scene.gfx.entity_meshes.is_none() {
        eprintln!("skipping entity shadow check: no entity mesh path");
        return;
    }
    let mut covered = 0;
    let mut kept = 0;
    for ((off, on), fading) in none
        .as_chunks::<4>()
        .0
        .iter()
        .zip(full.as_chunks::<4>().0)
        .zip(half.as_chunks::<4>().0)
    {
        assert!(fading == off || fading == on, "caster moved during fade");
        covered += usize::from(off != on);
        kept += usize::from(fading != off);
    }
    assert!(covered > 500);
    assert!(
        (0.45..0.55).contains(&(kept as f32 / covered as f32)),
        "{kept} of {covered}"
    );
}

fn shown_level(
    finest: [Option<f32>; 3],
    across: f32,
    distances: &[f32],
) -> Option<Vec<Option<usize>>> {
    let mut scene = RedrawnScene::new()?;
    let (entities, _) = cube_entity(1.0);
    let particles = ParticleBatcher::new(scene.small.clone());
    let gfx = &mut scene.gfx;
    gfx.set_offscreen_readback(true);
    let levels: Vec<_> = (0..3)
        .map(|channel| {
            let (mut vertices, indices) = mesh::cuboid(Vec3::ONE);
            for vertex in &mut vertices {
                vertex.color = [0, 0, 0, u16::MAX];
                vertex.color[channel] = u16::MAX;
            }
            crate::render::EntityLevel {
                geometry: Geometry::new(gfx, &vertices, &indices),
                finest: finest[channel],
            }
        })
        .collect();
    gfx.sync_entity_meshes(&entities, None, |_, _| levels.clone());
    gfx.entity_meshes.as_ref()?;
    scene.camera.local_meta[3] = 4.0;
    let mut shown = |distance: f32| {
        let eye = Vec3::new(1.5, 0., -3. + distance);
        let view = perspective_reverse_z(across, 1., 0.1, 200.) * Mat4::from_translation(-eye);
        scene.camera.camera_pos = eye.extend(512.).to_array();
        scene.camera.view_proj = view.to_cols_array_2d();
        gfx.write_frame_uniforms(&scene.camera, &SkyUniforms::default());
        let picture = gfx
            .render(
                [&scene.stationary].into_iter(),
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
        let middle = &picture[(16 * 32 + 16) * 4..][..3];
        let lit: Vec<usize> = (0..3).filter(|&channel| middle[channel] > 128).collect();
        (lit.len() == 1).then(|| lit[0])
    };
    Some(distances.iter().map(|&distance| shown(distance)).collect())
}

#[test]
fn entity_levels_follow_distance() {
    let Some(shown) = shown_level([None; 3], 0.02, &[20.0, 50.0, 90.0]) else {
        return;
    };
    assert_eq!(shown, [Some(0), Some(1), Some(2)]);
}

#[test]
fn fine_entity_levels_follow_pixel_size() {
    let finest = [None, Some(0.2), Some(0.4)];
    let Some(wide) = shown_level(finest, 0.25, &[10.0, 25.0, 50.0]) else {
        return;
    };
    assert_eq!(wide, [Some(0), Some(1), Some(2)]);
    let narrow = shown_level(finest, 0.125, &[25.0, 50.0, 100.0]).unwrap();
    assert_eq!(narrow, [Some(0), Some(1), Some(2)]);
}

#[test]
fn entity_lod_blends_colour_and_shadow() {
    use crate::render::orthographic_reverse_z;
    let Some(mut scene) = RedrawnScene::new() else {
        return;
    };
    let (entities, _) = cube_entity(1.0);
    let particles = ParticleBatcher::new(scene.small.clone());
    let gfx = &mut scene.gfx;
    gfx.set_offscreen_readback(true);
    let (mut vertices, indices) = mesh::cuboid(Vec3::new(0.5, 1.0, 1.0));
    for vertex in &mut vertices {
        vertex.color = [0, 0, u16::MAX, u16::MAX];
    }
    let thin = Geometry::new(gfx, &vertices, &indices);
    gfx.sync_entity_meshes(&entities, None, |_, _| {
        vec![scene.small.clone().into(), thin.clone().into()]
    });
    if gfx.entity_meshes.is_none() {
        return;
    }
    scene.camera.local_meta[3] = 4.0;
    let mut shot = |distance: f32| {
        let eye = Vec3::new(1.5, 0., -3. + distance);
        let view =
            orthographic_reverse_z(-0.6, 0.6, -0.6, 0.6, 0.1, 100.) * Mat4::from_translation(-eye);
        scene.camera.camera_pos = eye.extend(512.).to_array();
        scene.camera.view_proj = view.to_cols_array_2d();
        gfx.write_frame_uniforms(&scene.camera, &SkyUniforms::default());
        let colour = gfx
            .render(
                [&scene.stationary].into_iter(),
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
        (colour, shadow_depth(gfx))
    };
    let near = shot(24.);
    let middle = shot(35.5);
    let far = shot(48.);
    let check = |full: &[u8], half: &[u8], coarse: &[u8]| {
        let mut changed = 0;
        let mut switched = 0;
        for ((a, b), c) in full
            .as_chunks::<4>()
            .0
            .iter()
            .zip(half.as_chunks::<4>().0)
            .zip(coarse.as_chunks::<4>().0)
        {
            if a != c {
                changed += 1;
                switched += usize::from(b == c);
            }
        }
        assert!(changed > 200);
        let share = switched as f32 / changed as f32;
        assert!((0.4..0.6).contains(&share), "{switched} of {changed}");
    };
    check(&near.0, &middle.0, &far.0);
    check(&near.1, &middle.1, &far.1);
}

fn worn_by_first(gfx: &Gfx, texel: [u8; 4], flags: u32, key: u64) -> crate::render::EntityWorn {
    let picture = image::RgbaImage::from_pixel(1, 1, image::Rgba(texel));
    let view = crate::render::upload_mip_chain(&gfx.device, &gfx.queue, &[picture], true, "worn");
    crate::render::EntityWorn {
        handle: 0,
        part: 0,
        maps: std::rc::Rc::new(SurfaceBinding {
            color: Some(std::rc::Rc::new(view)),
            normal: None,
            surface: None,
            emissive: None,
            flags,
            key,
        }),
        material_slot: 0,
        color: [1.0; 3],
    }
}

#[test]
fn entity_texture_respects_cutout() {
    use crate::render::{EntityWorn, SURFACE_APPEARANCE};
    let Some(mut scene) = RedrawnScene::new() else {
        eprintln!("skipping dressed entity check: no compatible GPU adapter");
        return;
    };
    scene.gfx.set_offscreen_readback(true);
    scene.camera.local_meta[3] = 4.0;
    let (entities, _) = cube_entity(1.0);
    let particles = ParticleBatcher::new(scene.small.clone());
    let half = (0.5f32 * 32767.0).round() as u32;
    let cutout = SURFACE_APPEARANCE | (2 << 6) | (half << 8);
    let shot = |scene: &mut RedrawnScene, worn: &[EntityWorn]| {
        let eye = Vec3::new(1.5, 0., 0.);
        let view = perspective_reverse_z(0.2, 1., 0.1, 100.) * Mat4::from_translation(-eye);
        let gfx = &mut scene.gfx;
        gfx.sync_entity_meshes(&entities, None, |_, _| vec![scene.small.clone().into()]);
        gfx.dress_entity_meshes(worn);
        scene.camera.camera_pos = eye.extend(512.).to_array();
        scene.camera.view_proj = view.to_cols_array_2d();
        gfx.write_frame_uniforms(&scene.camera, &SkyUniforms::default());
        let picture = gfx
            .render(
                [&scene.stationary].into_iter(),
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
        let middle: [u8; 3] = picture[(16 * 32 + 16) * 4..][..3].try_into().unwrap();
        (
            middle.map(|channel| channel > 128),
            covered_by_cascade(&shadow_depth(gfx))[0],
        )
    };
    let (bare, shaded) = shot(&mut scene, &[]);
    if scene.gfx.entity_meshes.is_none() {
        return;
    }
    assert_eq!(bare, [true; 3]);
    let green = worn_by_first(&scene.gfx, [0, 255, 0, 255], cutout, 1);
    assert_eq!(shot(&mut scene, &[green]), ([false, true, false], shaded));
    let clear = worn_by_first(&scene.gfx, [0, 255, 0, 0], cutout, 2);
    let (seen, casts) = shot(&mut scene, &[clear]);
    assert_ne!(seen, [false, true, false]);
    assert!(
        casts < shaded,
        "{casts} of {shaded} texels: a cutout casts no shadow"
    );
    shot(&mut scene, &[]);
    assert_eq!(shot(&mut scene, &[]), (bare, shaded), "undressed again");
}

#[test]
fn entity_cards_use_material_maps() {
    use asterune_runtime::entities::{Entities, Mesh, MeshAsset, Transform};
    let Some(mut scene) = RedrawnScene::new() else {
        eprintln!("skipping entity card check: no compatible GPU adapter");
        return;
    };
    scene.gfx.set_offscreen_readback(true);
    scene.camera.local_meta[3] = 4.0;
    let mut cube = MeshAsset::shape(
        asterune_runtime::instance::object::Shape::Block,
        Vec3::ONE,
        [1.0; 3],
    );
    cube.impostor_distance = 10.0;
    let mut entities = Entities::new();
    let asset = entities.meshes_mut().intern(cube);
    entities.world_mut().spawn((
        Transform::at(Vec3::new(1.5, 0., -40.)),
        Mesh { asset, variant: 0 },
    ));
    let particles = ParticleBatcher::new(scene.small.clone());
    let opaque = crate::render::SURFACE_APPEARANCE;
    let green = worn_by_first(&scene.gfx, [0, 255, 0, 255], opaque, 1);
    let red = worn_by_first(&scene.gfx, [255, 0, 0, 255], opaque, 2);
    let eye = Vec3::new(1.5, 0., 0.);
    let view = perspective_reverse_z(0.01, 1., 0.1, 100.) * Mat4::from_translation(-eye);
    for (worn, colour) in [
        (&[][..], [true; 3]),
        (&[green][..], [false, true, false]),
        (&[red][..], [true, false, false]),
        (&[][..], [true; 3]),
    ] {
        let gfx = &mut scene.gfx;
        gfx.sync_entity_meshes(&entities, None, |_, _| vec![scene.small.clone().into()]);
        gfx.dress_entity_meshes(worn);
        if gfx.entity_meshes.is_none() {
            return;
        }
        scene.camera.camera_pos = eye.extend(512.).to_array();
        scene.camera.view_proj = view.to_cols_array_2d();
        gfx.write_frame_uniforms(&scene.camera, &SkyUniforms::default());
        let picture = gfx
            .render(
                [&scene.stationary].into_iter(),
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
        let middle: [u8; 3] = picture[(16 * 32 + 16) * 4..][..3].try_into().unwrap();
        assert_eq!(middle.map(|channel| channel > 128), colour, "{middle:?}");
    }
}

#[test]
fn entity_card_picks_up_late_material_update() {
    use crate::render::SurfaceAppearanceDescription;
    use asterune_core_types::materials::MaterialChannels;
    use asterune_runtime::entities::{Entities, Mesh, MeshAsset, Transform};
    let Some(mut scene) = RedrawnScene::new() else {
        eprintln!("skipping entity card row check: no compatible GPU adapter");
        return;
    };
    scene.gfx.set_offscreen_readback(true);
    scene.camera.local_meta[3] = 4.0;
    let mut cube = MeshAsset::shape(
        asterune_runtime::instance::object::Shape::Block,
        Vec3::ONE,
        [1.0; 3],
    );
    cube.impostor_distance = 10.0;
    let mut entities = Entities::new();
    let asset = entities.meshes_mut().intern(cube);
    entities.world_mut().spawn((
        Transform::at(Vec3::new(1.5, 0., -40.)),
        Mesh { asset, variant: 0 },
    ));
    let particles = ParticleBatcher::new(scene.small.clone());
    let eye = Vec3::new(1.5, 0., 0.);
    let view = perspective_reverse_z(0.01, 1., 0.1, 100.) * Mat4::from_translation(-eye);
    for (key, color) in [(1, [1.0, 0.0, 0.0]), (2, [0.0, 0.0, 1.0])] {
        let surface = SurfaceAppearanceDescription {
            part: 0,
            color,
            roughness: 1.0,
            metalness: 0.0,
            channels: MaterialChannels::default(),
            variant: None,
        };
        let mut worn = worn_by_first(&scene.gfx, [255; 4], crate::render::SURFACE_APPEARANCE, key);
        worn.material_slot = crate::render::surface_appearance_slot(&surface);
        let gfx = &mut scene.gfx;
        gfx.sync_entity_meshes(&entities, None, |_, _| vec![scene.small.clone().into()]);
        gfx.dress_entity_meshes(&[worn]);
        if gfx.entity_meshes.is_none() {
            return;
        }
        gfx.set_material_variants(Vec::new(), vec![surface]);
        scene.camera.camera_pos = eye.extend(512.).to_array();
        scene.camera.view_proj = view.to_cols_array_2d();
        gfx.write_frame_uniforms(&scene.camera, &SkyUniforms::default());
        let picture = gfx
            .render(
                [&scene.stationary].into_iter(),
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
        let middle: [u8; 3] = picture[(16 * 32 + 16) * 4..][..3].try_into().unwrap();
        let shown = middle.map(|channel| f32::from(u8::from(channel > 128)));
        assert_eq!(shown, color, "{middle:?}");
    }
}

#[test]
fn entity_crowd_casts_into_every_map() {
    use asterune_runtime::entities::{Entities, Mesh, MeshAsset, Transform};
    let Some(mut scene) = RedrawnScene::new() else {
        eprintln!("skipping entity crowd check: no compatible GPU adapter");
        return;
    };
    let particles = ParticleBatcher::new(scene.small.clone());
    let none = scene.draw(&Entities::new(), &particles, false);
    let mut entities = Entities::new();
    let asset = entities.meshes_mut().intern(MeshAsset::shape(
        asterune_runtime::instance::object::Shape::Block,
        Vec3::splat(1.0),
        [1.0; 3],
    ));
    for i in 0..4000 {
        let at = Vec3::new(
            (i % 80) as f32 * 0.1 - 4.0,
            0.0,
            (i / 80) as f32 * 0.16 - 7.0,
        );
        let mesh = Mesh { asset, variant: 0 };
        entities.world_mut().spawn((Transform::at(at), mesh));
    }
    let crowd = scene.draw(&entities, &particles, false);
    if scene.gfx.entity_meshes.is_none() {
        eprintln!("skipping entity crowd check: no entity mesh path");
        return;
    }
    let layer = none.len() / crate::render::constants::SHADOW_CASCADES;
    let covered: Vec<usize> = crowd
        .chunks(layer)
        .zip(none.chunks(layer))
        .map(|(crowd, none)| crowd.iter().zip(none).filter(|(a, b)| a != b).count())
        .collect();
    assert!(covered[0] > 1000);
    assert!(covered.iter().all(|c| *c == covered[0]), "{covered:?}");
}

#[test]
fn entity_casts_only_into_relevant_shadow_maps() {
    use asterune_runtime::entities::Transform;
    let Some(mut scene) = RedrawnScene::new() else {
        eprintln!("skipping entity cascade check: no compatible GPU adapter");
        return;
    };
    let down = |half: f32| {
        glam::camera::rh::proj::directx::orthographic(-half, half, -half, half, 0.1, 40.)
            * glam::camera::rh::view::look_at_mat4(Vec3::Y * 20., Vec3::ZERO, Vec3::Z)
    };
    let mut maps =
        [crate::render::uniforms::far_cascade_off(); crate::render::constants::SHADOW_CASCADES];
    (maps[1], maps[2]) = (down(4.), down(16.));
    scene.camera.cascade_view_proj = maps.map(|map| map.to_cols_array_2d());
    let particles = ParticleBatcher::new(scene.small.clone());
    let mut cast = |size: f32, x: f32| {
        let (mut entities, entity) = cube_entity(size);
        let mut depth = |x: f32| {
            let at = Transform::at(Vec3::new(x, 0., 0.));
            entities.world_mut().set(entity, at);
            scene.draw(&entities, &particles, false)
        };
        let (none, some) = (depth(1000.), depth(x));
        let layer = none.len() / crate::render::constants::SHADOW_CASCADES;
        scene.gfx.entity_meshes.as_ref()?;
        Some([1, 2].map(|map| none[map * layer..][..layer] != some[map * layer..][..layer]))
    };
    let Some(near) = cast(0.15, 0.) else {
        eprintln!("skipping entity cascade check: no entity mesh path");
        return;
    };
    assert_eq!(near, [true, false], "read from the near map alone");
    assert_eq!(cast(0.15, 3.6), Some([true, true]), "where the maps meet");
    assert_eq!(cast(0.15, 9.), Some([false, true]), "past the near map");
    assert_eq!(cast(2.5, 0.), Some([true, true]), "large: fog reads both");
}

#[test]
fn near_entity_shadow_uses_full_geometry() {
    let depth = |thin_from_afar: bool| {
        let mut scene = RedrawnScene::new()?;
        if thin_from_afar {
            let (vertices, indices) = mesh::cuboid(Vec3::new(0.2, 1., 0.2));
            scene.coarse = Geometry::new(&scene.gfx, &vertices, &indices);
        }
        let particles = ParticleBatcher::new(scene.small.clone());
        let (entities, _) = cube_entity(1.0);
        let depth = scene.draw(&entities, &particles, false);
        scene.gfx.entity_meshes.is_some().then_some(depth)
    };
    let (Some(alike), Some(thin)) = (depth(false), depth(true)) else {
        eprintln!("skipping entity shadow level check: no entity mesh path");
        return;
    };
    assert!(alike == thin, "the coarse level casts the shadow up close");
}

#[cfg(feature = "particles")]
#[test]
fn shadow_cache_clears_moved_mesh_particle_shadows() {
    let Some(mut scene) = RedrawnScene::new() else {
        eprintln!("skipping mesh particle shadow cache check: no compatible GPU adapter");
        return;
    };
    let entities = asterune_runtime::entities::Entities::new();
    let mut particles = ParticleBatcher::new(scene.small.clone());
    particles.insert_mesh(7, std::rc::Rc::clone(&scene.small));
    let mut frame = |scene: &mut RedrawnScene, x: f32, cached: bool| {
        particles.begin();
        particles.push_mesh(
            0,
            7,
            true,
            crate::render::StaticInstance::mesh_particle(
                Mat4::from_translation(Vec3::new(x, 0., -3.)),
                [1.0; 4],
            ),
        );
        particles.upload(&scene.gfx);
        scene.draw(&entities, &particles, cached)
    };
    frame(&mut scene, 1.5, true);
    let before = frame(&mut scene, 1.5, true);
    let renders = scene.renders();
    for x in [1.0, 0.5] {
        frame(&mut scene, x, true);
    }
    let cached = frame(&mut scene, 0.0, true);
    assert_eq!(
        scene.renders(),
        renders,
        "moving particles reuse stationary depth"
    );
    assert_ne!(cached, before, "the particle casts a shadow");
    let fresh = frame(&mut scene, 0.0, false);
    assert!(
        cached == fresh,
        "the particle's old shadows stay in the cache"
    );
}

#[test]
fn shadow_cache_skips_restoring_most_of_cascade() {
    use asterune_runtime::entities::Transform;
    let Some(mut scene) = RedrawnScene::new() else {
        eprintln!("skipping wide entity shadow cache check: no compatible GPU adapter");
        return;
    };
    let particles = ParticleBatcher::new(scene.small.clone());
    let (mut entities, entity) = cube_entity(5.0);
    scene.draw(&entities, &particles, true);
    scene.draw(&entities, &particles, true);
    if scene.gfx.entity_meshes.is_none() {
        eprintln!("skipping wide entity shadow cache check: no entity mesh path");
        return;
    }
    let renders = scene.renders();
    let mut cached = Vec::new();
    for x in [1.0, 0.0, -1.0] {
        entities
            .world_mut()
            .set(entity, Transform::at(Vec3::new(x, 0., -3.)));
        cached = scene.draw(&entities, &particles, true);
    }
    assert_eq!(
        scene.renders(),
        renders,
        "the cascade is drawn whole, not cached"
    );
    assert_eq!(
        scene.gfx.sun_shadows.cache.borrow().bytes(),
        0,
        "no backup of most of a cascade"
    );
    let fresh = scene.draw(&entities, &particles, false);
    assert!(cached == fresh, "the drawn cascade matches a fresh one");
}

#[test]
fn dense_foliage_restores_entire_shadow_cascade() {
    use asterune_runtime::entities::Transform;
    let Some(mut scene) = RedrawnScene::new() else {
        eprintln!("skipping leafy shadow cache check: no compatible GPU adapter");
        return;
    };
    let (vertices, indices) = mesh::cuboid(Vec3::ONE);
    let indices: Vec<_> = (0..20_000).flat_map(|_| indices.iter().copied()).collect();
    let leaves = Geometry::new(&scene.gfx, &vertices, &indices);
    scene.stationary.set_geometry(&scene.gfx, leaves);
    scene.stationary.set_surface_maps(
        &scene.gfx,
        None,
        None,
        None,
        None,
        SURFACE_APPEARANCE | (2 << 6) | (16384 << 8),
    );
    scene.stationary.rewrite(&scene.gfx);
    let particles = ParticleBatcher::new(scene.small.clone());
    let (mut entities, entity) = cube_entity(5.0);
    scene.draw(&entities, &particles, true);
    scene.draw(&entities, &particles, true);
    if scene.gfx.entity_meshes.is_none() {
        eprintln!("skipping leafy shadow cache check: no entity mesh path");
        return;
    }
    let renders = scene.renders();
    assert!(renders > 0);
    let mut cached = Vec::new();
    for x in [1.0, 4.0, 3.0] {
        entities
            .world_mut()
            .set(entity, Transform::at(Vec3::new(x, 0., -3.)));
        cached = scene.draw(&entities, &particles, true);
    }
    assert_eq!(scene.renders(), renders, "the leaves are not drawn again");
    let fresh = scene.draw(&entities, &particles, false);
    assert!(cached == fresh, "the entity's old shadows stay");
}
