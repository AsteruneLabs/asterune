use super::*;
use crate::render::{
    CameraUniforms, GuiRenderData, ParticleBatcher, SURFACE_APPEARANCE, SURFACE_NORMAL,
    SURFACE_ROUGHNESS, SkyUniforms, SurfaceBinding, effects,
};
use bytemuck::Zeroable;

#[cfg(feature = "render-shadows")]
#[test]
fn sun_batch_invalidates_on_member_or_arena_change() {
    let Ok(gfx) = Gfx::new_offscreen(16, 16) else {
        return;
    };
    let mut batch = MultiDrawMeshes::new(true);
    let cast = DrawnAs::Cast(0.1);
    batch.prepare_sun(&gfx, &[], &[], 1, cast);
    batch.prepare_sun(&gfx, &[], &[], 1, cast);
    assert_eq!(batch.prepare_calls, 1, "the same members");
    batch.prepare_sun(&gfx, &[], &[], 2, cast);
    assert_eq!(batch.prepare_calls, 2, "other members");
    gfx.geometry_arena.borrow_mut().generation += 1;
    batch.prepare_sun(&gfx, &[], &[], 2, cast);
    assert_eq!(batch.prepare_calls, 3, "reclaimed arena");
    batch.enabled = false;
    batch.prepare_sun(&gfx, &[], &[], 2, cast);
    assert_eq!(batch.prepare_calls, 4, "disabled acceleration");
}

#[test]
fn arena_deduplicates_shared_lod_vertices() {
    let Ok(gfx) = Gfx::new_offscreen(16, 16) else {
        return;
    };
    let (vertices, indices) = crate::mesh::cuboid(glam::Vec3::ONE);
    let full = Geometry::new(&gfx, &vertices, &indices);
    let made = vec![indices[..18].to_vec()];
    let lods = crate::render::MeshLods::upload(&gfx, full, &vertices, &made.into());
    let other = Geometry::new(&gfx, &vertices, &indices);
    let mesh = |geometry: &Rc<Geometry>| {
        GpuMesh::new(
            &gfx,
            Rc::clone(geometry),
            None,
            [1.0; 4],
            [1.0; 2],
            false,
            0,
        )
    };
    let meshes = [lods.level(0), lods.level(1), &other].map(mesh);
    let mut arena = GeometryArena::default();
    assert!(arena.ensure(&gfx, &meshes.each_ref(), DrawnAs::Seen));
    let [full, coarse, other] = meshes.each_ref().map(|mesh| arena.region(&mesh.geometry));
    assert_eq!(full.0, coarse.0);
    assert_ne!(full.1, coarse.1);
    assert_eq!(other.0.abs_diff(full.0) as usize, vertices.len());
}

#[test]
fn batched_meshes_make_bind_groups_lazily() {
    let Ok(mut gfx) = Gfx::new_offscreen(96, 64) else {
        return;
    };
    if !gfx
        .device
        .features()
        .contains(wgpu::Features::INDIRECT_FIRST_INSTANCE)
    {
        return;
    }
    gfx.world_variants.build_synchronously();
    gfx.set_temporal_accumulation(false);
    gfx.set_offscreen_readback(true);
    gfx.dynamic_opaque.enabled = false;
    gfx.still_meshes.borrow_mut().refuse();
    let (vertices, indices) = crate::mesh::cuboid(glam::Vec3::splat(0.28));
    let particles = ParticleBatcher::new(Geometry::new(&gfx, &vertices, &indices));
    let geometry = Geometry::new(&gfx, &vertices, &indices);
    let parts = |gfx: &Gfx, eager: bool| -> Vec<GpuMesh> {
        (0..160)
            .map(|i| {
                let mut mesh = GpuMesh::new(
                    gfx,
                    Rc::clone(&geometry),
                    None,
                    [0.3 + (i % 7) as f32 * 0.1, 0.8, 0.5, 1.0],
                    [1.0; 2],
                    false,
                    0,
                );
                if eager {
                    mesh.rebind(gfx);
                }
                mesh.static_shadow = true;
                mesh.write_model(
                    gfx,
                    glam::Mat4::from_translation(glam::Vec3::new(
                        (i % 16) as f32 * 0.3 - 2.2,
                        (i / 16) as f32 * 0.3 - 1.4,
                        -6.0,
                    )),
                );
                mesh
            })
            .collect()
    };
    let projection = crate::render::perspective_reverse_z(1.0, 96.0 / 64.0, 0.1, 100.0);
    let mut camera = CameraUniforms::zeroed();
    camera.view_proj = projection.to_cols_array_2d();
    camera.projection = [0.1 / 99.9, 10.0 / 99.9, 1.0, 0.0];
    camera.ambient = [1.0, 1.0, 1.0, 0.0];
    camera.indoor_ambient = camera.ambient;
    camera.key_color = [0.0, 0.0, 0.0, 1.0];
    camera.fog_params = [1e6, 1e6, 0.0, 0.0];
    let draw = |gfx: &mut Gfx, meshes: &[GpuMesh], accelerated: bool| {
        gfx.opaque_multi.borrow_mut().enabled = accelerated;
        gfx.write_frame_uniforms(&camera, &SkyUniforms::default());
        gfx.render(
            meshes.iter(),
            None,
            &particles,
            &GuiRenderData::default(),
            glam::Vec3::ZERO,
            projection,
            effects::PostProcess::default(),
            None,
        )
        .unwrap()
        .unwrap()
    };
    let eager = parts(&gfx, true);
    let reference = draw(&mut gfx, &eager, false);

    let batched = parts(&gfx, false);
    let mut picture = draw(&mut gfx, &batched, true);
    for _ in 0..STEADY_FRAMES {
        picture = draw(&mut gfx, &batched, true);
    }
    assert!(gfx.opaque_multi.borrow().active());
    assert_eq!(picture, reference, "batched as drawn one by one");
    let bound = batched.iter().filter(|mesh| mesh.bound()).count();
    assert!(bound <= 2, "{bound} of 160 batched parts made a bind group");

    let single = parts(&gfx, false);
    assert_eq!(
        draw(&mut gfx, &single, false),
        reference,
        "a group made on first draw binds what one made up front does"
    );
    assert!(single.iter().all(GpuMesh::bound));
}

