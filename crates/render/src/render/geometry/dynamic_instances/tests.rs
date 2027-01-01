use bytemuck::Zeroable;

use super::*;
use crate::render::effects::PostProcess;
use crate::render::{
    CameraUniforms, GuiRenderData, ParticleBatcher, SURFACE_APPEARANCE, SURFACE_NORMAL,
    SURFACE_ROUGHNESS, SkyUniforms, SurfaceBinding,
};
use crate::{mesh, render};

#[test]
fn shared_textures_preserve_cutout_depth_maps_and_motion_fallback() {
    let Ok(mut gfx) = Gfx::new_offscreen(64, 64) else {
        return;
    };
    gfx.world_variants.build_synchronously();
    gfx.set_temporal_accumulation(false);
    gfx.set_offscreen_readback(true);
    let (vertices, indices) = mesh::cuboid(glam::Vec3::splat(0.7));
    let geometry = Geometry::new(&gfx, &vertices, &indices);
    let particles = ParticleBatcher::new(geometry.clone());
    let flags = SURFACE_APPEARANCE | SURFACE_NORMAL | SURFACE_ROUGHNESS | (2 << 6) | (16384 << 8);
    let normal = Rc::new(gfx.upload_texture(&[128, 128, 255, 255], 1));
    let surface = Rc::new(gfx.upload_texture(&[128, 0, 0, 0], 1));
    let maps: Vec<_> = [[255, 80, 20], [20, 80, 255]]
        .into_iter()
        .map(|rgb| {
            let pixels: Vec<_> = [0, 255, 255, 0]
                .into_iter()
                .flat_map(|alpha| [rgb[0], rgb[1], rgb[2], alpha])
                .collect();
            Rc::new(SurfaceBinding {
                color: Some(Rc::new(gfx.upload_texture(&pixels, 2))),
                normal: Some(normal.clone()),
                surface: Some(surface.clone()),
                emissive: None,
                flags,
                key: u64::from(rgb[0]),
            })
        })
        .collect();
    let mut meshes: Vec<_> = (0..4)
        .map(|i| {
            let mut mesh = GpuMesh::new(
                &gfx,
                geometry.clone(),
                None,
                [1.0 - i as f32 * 0.1, 1.0, 1.0, 1.0],
                [1.0 + i as f32 * 0.25; 2],
                false,
                0,
            );
            let maps = &maps[i / 2];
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
                glam::Mat4::from_translation(glam::Vec3::new((i as f32 - 1.5) * 0.8, 0.0, -3.0)),
            );
            mesh
        })
        .collect();
    let mut background = GpuMesh::new(
        &gfx,
        geometry,
        None,
        [0.1, 0.9, 0.1, 1.0],
        [1.0; 2],
        false,
        0,
    );
    background.write_model(
        &gfx,
        glam::Mat4::from_scale_rotation_translation(
            glam::Vec3::new(8.0, 2.0, 1.0),
            glam::Quat::IDENTITY,
            glam::Vec3::new(0.0, 0.0, -5.0),
        ),
    );
    background.static_shadow = true;
    let projection = render::perspective_reverse_z(1.0, 1.0, 0.1, 100.0);
    let mut camera = CameraUniforms::zeroed();
    camera.view_proj = projection.to_cols_array_2d();
    camera.projection = [0.1 / 99.9, 10.0 / 99.9, 1.0, 0.0];
    camera.ambient = [1.0, 1.0, 1.0, 0.0];
    camera.indoor_ambient = camera.ambient;
    camera.key_color = [0.0, 0.0, 0.0, 1.0];
    camera.fog_params = [1e6, 1e6, 0.0, 0.0];
    let draw = |gfx: &mut Gfx, meshes: &[GpuMesh], enabled| {
        gfx.dynamic_opaque.enabled = enabled;
        gfx.write_frame_uniforms(&camera, &SkyUniforms::default());
        gfx.render(
            meshes.iter().chain([&background]),
            None,
            &particles,
            &GuiRenderData::default(),
            glam::Vec3::ZERO,
            projection,
            PostProcess::default(),
            None,
        )
        .unwrap()
        .unwrap()
    };
    for prepass in [false, true] {
        gfx.set_screen_space(prepass);
        let original = draw(&mut gfx, &meshes, false);
        let instanced = draw(&mut gfx, &meshes, true);
        assert_eq!(
            gfx.dynamic_opaque.groups.len(),
            2,
            "distinct texture sets never share a draw"
        );
        assert_eq!(gfx.dynamic_opaque.data.len(), 4);
        assert_eq!(
            original, instanced,
            "textures, UV scale, normals and alpha coverage must match"
        );
        assert_eq!(
            original,
            draw(&mut gfx, &meshes, true),
            "reusing the instance stream preserves pixels"
        );
    }
    meshes[0].write_model(
        &gfx,
        glam::Mat4::from_translation(glam::Vec3::new(-1.0, 0.5, -3.0)),
    );
    let (_, previous) = DrawnAs::Seen
        .instance(&meshes[0])
        .expect("moving meshes instance too");
    assert_ne!(
        previous,
        meshes[0].written.borrow().unwrap().model,
        "a moved mesh carries its previous transform for motion vectors"
    );
    meshes[1].static_shadow = false;
    assert!(
        DrawnAs::Seen.instance(&meshes[1]).is_some(),
        "moving parts instance with their previous transforms"
    );
    let moved = draw(&mut gfx, &meshes, true);
    assert_eq!(moved, draw(&mut gfx, &meshes, false));
    draw(&mut gfx, &meshes, true);
    meshes[2].set_hidden(true, false);
    let hidden = draw(&mut gfx, &meshes, true);
    assert_eq!(hidden, draw(&mut gfx, &meshes, false));
    draw(&mut gfx, &meshes, true);
    let replacement = gfx.upload_texture(&[255; 4], 1);
    meshes[3].set_surface_maps(&gfx, Some(&replacement), None, None, None, flags);
    meshes[3].rewrite(&gfx);
    assert!(meshes[3].instance_texture_key().is_none());
    let rebound = draw(&mut gfx, &meshes, true);
    assert_eq!(rebound, draw(&mut gfx, &meshes, false));
}