#[test]
fn heterogeneous_batch_matches_individual_draws_after_edits() {
    let Ok(mut gfx) = Gfx::new_offscreen(128, 96) else {
        return;
    };
    if !gfx
        .device
        .features()
        .contains(wgpu::Features::INDIRECT_FIRST_INSTANCE)
    {
        return;
    }
    gfx.world_variants.build_synchronously();
    gfx.set_temporal_accumulation(false);
    gfx.set_offscreen_readback(true);
    gfx.dynamic_opaque.enabled = false;
    gfx.still_meshes.borrow_mut().refuse();
    let (vertices, indices) = crate::mesh::cuboid(glam::Vec3::splat(0.28));
    let particles = ParticleBatcher::new(Geometry::new(&gfx, &vertices, &indices));
    let flags = SURFACE_APPEARANCE | SURFACE_NORMAL | SURFACE_ROUGHNESS | (2 << 6) | (16384 << 8);
    let normal = Rc::new(gfx.upload_texture(&[140, 120, 250, 255], 1));
    let surface = Rc::new(gfx.upload_texture(&[255, 100, 20, 255], 1));
    let maps: Vec<_> = [[255, 80, 20], [20, 80, 255], [20, 255, 80]]
        .into_iter()
        .map(|rgb| {
            let pixels: Vec<_> = [0, 255, 255, 0]
                .into_iter()
                .flat_map(|a| [rgb[0], rgb[1], rgb[2], a])
                .collect();
            Rc::new(SurfaceBinding {
                color: Some(Rc::new(gfx.upload_texture(&pixels, 2))),
                normal: Some(normal.clone()),
                surface: Some(surface.clone()),
                emissive: None,
                flags,
                key: rgb[0] as u64,
            })
        })
        .collect();
    let mut meshes: Vec<_> = (0..160)
        .map(|i| {
            let geometry = Geometry::new(&gfx, &vertices, &indices);
            let mut mesh = GpuMesh::new(
                &gfx,
                geometry,
                None,
                [0.5 + (i % 5) as f32 * 0.1, 1.0, 1.0, 1.0],
                [1.0 + (i % 3) as f32 * 0.2; 2],
                false,
                0,
            );
            let maps = &maps[i % maps.len()];
            mesh.set_surface_maps(
                &gfx,
                maps.color.as_deref(),
                maps.normal.as_deref(),
                maps.surface.as_deref(),
                None,
                flags,
            );
            mesh.surface_residency = Some(maps.clone());
            mesh.static_shadow = true;
            mesh.write_model(
                &gfx,
                glam::Mat4::from_translation(glam::Vec3::new(
                    (i % 16) as f32 * 0.4 - 3.0,
                    (i / 16) as f32 * 0.4 - 1.8,
                    -6.0,
                )),
            );
            mesh
        })
        .collect();
    let projection = crate::render::perspective_reverse_z(1.0, 128.0 / 96.0, 0.1, 100.0);
    let mut camera = CameraUniforms::zeroed();
    camera.view_proj = projection.to_cols_array_2d();
    camera.projection = [0.1 / 99.9, 10.0 / 99.9, 1.0, 0.0];
    camera.ambient = [1.0, 1.0, 1.0, 0.0];
    camera.indoor_ambient = camera.ambient;
    camera.key_color = [0.0, 0.0, 0.0, 1.0];
    camera.fog_params = [1e6, 1e6, 0.0, 0.0];
    let draw = |gfx: &mut Gfx, meshes: &[GpuMesh], accelerated: bool| {
        gfx.opaque_multi.borrow_mut().enabled = accelerated;
        gfx.write_frame_uniforms(&camera, &SkyUniforms::default());
        gfx.render(
            meshes.iter(),
            None,
            &particles,
            &GuiRenderData::default(),
            glam::Vec3::ZERO,
            projection,
            effects::PostProcess::default(),
            None,
        )
        .unwrap()
        .unwrap()
    };
    for depth in [false, true] {
        gfx.set_screen_space(depth);
        let reference = draw(&mut gfx, &meshes, false);
        let accelerated = draw(&mut gfx, &meshes, true);
        assert!(gfx.opaque_multi.borrow().active());
        assert_eq!(
            reference, accelerated,
            "maps, normal transforms, UVs and cutout depth must match"
        );
        assert_eq!(accelerated, draw(&mut gfx, &meshes, true));
    }
    meshes[7].geometry = Geometry::new(&gfx, &vertices.repeat(200), &indices);
    meshes[7].write_model(
        &gfx,
        glam::Mat4::from_translation(glam::Vec3::new(0.0, 0.0, -5.0)),
    );
    meshes[7].static_shadow = false;
    assert_eq!(
        draw(&mut gfx, &meshes, false),
        draw(&mut gfx, &meshes, true)
    );
    meshes[7].static_shadow = true;
    assert_eq!(
        draw(&mut gfx, &meshes, false),
        draw(&mut gfx, &meshes, true)
    );
    meshes[2].set_hidden(true, false);
    meshes[3].geometry = Geometry::new(&gfx, &vertices, &indices[..18]);
    assert_eq!(
        draw(&mut gfx, &meshes, false),
        draw(&mut gfx, &meshes, true)
    );
    let changed = &maps[2];
    meshes[4].set_surface_maps(
        &gfx,
        changed.color.as_deref(),
        changed.normal.as_deref(),
        changed.surface.as_deref(),
        None,
        flags,
    );
    meshes[4].surface_residency = Some(changed.clone());
    meshes[4].rewrite(&gfx);
    assert_eq!(
        draw(&mut gfx, &meshes, false),
        draw(&mut gfx, &meshes, true)
    );
    draw(&mut gfx, &meshes, true);
    let patches = gfx.opaque_multi.borrow().patches;
    meshes[9].write_model(
        &gfx,
        glam::Mat4::from_translation(glam::Vec3::new(0.3, 0.2, -5.5)),
    );
    meshes[11].set_color([0.2, 0.9, 0.3, 1.0]);
    meshes[11].rewrite(&gfx);
    let patched = draw(&mut gfx, &meshes, true);
    assert_eq!(
        gfx.opaque_multi.borrow().patches,
        patches + 1,
        "the two instances were rewritten in place"
    );
    assert_eq!(patched, draw(&mut gfx, &meshes, false));
    draw(&mut gfx, &meshes, true);
    let overlays = gfx.opaque_multi.borrow().overlays;
    let departed = meshes.remove(20);
    let departed_id = departed.id;
    drop(departed);
    drop(meshes.drain(40..70).collect::<Vec<_>>());
    let mut joined = GpuMesh::new(
        &gfx,
        Rc::clone(&meshes[0].geometry),
        None,
        [0.9, 0.4, 0.2, 1.0],
        [1.0; 2],
        false,
        0,
    );
    joined.static_shadow = true;
    joined.write_model(
        &gfx,
        glam::Mat4::from_translation(glam::Vec3::new(0.1, -0.1, -4.5)),
    );
    let joined_id = joined.id;
    meshes.push(joined);
    let overlaid = draw(&mut gfx, &meshes, true);
    assert_eq!(gfx.opaque_multi.borrow().overlays, overlays + 1);
    assert!(!gfx.opaque_multi.borrow().batched.contains(&departed_id));
    assert!(!gfx.opaque_multi.borrow().batched.contains(&joined_id));
    for _ in 0..super::STEADY_FRAMES + 2 {
        assert_eq!(draw(&mut gfx, &meshes, true), overlaid);
    }
    assert!(
        gfx.opaque_multi.borrow().batched.contains(&joined_id),
        "a settled change is built into the batch"
    );
    assert!(!gfx.opaque_multi.borrow().overlaid);
    assert_eq!(overlaid, draw(&mut gfx, &meshes, false));
    drop(meshes);
    gfx.opaque_bundles = Default::default();
    gfx.prepass_bundles = Default::default();
    gfx.geometry_arena.borrow_mut().collect();
    assert!(
        gfx.geometry_arena.borrow().regions.is_empty(),
        "a departed scene must release its packed geometry"
    );
    assert!(gfx.geometry_arena.borrow().vertices.is_none());
}