#[test]
fn instancing_preserves_motion_visibility_and_materials() {
    let Ok(mut gfx) = Gfx::new_offscreen(64, 64) else {
        return;
    };
    gfx.set_temporal_accumulation(false);
    gfx.set_screen_space(false);
    gfx.set_offscreen_readback(true);
    let (vertices, indices) = mesh::cuboid(glam::Vec3::splat(0.7));
    let geometry = Geometry::new(&gfx, &vertices, &indices);
    let particles = ParticleBatcher::new(geometry.clone());
    let meshes: Vec<_> = [
        [1.0, 0.0, 0.0, 1.0],
        [0.0, 1.0, 0.0, 1.0],
        [0.0, 0.0, 1.0, 1.0],
    ]
    .into_iter()
    .enumerate()
    .map(|(i, color)| {
        let mut mesh = GpuMesh::new(
            &gfx,
            geometry.clone(),
            (i == 2).then_some((&[255; 4][..], 1)),
            color,
            [1.0; 2],
            false,
            0,
        );
        mesh.static_shadow = true;
        mesh.write_model(
            &gfx,
            glam::Mat4::from_translation(glam::Vec3::new((i as f32 - 1.0) * 0.8, 0.0, -3.0)),
        );
        mesh
    })
    .collect();
    let projection = render::perspective_reverse_z(1.0, 1.0, 0.1, 100.0);
    let mut camera = CameraUniforms::zeroed();
    camera.view_proj = projection.to_cols_array_2d();
    camera.projection = [0.1 / 99.9, 10.0 / 99.9, 1.0, 0.0];
    camera.ambient = [1.0, 1.0, 1.0, 0.0];
    camera.indoor_ambient = camera.ambient;
    camera.key_color = [0.0, 0.0, 0.0, 1.0];
    camera.fog_params = [1e6, 1e6, 0.0, 0.0];
    let render = |gfx: &mut Gfx, enabled| {
        gfx.dynamic_opaque.enabled = enabled;
        gfx.write_frame_uniforms(&camera, &SkyUniforms::default());
        gfx.render(
            meshes.iter(),
            None,
            &particles,
            &GuiRenderData::default(),
            glam::Vec3::ZERO,
            projection,
            PostProcess::default(),
            None,
        )
        .unwrap()
        .unwrap()
    };
    for depth in [false, true] {
        gfx.set_screen_space(depth);
        let original = render(&mut gfx, false);
        let instanced = render(&mut gfx, true);
        assert_eq!(gfx.dynamic_opaque.groups.len(), 1);
        assert_eq!(gfx.dynamic_opaque.data.len(), 2);
        assert!(
            gfx.opaque_bundles[0].matches(&[&meshes[2]]),
            "textured mesh retains its bind group"
        );
        assert_eq!(
            original, instanced,
            "instance attributes must match individual uniforms"
        );
    }
    meshes[0].write_model(
        &gfx,
        glam::Mat4::from_translation(glam::Vec3::new(-0.6, 0.5, -2.5)),
    );
    let moved = render(&mut gfx, false);
    assert_eq!(
        moved,
        render(&mut gfx, true),
        "animated transforms update the instance stream"
    );
    meshes[1].set_hidden(true, false);
    assert_eq!(render(&mut gfx, false), render(&mut gfx, true));
    assert!(
        gfx.dynamic_opaque.groups.is_empty(),
        "one remaining instance uses the normal path"
    );
}