#[test]
fn batched_glow_matches_individual_draws() {
    let Ok(mut gfx) = Gfx::new_offscreen(128, 96) else {
        return;
    };
    if !gfx
        .device
        .features()
        .contains(wgpu::Features::INDIRECT_FIRST_INSTANCE)
    {
        return;
    }
    gfx.world_variants.build_synchronously();
    gfx.set_temporal_accumulation(false);
    gfx.set_offscreen_readback(true);
    gfx.dynamic_opaque.enabled = false;
    gfx.still_meshes.borrow_mut().refuse();
    let (vertices, indices) = crate::mesh::cuboid(glam::Vec3::splat(0.28));
    let particles = ParticleBatcher::new(Geometry::new(&gfx, &vertices, &indices));
    let geometry = Geometry::new(&gfx, &vertices, &indices);
    let texture = gfx.upload_texture(
        &[
            255, 0, 0, 255, 0, 255, 0, 255, 0, 0, 255, 255, 255, 255, 255, 255,
        ],
        2,
    );
    let meshes: Vec<_> = (0..160)
        .map(|i| {
            let mut mesh = GpuMesh::with_texture(
                &gfx,
                Rc::clone(&geometry),
                Some(&texture),
                [0.3 + (i % 4) as f32 * 0.2, 0.6, 1.0, 1.0],
                [0.75, 1.0],
                false,
                1,
            );
            if i % 3 == 0 {
                mesh.set_material_slot(2, 0);
            }
            mesh.static_shadow = true;
            mesh.write_model(
                &gfx,
                glam::Mat4::from_translation(glam::Vec3::new(
                    (i % 16) as f32 * 0.4 - 3.0,
                    (i / 16) as f32 * 0.4 - 1.8,
                    -6.0,
                )),
            );
            mesh
        })
        .collect();
    assert!(meshes.iter().any(GpuMesh::is_neon));
    let projection = crate::render::perspective_reverse_z(1.0, 128.0 / 96.0, 0.1, 100.0);
    let mut camera = CameraUniforms::zeroed();
    camera.view_proj = projection.to_cols_array_2d();
    camera.projection = [0.1 / 99.9, 10.0 / 99.9, 1.0, 0.0];
    camera.ambient = [1.0, 1.0, 1.0, 0.0];
    camera.indoor_ambient = camera.ambient;
    camera.key_color = [0.0, 0.0, 0.0, 1.0];
    camera.fog_params = [1e6, 1e6, 0.0, 0.0];
    let draw_with = |gfx: &mut Gfx, accelerated: bool, glow: f32| {
        gfx.opaque_multi.borrow_mut().enabled = accelerated;
        gfx.write_frame_uniforms(&camera, &SkyUniforms::default());
        gfx.render(
            meshes.iter(),
            None,
            &particles,
            &GuiRenderData::default(),
            glam::Vec3::ZERO,
            projection,
            effects::PostProcess {
                glow_halo: glow,
                ..effects::PostProcess::default()
            },
            None,
        )
        .unwrap()
        .unwrap()
    };
    let draw = |gfx: &mut Gfx, accelerated: bool| draw_with(gfx, accelerated, 1.0);
    let unlit = draw_with(&mut gfx, false, 0.0);
    let reference = draw(&mut gfx, false);
    assert_ne!(unlit, reference, "the neon parts glow");
    let accelerated = draw(&mut gfx, true);
    assert!(gfx.opaque_multi.borrow().active());
    assert!(
        gfx.opaque_multi.borrow().glows(),
        "the neon parts are batched"
    );
    let differing = reference
        .chunks(4)
        .zip(accelerated.chunks(4))
        .filter(|(a, b)| a != b)
        .count();
    assert_eq!(differing, 0, "{differing} pixels differ");
    let plain = draw(&mut gfx, false);
    assert_eq!(plain, reference);
}
