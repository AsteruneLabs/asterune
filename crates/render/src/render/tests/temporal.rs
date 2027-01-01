use asterune_core_types::enums::RENDER_LAYER_VIEWMODEL;
use bytemuck::Zeroable;

use crate::mesh;
use crate::render::Tonemapper;
use crate::render::constants::SHADOW_CASCADES;
use crate::render::depth::perspective_reverse_z;
use crate::render::geometry::mesh::{Geometry, GpuMesh};
use crate::render::gfx::Gfx;
use crate::render::gui::GuiRenderData;
use crate::render::particles::particle_batch::ParticleBatcher;
use crate::render::post::temporal::JITTER;
use crate::render::uniforms::{CameraUniforms, SkyUniforms, sky_ray_matrix};
use crate::render::{buffers, effects};

pub(super) fn offscreen(width: u32, height: u32) -> Option<Gfx> {
    match Gfx::new_offscreen(width, height) {
        Ok(gfx) => Some(gfx),
        Err(_) => {
            eprintln!("skipping temporal test: no compatible GPU adapter");
            None
        }
    }
}

pub(super) fn camera_at(view_proj: glam::Mat4) -> CameraUniforms {
    let mut camera = CameraUniforms::zeroed();
    camera.view_proj = view_proj.to_cols_array_2d();
    camera.ambient = [1.0, 1.0, 1.0, 0.0];
    camera.indoor_ambient = camera.ambient;
    camera.key_color = [0.0, 0.0, 0.0, 1.0];
    camera.fog_params = [1.0e6, 1.0e6, 0.0, 0.0];
    camera
}

pub(super) fn write_frame(gfx: &Gfx, camera: &CameraUniforms) {
    gfx.write_frame_uniforms(
        camera,
        &SkyUniforms {
            ndc_to_ray: sky_ray_matrix(glam::Mat4::from_cols_array_2d(&camera.view_proj)),
            ..Default::default()
        },
    );
}

#[test]
fn jitter_is_centred_within_pixel() {
    for [x, y] in JITTER {
        assert!(
            (-0.5..=0.5).contains(&x) && (-0.5..=0.5).contains(&y),
            "({x}, {y})"
        );
    }
    let mean = JITTER.iter().fold(glam::Vec2::ZERO, |sum, point| {
        sum + glam::Vec2::from_array(*point)
    }) / JITTER.len() as f32;
    assert!(
        mean.length() < 1e-6,
        "a biased jitter shifts the picture: {mean}"
    );
}

#[test]
fn jittered_camera_offset_is_subpixel() {
    let Some(gfx) = offscreen(64, 32) else { return };
    gfx.set_temporal_accumulation(true);
    if !gfx.temporal.enabled() {
        eprintln!("skipping: this process does not resolve temporally");
        return;
    }
    let view_proj = perspective_reverse_z(1.0, 2.0, 0.1, 100.0)
        * glam::camera::rh::view::look_at_mat4(
            glam::Vec3::new(0.0, 2.0, 6.0),
            glam::Vec3::ZERO,
            glam::Vec3::Y,
        );
    let (jittered, view) = gfx
        .temporal
        .prepare(view_proj, [8.0, 4.0, 32.0, 16.0], [64.0, 32.0]);
    let point = glam::Vec4::new(1.0, 0.5, -2.0, 1.0);
    let (moved, asked) = (jittered * point, view_proj * point);
    let offset = moved.truncate().truncate() / moved.w - asked.truncate().truncate() / asked.w;
    let pixels = offset * glam::Vec2::new(32.0 / 2.0, 16.0 / 2.0);
    assert!(pixels.abs().max_element() <= 0.5 + 1e-4, "{pixels}");
    assert!(
        (moved.z / moved.w - asked.z / asked.w).abs() < 1e-6,
        "depth must not move"
    );
    assert_eq!(view.unjittered_view_proj, view_proj.to_cols_array_2d());
    assert_eq!(view.motion_scale, [0.5 * 32.0 / 64.0, -0.5 * 16.0 / 32.0]);
    assert!(
        view.texture_gradient_scale < 1.0,
        "a resolved frame samples finer mips"
    );
}

#[test]
fn stationary_mesh_reports_no_motion() {
    let Some(mut gfx) = offscreen(32, 32) else {
        return;
    };
    let (vertices, indices) = mesh::cuboid(glam::Vec3::ONE);
    let cube = Geometry::new(&gfx, &vertices, &indices);
    let particles = ParticleBatcher::new(cube.clone());
    let mesh = GpuMesh::new(&gfx, cube, None, [1.0; 4], [1.0; 2], false, 0);
    let camera = camera_at(perspective_reverse_z(1.0, 1.0, 0.1, 100.0));
    let at = |z: f32| glam::Mat4::from_translation(glam::Vec3::new(0.0, 0.0, z));
    let frame = |gfx: &mut Gfx| {
        write_frame(gfx, &camera);
        gfx.render(
            std::iter::once(&mesh),
            None,
            &particles,
            &GuiRenderData::default(),
            glam::Vec3::ZERO,
            glam::Mat4::from_cols_array_2d(&camera.view_proj),
            effects::PostProcess::default(),
            None,
        )
        .expect("offscreen frame");
    };
    mesh.write_model(&gfx, at(-4.0));
    frame(&mut gfx);
    mesh.write_model(&gfx, at(-5.0));
    let written = mesh.written.borrow().expect("written");
    assert_eq!(
        written.previous_model,
        at(-4.0).to_cols_array_2d(),
        "it moved from -4"
    );
    frame(&mut gfx);
    frame(&mut gfx);
    let settled = mesh.written.borrow().expect("written");
    assert_eq!(settled.model, at(-5.0).to_cols_array_2d());
    assert_eq!(
        settled.previous_model, settled.model,
        "a still mesh has no motion"
    );
}

#[test]
fn temporal_resolve_on_device() {
    let Some(mut gfx) = offscreen(96, 64) else {
        return;
    };
    gfx.set_temporal_accumulation(true);
    if !gfx.temporal.enabled() {
        eprintln!("skipping: this process does not resolve temporally");
        return;
    }
    let (vertices, indices) = mesh::cuboid(glam::Vec3::ONE);
    let cube = Geometry::new(&gfx, &vertices, &indices);
    let particles = ParticleBatcher::new(cube.clone());
    let mesh = GpuMesh::new(&gfx, cube, None, [0.9, 0.2, 0.1, 1.0], [1.0; 2], false, 0);
    let error_scope = gfx.device.push_error_scope(wgpu::ErrorFilter::Validation);
    for index in 0..12 {
        let eye = glam::Vec3::new(index as f32 * 0.1, 1.0, 6.0);
        let view_proj = perspective_reverse_z(1.0, 1.5, 0.1, 100.0)
            * glam::camera::rh::view::look_at_mat4(eye, glam::Vec3::ZERO, glam::Vec3::Y);
        write_frame(&gfx, &camera_at(view_proj));
        mesh.write_model(&gfx, glam::Mat4::from_rotation_y(index as f32 * 0.3));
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
        .expect("offscreen frame");
        assert!(
            gfx.temporal.history_valid.get(),
            "frame {index} resolved into history"
        );
    }
    let mut camera = camera_at(glam::Mat4::IDENTITY);
    write_frame(&gfx, &camera);
    assert!(
        gfx.temporal.history_valid.get(),
        "the same render view keeps its history"
    );
    camera.local_meta[3] = 3.0;
    write_frame(&gfx, &camera);
    assert!(
        !gfx.temporal.history_valid.get(),
        "changing render views discards the old picture"
    );
    let _ = gfx.device.poll(wgpu::PollType::wait_indefinitely());
    let error = pollster::block_on(error_scope.pop());
    assert!(
        error.is_none(),
        "the temporal path failed validation: {error:?}"
    );
}

fn read_motion(gfx: &Gfx, x: u32, y: u32) -> [f32; 2] {
    let texture = &gfx.temporal.motion_texture;
    let buffer = buffers::readback(&gfx.device, "motion_readback", 256);
    let mut encoder = gfx.device.create_command_encoder(&Default::default());
    encoder.copy_texture_to_buffer(
        wgpu::TexelCopyTextureInfo {
            texture,
            mip_level: 0,
            origin: wgpu::Origin3d { x, y, z: 0 },
            aspect: wgpu::TextureAspect::All,
        },
        wgpu::TexelCopyBufferInfo {
            buffer: &buffer,
            layout: wgpu::TexelCopyBufferLayout {
                offset: 0,
                bytes_per_row: Some(256),
                rows_per_image: Some(1),
            },
        },
        wgpu::Extent3d {
            width: 1,
            height: 1,
            depth_or_array_layers: 1,
        },
    );
    gfx.queue.submit(Some(encoder.finish()));
    buffer.slice(..).map_async(wgpu::MapMode::Read, |_| {});
    let _ = gfx.device.poll(wgpu::PollType::wait_indefinitely());
    let bytes = buffer
        .slice(..)
        .get_mapped_range()
        .expect("buffer readback must be mapped");
    let halves: [u16; 2] = [
        u16::from_le_bytes([bytes[0], bytes[1]]),
        u16::from_le_bytes([bytes[2], bytes[3]]),
    ];
    halves.map(crate::render::lighting::probes::f16_to_f32)
}

#[test]
fn motion_vectors_follow_mesh_and_camera() {
    let Some(mut gfx) = offscreen(64, 64) else {
        return;
    };
    gfx.set_temporal_accumulation(true);
    if !gfx.temporal.enabled() {
        eprintln!("skipping: this process does not resolve temporally");
        return;
    }
    let (vertices, indices) = mesh::cuboid(glam::Vec3::ONE);
    let cube = Geometry::new(&gfx, &vertices, &indices);
    let particles = ParticleBatcher::new(cube.clone());
    let mesh = GpuMesh::new(&gfx, cube, None, [1.0; 4], [1.0; 2], false, 0);
    let projection = perspective_reverse_z(1.0, 1.0, 0.1, 100.0);
    let frame = |gfx: &mut Gfx, camera_x: f32, cube_x: f32| {
        let view_proj = projection
            * glam::camera::rh::view::look_at_mat4(
                glam::Vec3::new(camera_x, 0.0, 6.0),
                glam::Vec3::new(camera_x, 0.0, 0.0),
                glam::Vec3::Y,
            );
        write_frame(gfx, &camera_at(view_proj));
        mesh.write_model(
            gfx,
            glam::Mat4::from_translation(glam::Vec3::new(cube_x, 0.0, 0.0)),
        );
        gfx.render(
            std::iter::once(&mesh),
            None,
            &particles,
            &GuiRenderData::default(),
            glam::Vec3::new(camera_x, 0.0, 6.0),
            view_proj,
            effects::PostProcess::default(),
            None,
        )
        .expect("offscreen frame");
    };
    for step in 0..4 {
        frame(&mut gfx, step as f32 * 0.2, step as f32 * 0.2);
    }
    let tracked = read_motion(&gfx, 32, 32);
    assert!(
        tracked[0].abs() < 1e-3 && tracked[1].abs() < 1e-3,
        "a tracked cube is still on screen: {tracked:?}"
    );
    for step in 4..8 {
        frame(&mut gfx, step as f32 * 0.2, 0.6);
    }
    let panned = read_motion(&gfx, 24, 32);
    let expected = -0.2 / (5.5 * 0.5_f32.tan()) * 0.5;
    assert!(
        (panned[0] - expected).abs() < 5e-4 && panned[1].abs() < 1e-3,
        "a panned cube moves {expected} left: {panned:?}"
    );
}

#[cfg(feature = "render-water")]
#[test]
fn water_reports_motion() {
    let Some(mut gfx) = offscreen(64, 64) else {
        return;
    };
    gfx.set_temporal_accumulation(true);
    if !gfx.temporal.enabled() {
        eprintln!("skipping: this process does not resolve temporally");
        return;
    }
    let (vertices, indices) = mesh::cuboid(glam::Vec3::new(40.0, 1.0, 40.0));
    let slab = Geometry::new(&gfx, &vertices, &indices);
    let particles = ParticleBatcher::new(slab.clone());
    let mut sea = GpuMesh::new(&gfx, slab, None, [0.2, 0.4, 0.6, 1.0], [1.0; 2], false, 0);
    sea.set_material(asterune_core_types::enums::MATERIAL_WATER, "");
    assert!(sea.is_water());
    let projection = perspective_reverse_z(1.0, 1.0, 0.1, 100.0);
    for step in 0..6 {
        let eye = glam::Vec3::new(step as f32 * 0.2, 4.0, 0.0);
        let view_proj = projection
            * glam::camera::rh::view::look_at_mat4(eye, eye - glam::Vec3::Y, glam::Vec3::NEG_Z);
        write_frame(&gfx, &camera_at(view_proj));
        sea.write_model(
            &gfx,
            glam::Mat4::from_translation(glam::Vec3::new(0.0, -0.5, 0.0)),
        );
        gfx.render(
            std::iter::once(&sea),
            None,
            &particles,
            &GuiRenderData::default(),
            eye,
            view_proj,
            effects::PostProcess::default(),
            None,
        )
        .expect("offscreen frame");
    }
    let motion = read_motion(&gfx, 32, 32);
    let expected = -0.2 / (4.0 * 0.5_f32.tan()) * 0.5;
    assert!(
        (motion[0] - expected).abs() < 5e-4 && motion[1].abs() < 1e-3,
        "the water under a camera panning 0.2 m a frame moves {expected}: {motion:?}"
    );
}

#[test]
fn viewmodel_stays_sharp_while_camera_turns() {
    let (width, height) = (96, 64);
    let turned = |layer: Option<u8>| -> Option<Vec<u8>> {
        let mut gfx = offscreen(width, height)?;
        gfx.set_temporal_accumulation(true);
        if !gfx.temporal.enabled() {
            eprintln!("skipping: this process does not resolve temporally");
            return None;
        }
        gfx.set_screen_space(false);
        let (vertices, indices) = mesh::cuboid(glam::Vec3::ONE);
        let cube = Geometry::new(&gfx, &vertices, &indices);
        let particles = ParticleBatcher::new(cube.clone());
        let mut gun = GpuMesh::new(&gfx, cube, None, [0.9, 0.1, 0.1, 1.0], [1.0; 2], false, 0);
        if let Some(layer) = layer {
            gun.set_render_layer(layer);
        }
        let projection = perspective_reverse_z(1.0, width as f32 / height as f32, 0.1, 100.0);
        let mut pixels = None;
        for frame in (0..24).rev() {
            let facing = glam::Quat::from_rotation_y(0.03 * frame as f32);
            let view_proj = projection * glam::Mat4::from_quat(facing.inverse());
            write_frame(&gfx, &camera_at(view_proj));
            gun.write_model(
                &gfx,
                glam::Mat4::from_quat(facing)
                    * glam::Mat4::from_scale_rotation_translation(
                        glam::Vec3::splat(0.4),
                        glam::Quat::from_rotation_z(0.4),
                        glam::Vec3::new(0.0, 0.0, -1.5),
                    ),
            );
            pixels = gfx
                .render(
                    std::iter::once(&gun),
                    None,
                    &particles,
                    &GuiRenderData::default(),
                    glam::Vec3::ZERO,
                    view_proj,
                    effects::PostProcess::default(),
                    None,
                )
                .expect("offscreen frame");
        }
        pixels
    };
    let (Some(viewmodel), Some(ordinary)) = (turned(Some(RENDER_LAYER_VIEWMODEL)), turned(None))
    else {
        return;
    };
    let red = |pixels: &[u8], at: u32| pixels[at as usize * 4];
    let middle = height / 2 * width + width / 2;
    assert!(
        red(&ordinary, middle) > red(&ordinary, 0).saturating_add(60),
        "the block stands out from the sky"
    );
    let worst = (0..width * height)
        .map(|at| red(&viewmodel, at).abs_diff(red(&ordinary, at)))
        .max()
        .unwrap_or(0);
    assert!(worst <= 2, "the viewmodel smears: off by {worst}");
}

#[test]
fn disoccluded_background_has_no_ghosting() {
    let (width, height) = (96, 64);
    let slide = |with_block: bool| -> Option<Vec<u8>> {
        let mut gfx = offscreen(width, height)?;
        gfx.set_temporal_accumulation(true);
        if !gfx.temporal.enabled() {
            eprintln!("skipping: this process does not resolve temporally");
            return None;
        }
        gfx.set_screen_space(false);
        let (vertices, indices) = mesh::cuboid(glam::Vec3::ONE);
        let cube = Geometry::new(&gfx, &vertices, &indices);
        let particles = ParticleBatcher::new(cube.clone());
        let wall = GpuMesh::new(
            &gfx,
            cube.clone(),
            None,
            [0.1, 0.2, 0.9, 1.0],
            [1.0; 2],
            false,
            0,
        );
        let block = GpuMesh::new(&gfx, cube, None, [0.9, 0.1, 0.1, 1.0], [1.0; 2], false, 0);
        wall.write_model(
            &gfx,
            glam::Mat4::from_scale_rotation_translation(
                glam::Vec3::new(60.0, 60.0, 1.0),
                glam::Quat::IDENTITY,
                glam::Vec3::new(0.0, 0.0, -8.0),
            ),
        );
        let projection = perspective_reverse_z(1.0, width as f32 / height as f32, 0.1, 100.0);
        let mut pixels = None;
        for step in 0..24 {
            let x = 0.3 * step as f32;
            let eye = glam::Vec3::new(x, 0.0, 0.0);
            let view_proj = projection
                * glam::camera::rh::view::look_at_mat4(eye, eye - glam::Vec3::Z, glam::Vec3::Y);
            write_frame(&gfx, &camera_at(view_proj));
            block.write_model(
                &gfx,
                glam::Mat4::from_rotation_translation(
                    glam::Quat::from_rotation_z(std::f32::consts::FRAC_PI_4),
                    glam::Vec3::new(x, 0.0, -5.0),
                ),
            );
            let meshes: &[&GpuMesh] = if with_block {
                &[&wall, &block]
            } else {
                &[&wall]
            };
            pixels = gfx
                .render(
                    meshes.iter().copied(),
                    None,
                    &particles,
                    &GuiRenderData::default(),
                    eye,
                    view_proj,
                    effects::PostProcess::default(),
                    None,
                )
                .expect("offscreen frame");
        }
        pixels
    };
    let (Some(slid), Some(wall_alone)) = (slide(true), slide(false)) else {
        return;
    };
    let at = |pixels: &[u8], x: u32, y: u32| {
        let index = ((y * width + x) * 4) as usize;
        [pixels[index], pixels[index + 1], pixels[index + 2]]
    };
    let mut rows = 0;
    for y in 0..height {
        let block = |x: u32| at(&slid, x, y)[0] > at(&wall_alone, x, y)[0].saturating_add(150);
        let mut covered = (0..width).filter(|&x| block(x));
        let Some(left) = covered.next() else { continue };
        let right = covered.next_back().unwrap_or(left);
        rows += 1;
        let beside = (left.saturating_sub(8)..left.saturating_sub(3))
            .chain(right + 4..(right + 9).min(width));
        for x in beside {
            let (pixel, wall) = (at(&slid, x, y), at(&wall_alone, x, y));
            let difference = (0..3)
                .map(|channel| pixel[channel].abs_diff(wall[channel]))
                .max();
            assert!(
                difference.unwrap_or(0) <= 6,
                "at ({x}, {y}), beside the block at {left}..={right}: {pixel:?}, \
                 the wall alone is {wall:?}"
            );
        }
    }
    assert!(rows > 8, "the block crosses {rows} rows");
}

#[test]
fn held_frames_preserve_converged_image() {
    let Some(mut gfx) = offscreen(48, 48) else {
        return;
    };
    gfx.set_temporal_accumulation(true);
    if !gfx.temporal.enabled() {
        eprintln!("skipping: this process does not resolve temporally");
        return;
    }
    let (vertices, indices) = mesh::cuboid(glam::Vec3::ONE);
    let cube = Geometry::new(&gfx, &vertices, &indices);
    let particles = ParticleBatcher::new(cube.clone());
    let mesh = GpuMesh::new(&gfx, cube, None, [1.0; 4], [1.0; 2], false, 0);
    mesh.write_model(
        &gfx,
        glam::Mat4::from_rotation_translation(
            glam::Quat::from_rotation_y(0.4),
            glam::Vec3::new(0.0, 0.0, -4.0),
        ),
    );
    let camera = camera_at(perspective_reverse_z(1.0, 1.0, 0.1, 100.0));
    let frame = |gfx: &mut Gfx| {
        write_frame(gfx, &camera);
        gfx.render(
            std::iter::once(&mesh),
            None,
            &particles,
            &GuiRenderData::default(),
            glam::Vec3::ZERO,
            glam::Mat4::from_cols_array_2d(&camera.view_proj),
            effects::PostProcess::default(),
            None,
        )
        .expect("offscreen frame")
        .expect("pixels")
    };
    gfx.set_temporal_hold(true);
    frame(&mut gfx);
    assert!(
        gfx.temporal_settling(),
        "a camera that just stopped settles first"
    );
    let mut settled = Vec::new();
    while gfx.temporal_settling() {
        settled = frame(&mut gfx);
    }
    let held = frame(&mut gfx);
    assert_eq!(frame(&mut gfx), held, "held frames do not change");
    assert!(
        held.iter().zip(&settled).all(|(a, b)| a.abs_diff(*b) <= 2),
        "holding keeps the settled picture"
    );
    gfx.restart_temporal_settling();
    assert!(
        gfx.temporal_settling(),
        "a change in the world settles again"
    );

    while gfx.temporal_settling() {
        frame(&mut gfx);
    }
    gfx.note_world_change(true);
    assert!(gfx.temporal_settling(), "an edit settles again");
    frame(&mut gfx);
    gfx.note_world_change(false);
    assert!(
        gfx.temporal.history_valid.get(),
        "an edit keeps the history, while it goes on and once it stops"
    );
}

#[test]
fn batched_mesh_motion_resets_after_move() {
    let Some(mut gfx) = offscreen(48, 48) else {
        return;
    };
    gfx.set_temporal_accumulation(true);
    let (vertices, indices) = mesh::cuboid(glam::Vec3::ONE);
    let cube = Geometry::new(&gfx, &vertices, &indices);
    let particles = ParticleBatcher::new(cube.clone());
    let meshes: Vec<GpuMesh> = (0..2)
        .map(|index| {
            let mesh = GpuMesh::new(&gfx, cube.clone(), None, [1.0; 4], [1.0; 2], false, 0);
            mesh.write_model(
                &gfx,
                glam::Mat4::from_translation(glam::Vec3::new(index as f32 * 1.5 - 0.75, 0.0, -4.0)),
            );
            mesh
        })
        .collect();
    let camera = camera_at(perspective_reverse_z(1.0, 1.0, 0.1, 100.0));
    let frame = |gfx: &mut Gfx| {
        write_frame(gfx, &camera);
        gfx.render(
            meshes.iter(),
            None,
            &particles,
            &GuiRenderData::default(),
            glam::Vec3::ZERO,
            glam::Mat4::from_cols_array_2d(&camera.view_proj),
            effects::PostProcess::default(),
            None,
        )
        .expect("offscreen frame")
    };
    for _ in 0..3 {
        frame(&mut gfx);
    }
    assert!(
        gfx.dynamic_instance_counts().0 >= 2,
        "the cubes are drawn as instances"
    );
    let moved = glam::Mat4::from_translation(glam::Vec3::new(-0.75, 0.5, -4.0));
    meshes[0].write_model(&gfx, moved);
    frame(&mut gfx);
    frame(&mut gfx);
    let written = meshes[0].written.borrow().expect("uploaded");
    assert_eq!(
        written.previous_model,
        moved.to_cols_array_2d(),
        "two frames on, the cube is where it was a frame ago"
    );
}

#[test]
fn mid_lod_fade_matches_settled_image() {
    const GREY: [f32; 4] = [0.8, 0.8, 0.8, 1.0];
    let (width, height) = (96, 64);
    let draw = |fading: bool| -> Option<Vec<u8>> {
        let mut gfx = offscreen(width, height)?;
        gfx.set_screen_space(true);
        let (vertices, indices) = mesh::cuboid(glam::Vec3::ONE);
        let cube = Geometry::new(&gfx, &vertices, &indices);
        let particles = ParticleBatcher::new(cube.clone());
        let wall = GpuMesh::new(&gfx, cube.clone(), None, GREY, [1.0; 2], false, 0);
        let mut block = GpuMesh::new(&gfx, cube, None, GREY, [1.0; 2], false, 0);
        wall.write_model(
            &gfx,
            glam::Mat4::from_scale_rotation_translation(
                glam::Vec3::new(60.0, 60.0, 1.0),
                glam::Quat::IDENTITY,
                glam::Vec3::new(0.0, 0.0, -8.0),
            ),
        );
        block.write_model(
            &gfx,
            glam::Mat4::from_scale_rotation_translation(
                glam::Vec3::new(2.0, 2.0, 1.0),
                glam::Quat::IDENTITY,
                glam::Vec3::new(0.0, 0.0, -7.0),
            ),
        );
        if fading {
            block.lod_echo = Some(block.geometry.clone());
            block.set_lod_fade(0.5);
            block.rewrite(&gfx);
        }
        let projection = perspective_reverse_z(1.0, width as f32 / height as f32, 0.1, 100.0);
        let eye = glam::Vec3::new(0.0, 0.0, -2.0);
        let view_proj = projection
            * glam::camera::rh::view::look_at_mat4(eye, eye - glam::Vec3::Z, glam::Vec3::Y);
        let mut pixels = None;
        for _ in 0..16 {
            write_frame(&gfx, &camera_at(view_proj));
            pixels = gfx
                .render(
                    [&wall, &block].into_iter(),
                    None,
                    &particles,
                    &GuiRenderData::default(),
                    eye,
                    view_proj,
                    effects::PostProcess::default(),
                    None,
                )
                .expect("offscreen frame");
        }
        pixels
    };
    let (Some(fading), Some(settled)) = (draw(true), draw(false)) else {
        return;
    };
    let worst = fading
        .iter()
        .zip(&settled)
        .map(|(a, b)| a.abs_diff(*b))
        .max()
        .unwrap_or(0);
    assert!(worst <= 8, "mid-fade differs from settled by {worst}");
}

#[test]
fn static_surface_lighting_updates_immediately() {
    let Some(mut gfx) = offscreen(48, 48) else {
        return;
    };
    gfx.set_temporal_accumulation(true);
    if !gfx.temporal.enabled() {
        eprintln!("skipping: this process does not resolve temporally");
        return;
    }
    let (vertices, indices) = mesh::cuboid(glam::Vec3::splat(4.0));
    let cube = Geometry::new(&gfx, &vertices, &indices);
    let particles = ParticleBatcher::new(cube.clone());
    let mesh = GpuMesh::new(&gfx, cube, None, [1.0; 4], [1.0; 2], false, 0);
    mesh.write_model(
        &gfx,
        glam::Mat4::from_translation(glam::Vec3::new(0.0, 0.0, -4.0)),
    );
    let mut camera = camera_at(perspective_reverse_z(1.0, 1.0, 0.1, 100.0));
    let frame = |gfx: &mut Gfx, camera: &CameraUniforms| {
        write_frame(gfx, camera);
        gfx.render(
            std::iter::once(&mesh),
            None,
            &particles,
            &GuiRenderData::default(),
            glam::Vec3::ZERO,
            glam::Mat4::from_cols_array_2d(&camera.view_proj),
            effects::PostProcess::default(),
            None,
        )
        .expect("offscreen frame")
        .expect("pixels")
    };
    let centre = |pixels: &[u8]| {
        let at = (24 * 48 + 24) * 4;
        f32::from(pixels[at]) + f32::from(pixels[at + 1]) + f32::from(pixels[at + 2])
    };
    for _ in 0..60 {
        frame(&mut gfx, &camera);
    }
    let bright = centre(&frame(&mut gfx, &camera));
    camera.ambient = [0.15, 0.15, 0.15, 0.0];
    camera.indoor_ambient = camera.ambient;
    let mut seen = Vec::new();
    for _ in 0..60 {
        seen.push(centre(&frame(&mut gfx, &camera)));
    }
    let dark = *seen.last().expect("frames");
    assert!(
        bright - dark > 60.0,
        "the change is visible: {bright} -> {dark}"
    );
    let third = seen[2];
    assert!(
        (third - dark).abs() <= 0.1 * (bright - dark),
        "three frames after the change the picture is there: {bright} -> {third} (settles at {dark})"
    );
}

const DETAIL_APART: f32 = -6.0;
const DETAIL_ON_WALL: f32 = -11.49;

struct FineDetail {
    meshes: Vec<GpuMesh>,
    particles: ParticleBatcher,
    size: (u32, u32),
}

impl FineDetail {
    fn new(gfx: &Gfx, size: (u32, u32), width: f32, shade: f32, depth: f32) -> Self {
        let (vertices, indices) = mesh::cuboid(glam::Vec3::ONE);
        let cube = Geometry::new(gfx, &vertices, &indices);
        let particles = ParticleBatcher::new(cube.clone());
        let placed = |color: [f32; 4], scale: glam::Vec3, angle: f32, at: glam::Vec3| {
            let mesh = GpuMesh::new(gfx, cube.clone(), None, color, [1.0; 2], false, 0);
            mesh.write_model(
                gfx,
                glam::Mat4::from_scale_rotation_translation(
                    scale,
                    glam::Quat::from_rotation_z(angle),
                    at,
                ),
            );
            mesh
        };
        let mut meshes = vec![placed(
            [0.05, 0.05, 0.05, 1.0],
            glam::Vec3::new(80.0, 80.0, 1.0),
            0.0,
            glam::Vec3::new(0.0, 0.0, -12.0),
        )];
        for index in 0..16 {
            meshes.push(placed(
                [shade, shade, shade, 1.0],
                glam::Vec3::new(width, 8.0, 0.02),
                0.08 + index as f32 * 0.01,
                glam::Vec3::new(-3.0 + index as f32 * 0.4, 0.0, depth),
            ));
        }
        for index in 0..6 {
            meshes.push(placed(
                [shade, shade, shade, 1.0],
                glam::Vec3::new(8.0, width * 0.75, 0.02),
                0.03 + index as f32 * 0.005,
                glam::Vec3::new(0.0, -1.5 + index as f32 * 0.6, depth),
            ));
        }
        Self {
            meshes,
            particles,
            size,
        }
    }

    fn draw(&self, gfx: &mut Gfx, eye: glam::Vec3) -> Vec<f32> {
        let (width, height) = self.size;
        let view_proj = perspective_reverse_z(1.0, width as f32 / height as f32, 0.1, 100.0)
            * glam::camera::rh::view::look_at_mat4(eye, eye - glam::Vec3::Z, glam::Vec3::Y);
        write_frame(gfx, &camera_at(view_proj));
        let pixels = gfx
            .render(
                self.meshes.iter(),
                None,
                &self.particles,
                &GuiRenderData::default(),
                eye,
                view_proj,
                effects::PostProcess::default(),
                None,
            )
            .expect("offscreen frame")
            .expect("pixels");
        pixels
            .as_chunks::<4>()
            .0
            .iter()
            .map(|pixel| (f32::from(pixel[0]) + f32::from(pixel[1]) + f32::from(pixel[2])) / 3.0)
            .collect()
    }

    fn inner<'a>(&self, luma: &'a [f32]) -> impl Iterator<Item = f32> + 'a {
        let (width, height) = self.size;
        let (margin_x, margin_y) = (width / 6, height / 6);
        luma.iter().enumerate().filter_map(move |(index, value)| {
            let (x, y) = (index as u32 % width, index as u32 / width);
            let inside = (margin_x..width - margin_x).contains(&x)
                && (margin_y..height - margin_y).contains(&y);
            inside.then_some(*value)
        })
    }
}

fn percentile(mut values: Vec<f32>, fraction: f32) -> f32 {
    values.sort_by(f32::total_cmp);
    values[((values.len() - 1) as f32 * fraction).round() as usize]
}

#[test]
fn stationary_fine_detail_is_temporally_stable() {
    let size = (128, 96);
    let Some(mut gfx) = offscreen(size.0, size.1) else {
        return;
    };
    gfx.set_temporal_accumulation(true);
    if !gfx.temporal.enabled() {
        eprintln!("skipping: this process does not resolve temporally");
        return;
    }
    gfx.set_screen_space(false);
    let detail = FineDetail::new(&gfx, size, 0.02, 1.0, DETAIL_APART);
    for _ in 0..64 {
        detail.draw(&mut gfx, glam::Vec3::ZERO);
    }
    let frames: Vec<Vec<f32>> = (0..32)
        .map(|_| {
            detail
                .inner(&detail.draw(&mut gfx, glam::Vec3::ZERO))
                .collect()
        })
        .collect();
    let pixels = frames[0].len();
    let (mut deviations, mut ranges) = (Vec::new(), Vec::new());
    for pixel in 0..pixels {
        let values: Vec<f32> = frames.iter().map(|frame| frame[pixel]).collect();
        let mean = values.iter().sum::<f32>() / values.len() as f32;
        let variance = values
            .iter()
            .map(|value| (value - mean).powi(2))
            .sum::<f32>()
            / values.len() as f32;
        deviations.push(variance.sqrt());
        let (low, high) = values
            .iter()
            .fold((f32::MAX, f32::MIN), |(low, high), value| {
                (low.min(*value), high.max(*value))
            });
        ranges.push(high - low);
    }
    let mean_deviation = deviations.iter().sum::<f32>() / pixels as f32;
    let worst = percentile(ranges, 0.999);
    eprintln!(
        "still fine detail: mean deviation {mean_deviation:.3}, 99.9th percentile range {worst:.1}"
    );
    assert!(
        mean_deviation < 0.6,
        "the settled picture shimmers: each pixel deviates {mean_deviation:.3} on average"
    );
    assert!(
        worst <= 8.0,
        "the settled picture pulses: 0.1% of pixels swing by {worst} or more"
    );
}

#[test]
fn subpixel_detail_resists_periodic_dimming() {
    let size = (128, 96);
    let Some(mut gfx) = offscreen(size.0, size.1) else {
        return;
    };
    gfx.set_temporal_accumulation(true);
    if !gfx.temporal.enabled() {
        eprintln!("skipping: this process does not resolve temporally");
        return;
    }
    gfx.set_screen_space(false);
    let detail = FineDetail::new(&gfx, size, 0.04, 1.0, DETAIL_ON_WALL);
    for _ in 0..64 {
        detail.draw(&mut gfx, glam::Vec3::ZERO);
    }
    let cycles = 4;
    let frames: Vec<Vec<f32>> = (0..cycles * JITTER.len())
        .map(|_| {
            detail
                .inner(&detail.draw(&mut gfx, glam::Vec3::ZERO))
                .collect()
        })
        .collect();
    let dips: Vec<f32> = (0..frames[0].len())
        .map(|pixel| {
            let mut phases: Vec<f32> = (0..JITTER.len())
                .map(|phase| {
                    (0..cycles)
                        .map(|cycle| frames[cycle * JITTER.len() + phase][pixel])
                        .sum::<f32>()
                        / cycles as f32
                })
                .collect();
            phases.sort_by(f32::total_cmp);
            let median = 0.5 * (phases[3] + phases[4]);
            (median - phases[0]).max(phases[7] - median)
        })
        .collect();
    let worst = percentile(dips.clone(), 0.999);
    let most = dips.iter().copied().fold(0.0, f32::max);
    eprintln!("flat fine detail: 99.9th percentile dip {worst:.1}, most {most:.1}");
    assert!(
        most <= 6.0,
        "a line finer than a pixel dips once a cycle by up to {most:.1}"
    );
}

#[test]
fn slow_motion_preserves_fine_detail_brightness() {
    let size = (128, 96);
    let step = glam::Vec3::new(0.027, 0.017, 0.0);
    let frames = 64;
    let inner = |moving: bool| -> Option<Vec<f32>> {
        let mut gfx = offscreen(size.0, size.1)?;
        gfx.set_temporal_accumulation(true);
        if !gfx.temporal.enabled() {
            eprintln!("skipping: this process does not resolve temporally");
            return None;
        }
        gfx.set_screen_space(false);
        gfx.set_tonemapper(Tonemapper::None);
        gfx.set_temporal_sharpening(false);
        let detail = FineDetail::new(&gfx, size, 0.1, 0.4, DETAIL_APART);
        let mut luma = Vec::new();
        for frame in 0..=frames {
            let at = if moving { frame } else { frames };
            luma = detail.draw(&mut gfx, step * at as f32);
        }
        let light = |value: f32| {
            let value = value / 255.0;
            if value <= 0.04045 {
                value / 12.92
            } else {
                ((value + 0.055) / 1.055).powf(2.4)
            }
        };
        Some(detail.inner(&luma).map(light).collect())
    };
    let (Some(still), Some(moving)) = (inner(false), inner(true)) else {
        return;
    };
    let wall = percentile(still.clone(), 0.5);
    let excess =
        |luma: &[f32]| luma.iter().map(|value| value - wall).sum::<f32>() / luma.len() as f32;
    let (still, moving) = (excess(&still), excess(&moving));
    let ratio = moving / still;
    eprintln!("fine detail under motion: {moving:.3} against {still:.3} still ({ratio:.3})");
    assert!(
        (ratio - 1.0).abs() < 0.05,
        "panning changes the detail's brightness by {:.1}%",
        (ratio - 1.0) * 100.0
    );
}

#[test]
fn panning_keeps_thin_detail() {
    let size = (128, 96);
    let step = glam::Vec3::new(0.09, 0.0, 0.0);
    let Some(mut gfx) = offscreen(size.0, size.1) else {
        return;
    };
    gfx.set_temporal_accumulation(true);
    if !gfx.temporal.enabled() {
        eprintln!("skipping: this process does not resolve temporally");
        return;
    }
    gfx.set_screen_space(false);
    let detail = FineDetail::new(&gfx, size, 0.08, 0.6, DETAIL_APART);
    let stands_out = |luma: &[f32]| -> Vec<f32> {
        let width = size.0 as usize;
        let row = |y: usize| &luma[y * width..(y + 1) * width];
        (size.1 as usize / 6..size.1 as usize * 5 / 6)
            .flat_map(|y| {
                (width / 6..width * 5 / 6).map(move |x| {
                    let around = &row(y)[x - 3..=x + 3];
                    row(y)[x] - around.iter().sum::<f32>() / 7.0
                })
            })
            .collect()
    };
    let (mut kept, mut whole) = (0.0, 0.0);
    for stop in 0..8 {
        let mut eye = glam::Vec3::ZERO;
        gfx.reset_temporal_history();
        let mut moving = Vec::new();
        for frame in 0..16 + stop {
            eye = step * frame as f32;
            moving = detail.draw(&mut gfx, eye);
        }
        let mut settled = Vec::new();
        for _ in 0..64 {
            settled = detail.draw(&mut gfx, eye);
        }
        for (moving, settled) in stands_out(&moving).iter().zip(stands_out(&settled)) {
            kept += moving * settled;
            whole += settled * settled;
        }
    }
    let share = kept / whole;
    eprintln!("thin detail under a pan: {share:.3} of what settles");
    assert!(
        share >= 0.77,
        "a pan leaves {share:.3} of the detail that settles"
    );
}

#[test]
fn world_and_camera_motion_match_sharpness() {
    let size = (128, 96);
    let step = glam::Vec3::new(0.09, 0.0, 0.0);
    let contrast = |world_moves: bool| -> Option<f32> {
        let mut gfx = offscreen(size.0, size.1)?;
        gfx.set_temporal_accumulation(true);
        if !gfx.temporal.enabled() {
            eprintln!("skipping: this process does not resolve temporally");
            return None;
        }
        gfx.set_screen_space(false);
        let detail = FineDetail::new(&gfx, size, 0.08, 0.6, DETAIL_APART);
        let placed: Vec<glam::Mat4> = detail
            .meshes
            .iter()
            .map(|mesh| mesh.model().expect("a placed mesh"))
            .collect();
        let mut total = 0.0;
        for frame in 0..32 {
            let moved = step * frame as f32;
            let eye = if world_moves { glam::Vec3::ZERO } else { moved };
            if world_moves {
                for (mesh, placed) in detail.meshes.iter().zip(&placed) {
                    mesh.write_model(&gfx, glam::Mat4::from_translation(-moved) * *placed);
                }
            }
            let luma = detail.draw(&mut gfx, eye);
            if frame >= 16 {
                let inner: Vec<f32> = detail.inner(&luma).collect();
                total += inner
                    .windows(2)
                    .map(|pair| (pair[1] - pair[0]).abs())
                    .sum::<f32>();
            }
        }
        Some(total)
    };
    let (Some(camera), Some(world)) = (contrast(false), contrast(true)) else {
        return;
    };
    let ratio = world / camera;
    eprintln!("contrast of a moving world: {ratio:.3} of a moving camera's");
    assert!(
        (ratio - 1.0).abs() < 0.02,
        "a moving world shows {ratio:.3} of the contrast a moving camera does"
    );
}

#[test]
fn camera_motion_is_not_world_motion() {
    let size = (128, 96);
    let step = glam::Vec3::new(0.017, 0.0, 0.0);
    let pan = |changed: bool| -> Option<Vec<Vec<f32>>> {
        let mut gfx = offscreen(size.0, size.1)?;
        gfx.set_temporal_accumulation(true);
        if !gfx.temporal.enabled() {
            eprintln!("skipping: this process does not resolve temporally");
            return None;
        }
        gfx.set_screen_space(false);
        let detail = FineDetail::new(&gfx, size, 0.02, 1.0, DETAIL_APART);
        let mut frames = Vec::new();
        for frame in 0..32 {
            gfx.note_world_change(changed);
            let luma = detail.draw(&mut gfx, step * frame as f32);
            if frame >= 16 {
                frames.push(detail.inner(&luma).collect());
            }
        }
        Some(frames)
    };
    let (Some(quiet), Some(streaming)) = (pan(false), pan(true)) else {
        return;
    };
    let differences: Vec<f32> = quiet
        .iter()
        .flatten()
        .zip(streaming.iter().flatten())
        .map(|(quiet, streaming)| (quiet - streaming).abs())
        .collect();
    let mean = differences.iter().sum::<f32>() / differences.len() as f32;
    let worst = percentile(differences, 0.999);
    eprintln!(
        "panning as the world changes: {mean:.3} off on average, 99.9th percentile {worst:.1}"
    );
    assert!(
        worst <= 2.0,
        "a world change restarts what only the camera moved: 0.1% of pixels are off by {worst:.1} or more"
    );
}

struct EditedDetail {
    detail: FineDetail,
    block: bool,
}

impl EditedDetail {
    const SIZE: (u32, u32) = (128, 96);
    const BLOCK: usize = 0;
    const BLOCK_COLOR: [f32; 3] = [0.8, 0.3, 0.2];
    const WALL: usize = 1;

    fn new(block_at: glam::Vec3, tint: f32, screen_space: bool) -> Option<(Gfx, Self)> {
        let gfx = offscreen(Self::SIZE.0, Self::SIZE.1)?;
        gfx.set_temporal_accumulation(true);
        if !gfx.temporal.enabled() {
            eprintln!("skipping: this process does not resolve temporally");
            return None;
        }
        gfx.set_screen_space(screen_space);
        let mut detail = FineDetail::new(&gfx, Self::SIZE, 0.02, 1.0, DETAIL_APART);
        let (vertices, indices) = mesh::cuboid(glam::Vec3::splat(1.6));
        let cube = Geometry::new(&gfx, &vertices, &indices);
        let block = GpuMesh::new(&gfx, cube, None, [1.0; 4], [1.0; 2], false, 0);
        detail.meshes.insert(Self::BLOCK, block);
        let mut scene = Self {
            detail,
            block: true,
        };
        scene.place_block(&gfx, block_at);
        scene.tint(&gfx, tint);
        Some((gfx, scene))
    }

    fn place_block(&self, gfx: &Gfx, at: glam::Vec3) {
        self.detail.meshes[Self::BLOCK].write_model(gfx, glam::Mat4::from_translation(at));
    }

    fn tint(&mut self, gfx: &Gfx, tint: f32) {
        let [r, g, b] = Self::BLOCK_COLOR.map(|channel| channel * tint);
        self.detail.meshes[Self::BLOCK].set_color([r, g, b, 1.0]);
        self.detail.meshes[Self::BLOCK].rewrite(gfx);
        for detail in &mut self.detail.meshes[Self::WALL + 1..] {
            detail.set_color([tint, tint, tint, 1.0]);
            detail.rewrite(gfx);
        }
    }

    fn meshes(&self) -> impl Iterator<Item = &GpuMesh> {
        let skipped = if self.block { None } else { Some(Self::BLOCK) };
        self.detail
            .meshes
            .iter()
            .enumerate()
            .filter(move |(index, _)| Some(*index) != skipped)
            .map(|(_, mesh)| mesh)
    }

    fn draw(&self, gfx: &mut Gfx, ambient: f32) -> Vec<f32> {
        let (width, height) = Self::SIZE;
        let view_proj = perspective_reverse_z(1.0, width as f32 / height as f32, 0.1, 100.0)
            * glam::camera::rh::view::look_at_mat4(glam::Vec3::ZERO, -glam::Vec3::Z, glam::Vec3::Y);
        let mut camera = camera_at(view_proj);
        camera.ambient = [ambient, ambient, ambient, 0.0];
        camera.indoor_ambient = camera.ambient;
        write_frame(gfx, &camera);
        let pixels = gfx
            .render(
                self.meshes(),
                None,
                &self.detail.particles,
                &GuiRenderData::default(),
                glam::Vec3::ZERO,
                view_proj,
                effects::PostProcess::default(),
                None,
            )
            .expect("offscreen frame")
            .expect("pixels");
        pixels
            .as_chunks::<4>()
            .0
            .iter()
            .map(|pixel| (f32::from(pixel[0]) + f32::from(pixel[1]) + f32::from(pixel[2])) / 3.0)
            .collect()
    }

    fn draw_warm(&self, gfx: &mut Gfx, ambient: f32) {
        let (width, height) = Self::SIZE;
        let view_proj = perspective_reverse_z(1.0, width as f32 / height as f32, 0.1, 100.0)
            * glam::camera::rh::view::look_at_mat4(glam::Vec3::ZERO, -glam::Vec3::Z, glam::Vec3::Y);
        let mut camera = camera_at(view_proj);
        camera.ambient = [ambient, ambient, ambient, 0.0];
        camera.indoor_ambient = camera.ambient;
        write_frame(gfx, &camera);
        gfx.set_offscreen_readback(false);
        gfx.render(
            self.meshes(),
            None,
            &self.detail.particles,
            &GuiRenderData::default(),
            glam::Vec3::ZERO,
            view_proj,
            effects::PostProcess::default(),
            None,
        )
        .expect("offscreen frame");
        gfx.set_offscreen_readback(true);
    }

    fn settle(&self, gfx: &mut Gfx, ambient: f32) -> Vec<f32> {
        gfx.set_temporal_hold(false);
        gfx.note_world_change(false);
        self.draw_warm(gfx, ambient);
        while gfx.temporal_settling() {
            gfx.note_world_change(false);
            self.draw_warm(gfx, ambient);
        }
        gfx.set_temporal_hold(true);
        gfx.note_world_change(false);
        self.draw(gfx, ambient)
    }

    fn edit(
        &mut self,
        gfx: &mut Gfx,
        ambient: f32,
        apply: impl FnOnce(&mut Self, &Gfx),
    ) -> Vec<f32> {
        gfx.set_temporal_hold(false);
        apply(self, gfx);
        gfx.note_world_change(true);
        self.draw_warm(gfx, ambient);
        self.settle(gfx, ambient)
    }

    fn unheld(&self, gfx: &mut Gfx, ambient: f32) -> Vec<Vec<f32>> {
        gfx.set_temporal_hold(false);
        gfx.note_world_change(true);
        let mut frames = vec![self.draw(gfx, ambient)];
        while gfx.temporal_settling() {
            gfx.note_world_change(false);
            frames.push(self.draw(gfx, ambient));
        }
        gfx.set_temporal_hold(true);
        gfx.note_world_change(false);
        frames.push(self.draw(gfx, ambient));
        frames
    }

    fn reset_fresh(gfx: &mut Gfx) {
        gfx.set_temporal_hold(false);
        gfx.reset_temporal_history();
        gfx.temporal.frame.set(0);
        gfx.temporal.sequence.set(0);
    }

    fn reference_on(
        &mut self,
        gfx: &mut Gfx,
        block_at: Option<glam::Vec3>,
        tint: f32,
        ambient: f32,
    ) -> Vec<f32> {
        Self::reset_fresh(gfx);
        self.block = block_at.is_some();
        if let Some(at) = block_at {
            self.place_block(gfx, at);
        }
        self.tint(gfx, tint);
        self.settle(gfx, ambient)
    }

    fn reference(
        block_at: glam::Vec3,
        tint: f32,
        ambient: f32,
        screen_space: bool,
    ) -> Option<Vec<f32>> {
        let (mut gfx, scene) = Self::new(block_at, tint, screen_space)?;
        Some(scene.settle(&mut gfx, ambient))
    }
}

fn near_differences(size: (u32, u32), a: &[f32], b: &[f32], reach: i32) -> Vec<bool> {
    let (width, height) = (size.0 as i32, size.1 as i32);
    let mut near = vec![false; a.len()];
    for (index, (x, y)) in a.iter().zip(b).enumerate() {
        if x == y {
            continue;
        }
        let (px, py) = (index as i32 % width, index as i32 / width);
        for dy in -reach..=reach {
            for dx in -reach..=reach {
                let (nx, ny) = (px + dx, py + dy);
                if (0..width).contains(&nx) && (0..height).contains(&ny) {
                    near[(ny * width + nx) as usize] = true;
                }
            }
        }
    }
    near
}

fn assert_edit_keeps_untouched_pixels(
    screen_space: bool,
    shifted_per_mille: usize,
    step: f32,
    stale_per_mille: usize,
) {
    let (from, to) = (
        glam::Vec3::new(-1.5, 0.8, -5.0),
        glam::Vec3::new(1.2, -0.6, -5.0),
    );
    let Some((mut gfx, mut scene)) = EditedDetail::new(from, 1.0, screen_space) else {
        return;
    };
    let before = scene.settle(&mut gfx, 1.0);
    let after = scene.edit(&mut gfx, 1.0, |scene, gfx| scene.place_block(gfx, to));
    let Some(expected) = EditedDetail::reference(to, 1.0, 1.0, screen_space) else {
        return;
    };

    let changed = near_differences(EditedDetail::SIZE, &before, &expected, 2);
    let (mut untouched, mut shifted, mut furthest) = (0, 0, 0.0_f32);
    for ((was, now), changed) in before.iter().zip(&after).zip(&changed) {
        if !changed {
            untouched += 1;
            shifted += usize::from(was != now);
            furthest = furthest.max((was - now).abs());
        }
    }
    eprintln!(
        "{shifted} of {untouched} pixels the move did not reach changed, by up to {furthest}"
    );

    let (mut reached, mut stale) = (0, 0);
    for ((was, now), expected) in before.iter().zip(&after).zip(&expected) {
        if (was - expected).abs() > 8.0 {
            reached += 1;
            stale += usize::from((now - was).abs() < (now - expected).abs());
        }
    }
    eprintln!("{stale} of {reached} pixels the move reached look as before");
    assert!(
        untouched > after.len() / 2,
        "most of the picture is untouched"
    );
    assert!(
        shifted * 1000 <= untouched * shifted_per_mille && furthest <= step,
        "pixels the move did not reach keep their picture: {shifted} changed, by up to {furthest}"
    );
    assert!(reached > 50, "the move shows: {reached} pixels");
    assert!(
        stale * 1000 <= reached * stale_per_mille,
        "where the move reached, the old picture is gone: {stale} still lean to it"
    );
}

#[test]
fn deleted_block_leaves_no_ghost() {
    let at = glam::Vec3::new(-1.5, 0.8, -5.0);
    let delete = |drop_history: bool| -> Option<(Vec<f32>, Vec<Vec<f32>>)> {
        let (mut gfx, mut scene) = EditedDetail::new(at, 1.0, false)?;
        let before = scene.settle(&mut gfx, 1.0);
        gfx.set_temporal_hold(false);
        scene.block = false;
        if drop_history {
            gfx.reset_temporal_history();
        }
        gfx.note_world_change(true);
        let mut frames = vec![scene.draw(&mut gfx, 1.0)];
        while gfx.temporal_settling() {
            gfx.note_world_change(false);
            frames.push(scene.draw(&mut gfx, 1.0));
        }
        gfx.set_temporal_hold(true);
        gfx.note_world_change(false);
        frames.push(scene.draw(&mut gfx, 1.0));
        Some((before, frames))
    };
    let (Some((before, frames)), Some((_, dropped))) = (delete(false), delete(true)) else {
        return;
    };
    let Some((mut gfx, mut empty)) = EditedDetail::new(at, 1.0, false) else {
        return;
    };
    empty.block = false;
    let expected = empty.settle(&mut gfx, 1.0);

    let reached: Vec<usize> = (0..before.len())
        .filter(|&at| before[at] - expected[at] > 8.0)
        .collect();
    let lean = |picture: &[f32]| {
        reached
            .iter()
            .map(|&at| picture[at] - expected[at])
            .sum::<f32>()
            / reached
                .iter()
                .map(|&at| before[at] - expected[at])
                .sum::<f32>()
    };
    let leaning: Vec<f32> = frames.iter().map(|frame| lean(frame)).collect();
    let dropped_leaning: Vec<f32> = dropped.iter().map(|frame| lean(frame)).collect();
    eprintln!(
        "{} pixels reached; lean by frame {:.3?}, with the history dropped {:.3?}",
        reached.len(),
        leaning,
        dropped_leaning
    );
    assert!(
        reached.len() > 200,
        "the block shows: {} pixels",
        reached.len()
    );
    for (frame, (kept, dropped)) in leaning.iter().zip(&dropped_leaning).enumerate() {
        assert!(
            *kept <= dropped + 0.01,
            "frame {frame} after the block went leans to it by {kept:.3}, \
             starting over there by {dropped:.3}"
        );
    }

    let after = frames.last().expect("a held frame");
    let changed = near_differences(EditedDetail::SIZE, &before, &expected, 2);
    let (mut untouched, mut shifted) = (0, 0);
    for ((was, now), changed) in before.iter().zip(after).zip(&changed) {
        if !changed {
            untouched += 1;
            shifted += usize::from((was - now).abs() > 1.0);
        }
    }
    let stale = reached
        .iter()
        .filter(|&&at| (after[at] - before[at]).abs() < (after[at] - expected[at]).abs())
        .count();
    eprintln!("{shifted} of {untouched} untouched pixels changed; {stale} still lean to the block");
    assert!(
        untouched > after.len() / 2,
        "most of the picture is untouched"
    );
    assert_eq!(
        shifted, 0,
        "pixels the block did not reach keep their picture"
    );
    assert_eq!(stale, 0, "where the block stood, it is gone");
}

#[test]
fn game_removal_leaves_no_outline() {
    const SHOWN: usize = 40;
    const AFTER: usize = 8;
    let at = glam::Vec3::new(-1.5, 0.8, -5.0);
    let frames = |layer: u8, block: bool, drop_history: bool| -> Option<Vec<Vec<f32>>> {
        let (mut gfx, mut scene) = EditedDetail::new(at, 1.0, false)?;
        scene.detail.meshes[EditedDetail::BLOCK].set_render_layer(layer);
        scene.place_block(&gfx, at);
        scene.block = block;
        for _ in 1..SHOWN {
            scene.draw_warm(&mut gfx, 1.0);
        }
        let mut frames = vec![scene.draw(&mut gfx, 1.0)];
        scene.block = false;
        if drop_history {
            gfx.reset_temporal_history();
        }
        frames.extend((0..AFTER).map(|_| scene.draw(&mut gfx, 1.0)));
        Some(frames)
    };
    let Some(never) = frames(0, false, false) else {
        return;
    };
    for layer in [0, RENDER_LAYER_VIEWMODEL] {
        let kept = frames(layer, true, false).expect("the same adapter");
        let dropped = frames(layer, true, true).expect("the same adapter");
        let reached: Vec<usize> = (0..never[0].len())
            .filter(|&at| kept[0][at] - never[0][at] > 8.0)
            .collect();
        assert!(reached.len() > 200, "it showed: {} pixels", reached.len());
        let lean = |picture: &[Vec<f32>], frame: usize| {
            let toward = |frame: usize| {
                reached
                    .iter()
                    .map(|&at| picture[frame][at] - never[frame][at])
                    .sum::<f32>()
            };
            toward(frame) / toward(0)
        };
        let left: Vec<f32> = (1..=AFTER).map(|frame| lean(&kept, frame)).collect();
        let least: Vec<f32> = (1..=AFTER).map(|frame| lean(&dropped, frame)).collect();
        eprintln!("layer {layer}: lean by frame {left:.3?}, history dropped {least:.3?}");
        for (left, least) in left.iter().zip(&least) {
            assert!(
                *left <= least + 0.01,
                "layer {layer} still shows where it was: {left:.3}, {least:.3} starting over"
            );
        }
    }
}

#[test]
fn dragged_block_leaves_no_trail() {
    let from = glam::Vec3::new(-1.5, 0.8, -5.0);
    let step = glam::Vec3::new(0.12, -0.05, 0.0);
    let steps = 12;
    let to = from + step * steps as f32;
    let Some((mut gfx, scene)) = EditedDetail::new(from, 1.0, false) else {
        return;
    };
    let Some((mut fresh, mut alone)) = EditedDetail::new(from, 1.0, false) else {
        return;
    };
    let before = scene.settle(&mut gfx, 1.0);
    let gone = alone.reference_on(&mut fresh, None, 1.0, 1.0);
    let mut first = |at: Option<glam::Vec3>| -> Vec<f32> {
        EditedDetail::reset_fresh(&mut fresh);
        alone.block = at.is_some();
        if let Some(at) = at {
            alone.place_block(&fresh, at);
        }
        alone.draw(&mut fresh, 1.0)
    };
    let bare = first(None);
    let mut near_block = |at: glam::Vec3| -> Vec<bool> {
        near_differences(EditedDetail::SIZE, &first(Some(at)), &bare, 2)
    };
    let stood: Vec<bool> = before
        .iter()
        .zip(&gone)
        .map(|(was, bare)| was - bare > 40.0)
        .collect();

    gfx.set_temporal_hold(false);
    let mut trailing = 0;
    let mut near_at = near_block(from)
        .iter()
        .map(|near| near.then_some(0))
        .collect::<Vec<_>>();
    for index in 1..=steps {
        let at = from + step * index as f32;
        scene.place_block(&gfx, at);
        gfx.note_world_change(true);
        let frame = scene.draw(&mut gfx, 1.0);
        for (last, near) in near_at.iter_mut().zip(near_block(at)) {
            if near {
                *last = Some(index);
            }
        }
        let left: Vec<usize> = (0..frame.len())
            .filter(|&at| stood[at] && near_at[at].is_some_and(|last| last + 3 <= index))
            .collect();
        let trail = left
            .iter()
            .filter(|&&at| frame[at] - gone[at] > 0.75 * (before[at] - gone[at]))
            .count();
        eprintln!(
            "step {index}: {trail} of {} pixels it left still show it",
            left.len()
        );
        trailing += trail;
    }
    let after = scene.settle(&mut gfx, 1.0);
    assert_eq!(trailing, 0, "the block leaves a trail");

    let Some(expected) = EditedDetail::reference(to, 1.0, 1.0, false) else {
        return;
    };
    let changed = near_differences(EditedDetail::SIZE, &before, &expected, 2);
    let (mut untouched, mut shifted) = (0, 0);
    for ((was, now), changed) in before.iter().zip(&after).zip(&changed) {
        if !changed {
            untouched += 1;
            shifted += usize::from((was - now).abs() > 1.0);
        }
    }
    let reached: Vec<usize> = (0..before.len())
        .filter(|&at| (before[at] - expected[at]).abs() > 8.0)
        .collect();
    let stale = reached
        .iter()
        .filter(|&&at| (after[at] - before[at]).abs() < (after[at] - expected[at]).abs())
        .count();
    eprintln!(
        "settled: {shifted} of {untouched} untouched pixels changed; \
         {stale} of {} reached lean to the old picture",
        reached.len()
    );
    assert!(
        untouched > after.len() / 3,
        "much of the picture is untouched"
    );
    assert_eq!(
        shifted, 0,
        "pixels the drag did not reach keep their picture"
    );
    assert_eq!(stale, 0, "where the drag reached, the old picture is gone");
}

struct GridScene {
    block: GpuMesh,
    post: GpuMesh,
    particles: ParticleBatcher,
    eye: glam::Vec3,
    view_proj: glam::Mat4,
    shows_block: bool,
}

impl GridScene {
    const SIZE: (u32, u32) = (128, 96);
    const BLOCK: glam::Vec3 = glam::Vec3::new(0.0, 0.8, -6.0);

    fn new(line: [f32; 4], turn: f32) -> Option<(Gfx, Self)> {
        let (width, height) = Self::SIZE;
        let gfx = offscreen(width, height)?;
        gfx.set_temporal_accumulation(true);
        if !gfx.temporal.enabled() {
            eprintln!("skipping: this process does not resolve temporally");
            return None;
        }
        gfx.set_screen_space(false);
        let (vertices, indices) = mesh::cuboid(glam::Vec3::ONE);
        let cube = Geometry::new(&gfx, &vertices, &indices);
        let particles = ParticleBatcher::new(cube.clone());
        let block = GpuMesh::new(
            &gfx,
            cube.clone(),
            None,
            [0.8, 0.1, 0.1, 1.0],
            [1.0; 2],
            false,
            0,
        );
        let post = GpuMesh::new(&gfx, cube, None, [0.7, 0.7, 0.7, 1.0], [1.0; 2], false, 0);
        post.write_model(
            &gfx,
            glam::Mat4::from_scale_rotation_translation(
                glam::Vec3::new(0.05, 2.0, 0.05),
                glam::Quat::IDENTITY,
                glam::Vec3::new(-1.7, 1.0, -7.0),
            ),
        );
        let eye = glam::Vec3::new(0.3, 2.0, 0.0);
        gfx.set_overlay_grid(Some(crate::render::overlay::OverlayGrid {
            eye,
            reach: 80.0,
            minor: line,
            major: line,
            axis_x: line,
            axis_z: line,
            hole: None,
        }));
        let view_proj = perspective_reverse_z(1.0, width as f32 / height as f32, 0.1, 100.0)
            * glam::camera::rh::view::look_at_mat4(
                eye,
                glam::Vec3::new(0.0, 0.0, -6.0),
                glam::Vec3::Y,
            );
        let scene = Self {
            block,
            post,
            particles,
            eye,
            view_proj,
            shows_block: true,
        };
        scene.place_block(&gfx, Self::BLOCK, turn);
        Some((gfx, scene))
    }

    fn place_block(&self, gfx: &Gfx, at: glam::Vec3, turn: f32) {
        self.block.write_model(
            gfx,
            glam::Mat4::from_scale_rotation_translation(
                glam::Vec3::splat(1.6),
                glam::Quat::from_rotation_y(turn),
                at,
            ),
        );
    }

    fn draw(&self, gfx: &mut Gfx, changed: bool) -> Vec<u8> {
        self.draw_with(gfx, &camera_at(self.view_proj), changed)
    }

    fn draw_with(&self, gfx: &mut Gfx, camera: &CameraUniforms, changed: bool) -> Vec<u8> {
        gfx.note_world_change(changed);
        write_frame(gfx, camera);
        let meshes = [&self.block, &self.post];
        let shown = if self.shows_block {
            &meshes[..]
        } else {
            &meshes[1..]
        };
        gfx.render(
            shown.iter().copied(),
            None,
            &self.particles,
            &GuiRenderData::default(),
            self.eye,
            self.view_proj,
            effects::PostProcess::default(),
            None,
        )
        .expect("offscreen frame")
        .expect("pixels")
    }

    fn settle_drawing(&self, gfx: &mut Gfx) -> Vec<u8> {
        let mut last = self.draw(gfx, false);
        while gfx.temporal_settling() {
            last = self.draw(gfx, false);
        }
        last
    }

    fn settle_warm(&self, gfx: &mut Gfx) {
        let camera = camera_at(self.view_proj);
        gfx.set_offscreen_readback(false);
        let draw_warm = |gfx: &mut Gfx| {
            gfx.note_world_change(false);
            write_frame(gfx, &camera);
            let meshes = [&self.block, &self.post];
            let shown = if self.shows_block {
                &meshes[..]
            } else {
                &meshes[1..]
            };
            gfx.render(
                shown.iter().copied(),
                None,
                &self.particles,
                &GuiRenderData::default(),
                self.eye,
                self.view_proj,
                effects::PostProcess::default(),
                None,
            )
            .expect("offscreen frame");
        };
        draw_warm(gfx);
        while gfx.temporal_settling() {
            draw_warm(gfx);
        }
        gfx.set_offscreen_readback(true);
    }

    fn settle(&self, gfx: &mut Gfx) -> Vec<u8> {
        gfx.set_temporal_hold(false);
        self.settle_warm(gfx);
        gfx.set_temporal_hold(true);
        let held = self.draw(gfx, false);
        gfx.set_temporal_hold(false);
        held
    }
}

#[test]
fn unheld_frames_preserve_grid_visibility() {
    let Some((mut gfx, scene)) = GridScene::new([0.30, 0.32, 0.36, 0.6], 0.3) else {
        return;
    };
    let settled = scene.settle(&mut gfx);
    let mut frames = vec![scene.draw(&mut gfx, true)];
    while gfx.temporal_settling() {
        frames.push(scene.draw(&mut gfx, false));
    }
    gfx.set_temporal_hold(true);
    frames.push(scene.draw(&mut gfx, false));

    let pixels = settled.len() / 4;
    let mut stepped = vec![false; pixels];
    let mut furthest = 0_u8;
    for frame in &frames {
        for (index, (was, now)) in settled
            .as_chunks::<4>()
            .0
            .iter()
            .zip(frame.as_chunks::<4>().0)
            .enumerate()
        {
            let step = (0..3)
                .map(|channel| was[channel].abs_diff(now[channel]))
                .max()
                .unwrap_or(0);
            furthest = furthest.max(step);
            stepped[index] |= step > 1;
        }
    }
    let stepped = stepped.iter().filter(|&&stepped| stepped).count();
    eprintln!(
        "{} frames: {stepped} of {pixels} pixels stepped by more than a level, by up to {furthest}",
        frames.len()
    );
    assert!(
        stepped <= 2,
        "the grid comes and goes: {stepped} pixels step, by up to {furthest}"
    );
}

#[test]
fn grid_follows_edits_at_once() {
    let Some((mut gfx, mut scene)) = GridScene::new([0.0, 1.0, 0.0, 1.0], 0.0) else {
        return;
    };
    let green = |pixel: &[u8; 4]| pixel[1] > 160 && pixel[0] < 90;
    let reddish = |pixel: &[u8; 4]| u16::from(pixel[0]) > u16::from(pixel[1]) + 60;
    let with_block = scene.settle(&mut gfx);
    let (width, height) = (GridScene::SIZE.0 as i32, GridScene::SIZE.1 as i32);
    let pixels = with_block.as_chunks::<4>().0;
    let inside: Vec<usize> = (0..pixels.len())
        .filter(|&index| {
            let (x, y) = (index as i32 % width, index as i32 / width);
            (-2..=2).all(|dy| {
                (-2..=2).all(|dx| {
                    let (nx, ny) = (x + dx, y + dy);
                    (0..width).contains(&nx)
                        && (0..height).contains(&ny)
                        && reddish(&pixels[(ny * width + nx) as usize])
                })
            })
        })
        .collect();
    let showing = |frame: &[u8]| -> usize {
        let pixels = frame.as_chunks::<4>().0;
        inside
            .iter()
            .filter(|&&index| green(&pixels[index]))
            .count()
    };

    scene.shows_block = false;
    let taken = scene.draw(&mut gfx, true);
    let bare = scene.settle(&mut gfx);
    let lines = showing(&bare);
    let shown_at_once = showing(&taken);

    scene.shows_block = true;
    let put_back = showing(&scene.draw(&mut gfx, true));
    scene.settle(&mut gfx);

    let step = glam::Vec3::new(0.25, 0.0, 0.0);
    for index in (1..=4).chain((0..4).rev()) {
        scene.place_block(&gfx, GridScene::BLOCK + step * index as f32, 0.0);
        scene.draw(&mut gfx, true);
    }
    let dragged_back = showing(&scene.draw(&mut gfx, true));
    eprintln!(
        "{} pixels inside the block, {lines} on the grid's lines: taken away {shown_at_once} show \
         them; put back {put_back} do; dragged off and back {dragged_back} do",
        inside.len()
    );
    assert!(
        inside.len() > 200 && lines > 20,
        "the scene shows too little"
    );
    assert_eq!(
        shown_at_once, lines,
        "the grid shows late where the block was taken away"
    );
    assert_eq!(put_back, 0, "the grid shows through the block put back");
    assert_eq!(
        dragged_back, 0,
        "the grid shows through the block dragged back"
    );
}

#[test]
fn pulsing_light_is_followed_frame_by_frame() {
    let lit = |frame: usize| 1.0 + 0.2 * (std::f32::consts::TAU * frame as f32 / 40.0).sin();
    let pulse = |holds: bool| -> Option<(Vec<u8>, Vec<Vec<u8>>)> {
        let (mut gfx, scene) = GridScene::new([0.0; 4], 0.3)?;
        let settled = if holds {
            scene.settle(&mut gfx)
        } else {
            scene.settle_drawing(&mut gfx)
        };
        let frames = (0..80)
            .map(|frame| {
                let mut camera = camera_at(scene.view_proj);
                camera.ambient = [lit(frame), lit(frame), lit(frame), 0.0];
                camera.indoor_ambient = camera.ambient;
                scene.draw_with(&mut gfx, &camera, true)
            })
            .collect();
        Some((settled, frames))
    };
    let Some((settled, held)) = pulse(true) else {
        return;
    };
    let (_, drawn) = pulse(false).expect("renderer");
    let largest = |frames: &[Vec<u8>], index: usize| -> u8 {
        frames[JITTER.len()..]
            .windows(2)
            .map(|pair| {
                let (was, now) = (
                    pair[0].as_chunks::<4>().0[index],
                    pair[1].as_chunks::<4>().0[index],
                );
                (0..3)
                    .map(|channel| was[channel].abs_diff(now[channel]))
                    .max()
                    .unwrap_or(0)
            })
            .max()
            .unwrap_or(0)
    };
    let first = settled.as_chunks::<4>().0;
    let block: Vec<usize> = (0..first.len())
        .filter(|&index| first[index][0] > 120 && first[index][2] < 100)
        .collect();
    let mut stepped = 0;
    let mut furthest = 0;
    for &index in &block {
        let more = largest(&held, index).saturating_sub(largest(&drawn, index));
        furthest = furthest.max(more);
        stepped += usize::from(more > 2);
    }
    eprintln!(
        "{} block pixels: {stepped} stepped more than 2 levels further than drawn without holding, by up to {furthest}",
        block.len()
    );
    assert!(block.len() > 300, "the block shows too little");
    assert!(
        stepped == 0,
        "the light steps: {stepped} pixels, by up to {furthest}"
    );
}

fn assert_unheld_frames_keep_the_settled_picture(screen_space: bool, moved_per_mille: usize) {
    let at = glam::Vec3::new(-1.5, 0.8, -5.0);
    let Some((mut gfx, scene)) = EditedDetail::new(at, 1.0, screen_space) else {
        return;
    };
    let held = scene.settle(&mut gfx, 1.0);
    let frames = scene.unheld(&mut gfx, 1.0);
    let mut moved = vec![false; held.len()];
    let mut furthest = 0.0_f32;
    for frame in &frames {
        for ((was, now), moved) in held.iter().zip(frame).zip(&mut moved) {
            let step = (was - now).abs();
            furthest = furthest.max(step);
            *moved |= step > 1.0;
        }
    }
    let moved = moved.iter().filter(|moved| **moved).count();
    let last = frames.last().expect("frames");
    let after = held
        .iter()
        .zip(last)
        .filter(|(a, b)| (*a - *b).abs() > 1.0)
        .count();
    eprintln!(
        "{} frames: {moved} of {} pixels stepped by more than a level, by up to {furthest}; \
         {after} differ once held again",
        frames.len(),
        held.len()
    );
    assert!(
        moved * 1000 <= held.len() * moved_per_mille,
        "drawing on shows: {moved} pixels stepped, by up to {furthest}"
    );
}

#[test]
fn unheld_frames_preserve_converged_image() {
    assert_unheld_frames_keep_the_settled_picture(false, 1);
}

#[test]
fn unheld_frames_preserve_screen_space_lighting() {
    assert_unheld_frames_keep_the_settled_picture(true, 1);
}

#[test]
fn edit_keeps_untouched_pixels() {
    assert_edit_keeps_untouched_pixels(false, 1, 1.0, 0);
}

#[test]
fn screen_space_lighting_preserves_most_unedited_pixels() {
    assert_edit_keeps_untouched_pixels(true, 10, 2.0, 2);
}

#[test]
fn slight_recolor_arrives() {
    assert_slight_edit_arrives(|scene, gfx| scene.tint(gfx, 0.95), 0.95, 1.0);
}

#[test]
fn slight_light_change_arrives() {
    assert_slight_edit_arrives(|_, _| {}, 1.0, 0.985);
}

fn assert_slight_edit_arrives(
    apply: impl FnOnce(&mut EditedDetail, &Gfx),
    tint: f32,
    ambient: f32,
) {
    let at = glam::Vec3::new(-1.5, 0.8, -5.0);
    let Some((mut gfx, mut scene)) = EditedDetail::new(at, 1.0, true) else {
        return;
    };
    let before = scene.settle(&mut gfx, 1.0);
    let after = scene.edit(&mut gfx, ambient, apply);
    let Some(expected) = EditedDetail::reference(at, tint, ambient, true) else {
        return;
    };
    let reached: Vec<usize> = (0..before.len())
        .filter(|&at| (before[at] - expected[at]).abs() >= 1.0)
        .collect();
    let mean_off = |picture: &[f32]| {
        reached
            .iter()
            .map(|&at| picture[at] - expected[at])
            .sum::<f32>()
            / reached.len() as f32
    };
    let (width, height) = (EditedDetail::SIZE.0 as usize, EditedDetail::SIZE.1 as usize);
    let (mut flat, mut stale) = (0, 0);
    for &at in &reached {
        let (x, y) = (at % width, at / width);
        if x == 0 || y == 0 || x == width - 1 || y == height - 1 {
            continue;
        }
        let around = (y - 1..=y + 1).flat_map(|ny| (x - 1..=x + 1).map(move |nx| ny * width + nx));
        let (low, high) = around.fold((f32::MAX, f32::MIN), |(low, high), index| {
            (low.min(expected[index]), high.max(expected[index]))
        });
        if high - low <= 1.5 {
            flat += 1;
            stale += usize::from((after[at] - expected[at]).abs() > 1.0);
        }
    }
    let (edited_by, left) = (mean_off(&before), mean_off(&after));
    eprintln!(
        "{} pixels reached, on average {edited_by:.3} off before and {left:.3} after; \
         {stale} of {flat} flat ones off by more than 1",
        reached.len()
    );
    assert!(
        reached.len() > 500,
        "the edit shows: {} pixels",
        reached.len()
    );
    assert!(
        left.abs() <= 0.1 * edited_by.abs(),
        "the picture still shows what was there before: {left:.3} of {edited_by:.3}"
    );
    assert!(flat > 100, "the edit shows on flat ground: {flat} pixels");
    assert_eq!(stale, 0, "flat ground takes the edit");
}

#[test]
fn moving_bar_leaves_no_trail_on_still_wall() {
    let size = (128, 96);
    let frames = 48;
    let sweep = |bar_from: Option<u32>| -> Option<Vec<f32>> {
        let mut gfx = offscreen(size.0, size.1)?;
        gfx.set_temporal_accumulation(true);
        if !gfx.temporal.enabled() {
            eprintln!("skipping: this process does not resolve temporally");
            return None;
        }
        gfx.set_screen_space(false);
        let (vertices, indices) = mesh::cuboid(glam::Vec3::ONE);
        let cube = Geometry::new(&gfx, &vertices, &indices);
        let particles = ParticleBatcher::new(cube.clone());
        let wall = GpuMesh::new(
            &gfx,
            cube.clone(),
            None,
            [0.3, 0.3, 0.3, 1.0],
            [1.0; 2],
            false,
            0,
        );
        wall.write_model(
            &gfx,
            glam::Mat4::from_scale_rotation_translation(
                glam::Vec3::new(80.0, 80.0, 1.0),
                glam::Quat::IDENTITY,
                glam::Vec3::new(0.0, 0.0, -12.0),
            ),
        );
        let bar = GpuMesh::new(&gfx, cube, None, [1.0; 4], [1.0; 2], false, 0);
        let (width, height) = size;
        let view_proj = perspective_reverse_z(1.0, width as f32 / height as f32, 0.1, 100.0)
            * glam::camera::rh::view::look_at_mat4(glam::Vec3::ZERO, -glam::Vec3::Z, glam::Vec3::Y);
        let mut pixels = Vec::new();
        for frame in 0..frames {
            write_frame(&gfx, &camera_at(view_proj));
            bar.write_model(
                &gfx,
                glam::Mat4::from_scale_rotation_translation(
                    glam::Vec3::new(0.3, 8.0, 0.3),
                    glam::Quat::from_rotation_z(0.05),
                    glam::Vec3::new(-3.5 + 0.12 * frame as f32, 0.0, -6.0),
                ),
            );
            let with_bar = bar_from.is_some_and(|first| frame >= first);
            if bar_from == Some(frame) && frame > 0 {
                gfx.reset_temporal_history();
            }
            let meshes: &[&GpuMesh] = if with_bar { &[&wall, &bar] } else { &[&wall] };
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
        Some(
            pixels
                .as_chunks::<4>()
                .0
                .iter()
                .map(|pixel| {
                    (f32::from(pixel[0]) + f32::from(pixel[1]) + f32::from(pixel[2])) / 3.0
                })
                .collect(),
        )
    };
    let (Some(swept), Some(wall), Some(placed)) =
        (sweep(Some(0)), sweep(None), sweep(Some(frames - 1)))
    else {
        return;
    };
    let (width, height) = size;
    let mut worst = 0.0f32;
    for y in height / 4..height * 3 / 4 {
        let row = |pixels: &[f32], x: u32| pixels[(y * width + x) as usize];
        let Some(left) = (0..width).find(|&x| row(&placed, x) > row(&wall, x) + 50.0) else {
            continue;
        };
        for x in left.saturating_sub(24)..left.saturating_sub(3) {
            worst = worst.max((row(&swept, x) - row(&wall, x)).abs());
        }
    }
    eprintln!("behind the bar: the picture differs from the wall by up to {worst:.1}");
    assert!(
        worst <= 6.0,
        "the bar leaves a trail: behind it the wall is off by {worst:.1}"
    );
}

#[derive(Clone, Copy)]
struct PostRow {
    posts: u32,
    width: f32,
    spacing: f32,
    step: f32,
}

fn sweep_post_shadows(
    size: (u32, u32),
    frames: u32,
    row: PostRow,
    moving: bool,
) -> Option<Vec<f32>> {
    let mut gfx = offscreen(size.0, size.1)?;
    gfx.set_temporal_accumulation(true);
    if !gfx.temporal.enabled() {
        eprintln!("skipping: this process does not resolve temporally");
        return None;
    }
    gfx.set_screen_space(false);
    let (vertices, indices) = mesh::cuboid(glam::Vec3::ONE);
    let cube = Geometry::new(&gfx, &vertices, &indices);
    let particles = ParticleBatcher::new(cube.clone());
    let floor = GpuMesh::new(
        &gfx,
        cube.clone(),
        None,
        [0.6, 0.6, 0.6, 1.0],
        [1.0; 2],
        false,
        0,
    );
    floor.write_model(
        &gfx,
        glam::Mat4::from_scale_rotation_translation(
            glam::Vec3::new(80.0, 1.0, 80.0),
            glam::Quat::IDENTITY,
            glam::Vec3::new(0.0, -0.5, 0.0),
        ),
    );
    let posts: Vec<GpuMesh> = (0..row.posts)
        .map(|_| GpuMesh::new(&gfx, cube.clone(), None, [1.0; 4], [1.0; 2], false, 0))
        .collect();
    let (width, height) = size;
    let eye = glam::Vec3::new(0.0, 8.0, 0.0);
    let view_proj = perspective_reverse_z(1.0, width as f32 / height as f32, 0.1, 100.0)
        * glam::camera::rh::view::look_at_mat4(eye, glam::Vec3::ZERO, -glam::Vec3::Z);
    let sun = glam::Vec3::new(0.0, 1.0, 1.0).normalize();
    let light = glam::camera::rh::proj::directx::orthographic(-40.0, 40.0, -40.0, 40.0, 0.1, 80.0)
        * glam::camera::rh::view::look_at_mat4(sun * 40.0, glam::Vec3::ZERO, glam::Vec3::Y);
    let mut camera = camera_at(view_proj);
    camera.cascade_view_proj = [light.to_cols_array_2d(); SHADOW_CASCADES];
    camera.camera_pos = eye.extend(gfx.shadow_resolution()).to_array();
    camera.sun_dir = sun.extend(1.0).to_array();
    camera.ambient = [0.3, 0.3, 0.3, 1.0];
    camera.indoor_ambient = camera.ambient;
    camera.key_color = [0.7, 0.7, 0.7, 1.0];
    camera.lighting_params = [0.0, 0.5, 0.0, 0.0];
    camera.local_meta = [0.0, 1000.0, 0.0, 0.0];
    let mut pixels = Vec::new();
    for frame in 0..frames {
        write_frame(&gfx, &camera);
        let at = if moving { frame } else { frames - 1 };
        for (index, post) in posts.iter().enumerate() {
            post.write_model(
                &gfx,
                glam::Mat4::from_scale_rotation_translation(
                    glam::Vec3::new(row.width, 4.0, row.width),
                    glam::Quat::IDENTITY,
                    glam::Vec3::new(
                        -4.0 - row.spacing * index as f32 + row.step * at as f32,
                        2.0,
                        2.5,
                    ),
                ),
            );
        }
        pixels = gfx
            .render(
                std::iter::once(&floor).chain(posts.iter()),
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
    Some(
        pixels
            .as_chunks::<4>()
            .0
            .iter()
            .map(|pixel| (f32::from(pixel[0]) + f32::from(pixel[1]) + f32::from(pixel[2])) / 3.0)
            .collect(),
    )
}

#[test]
fn moving_shadow_leaves_no_trail_on_still_floor() {
    let size = (128, 96);
    let frames = 48;
    let row = PostRow {
        posts: 1,
        width: 0.5,
        spacing: 0.0,
        step: 0.15,
    };
    let (Some(swept), Some(settled)) = (
        sweep_post_shadows(size, frames, row, true),
        sweep_post_shadows(size, frames, row, false),
    ) else {
        return;
    };
    let (width, height) = size;
    let lit = settled[(4 * width + 4) as usize];
    let mut worst = 0.0f32;
    let mut rows = 0;
    for y in 0..height {
        let row = |pixels: &[f32], x: u32| pixels[(y * width + x) as usize];
        let Some(left) = (0..width).find(|&x| row(&settled, x) < lit - 20.0) else {
            continue;
        };
        rows += 1;
        for x in left.saturating_sub(32)..left.saturating_sub(6) {
            worst = worst.max((row(&swept, x) - row(&settled, x)).abs());
        }
    }
    eprintln!("behind the shadow, in {rows} rows: the floor is off by up to {worst:.1}");
    assert!(rows > 8, "the post casts a shadow across the floor");
    assert!(
        worst <= 6.0,
        "the shadow leaves a trail: behind it the floor is off by {worst:.1}"
    );
}

#[test]
fn repeated_shadows_do_not_accumulate_as_detail() {
    let size = (128, 96);
    let frames = 150;
    let row = PostRow {
        posts: 12,
        width: 1.0,
        spacing: 4.0,
        step: 0.2,
    };
    let (Some(swept), Some(settled)) = (
        sweep_post_shadows(size, frames, row, true),
        sweep_post_shadows(size, frames, row, false),
    ) else {
        return;
    };
    let (width, height) = size;
    let lit = settled[(4 * width + 4) as usize];
    let dark = |pixels: &[f32], x: u32, y: u32| pixels[(y * width + x) as usize] < lit - 20.0;
    let mut cores = 0;
    let mut stale = 0;
    for y in 0..height {
        for x in 3..width - 3 {
            if !(x - 2..=x + 2).all(|near| dark(&settled, near, y)) {
                continue;
            }
            cores += 1;
            let index = (y * width + x) as usize;
            if swept[index] - settled[index] > 12.0 {
                stale += 1;
            }
        }
    }
    eprintln!("inside the passing shadows: {stale} of {cores} pixels show the lit floor");
    assert!(cores > 200, "the posts cast shadows across the floor");
    assert!(
        stale * 100 <= cores * 4,
        "{stale} of {cores} pixels inside the passing shadows hold the lit floor"
    );
}

#[test]
#[ignore = "a benchmark: prints the temporal resolve's GPU time"]
fn temporal_resolve_cost() {
    use crate::render::schedule::Pass;
    for (size, step) in [(1920, 1080), (2560, 1440), (3840, 2160)]
        .into_iter()
        .flat_map(|size| {
            [
                (size, glam::Vec3::new(0.02, 0.01, 0.0)),
                (size, glam::Vec3::ZERO),
            ]
        })
    {
        let Some(mut gfx) = offscreen(size.0, size.1) else {
            return;
        };
        gfx.set_temporal_accumulation(true);
        let detail = FineDetail::new(&gfx, size, 0.02, 1.0, DETAIL_APART);
        let mut samples = Vec::new();
        for frame in 0..90 {
            detail.draw(&mut gfx, step * frame as f32);
            let _ = gfx.device.poll(wgpu::PollType::wait_indefinitely());
            if frame >= 20
                && let Some(timings) = gfx.gpu_pass_timings()
            {
                samples.push(timings.pass_ms[Pass::TemporalResolve.index()]);
            }
        }
        if samples.is_empty() {
            eprintln!("skipping: this adapter cannot time passes");
            return;
        }
        let median = percentile(samples.clone(), 0.5);
        let high = percentile(samples, 0.95);
        eprintln!(
            "temporal resolve at {}x{}, moving {:.2} m a frame: median {median:.3} ms, 95th percentile {high:.3} ms",
            size.0,
            size.1,
            step.length()
        );
    }
}

#[test]
fn history_reset_displays_new_view_immediately() {
    use crate::render::graph::{Contract, RenderGraphBuilder, Resource};
    use crate::render::tests::render_graph::Through;
    use std::sync::Arc;
    use std::sync::atomic::{AtomicUsize, Ordering};

    let (width, height) = (64, 48);
    let draw = |frames_before_cut: usize, resets: Option<Arc<AtomicUsize>>| -> Option<Vec<u8>> {
        let mut gfx = offscreen(width, height)?;
        gfx.set_temporal_accumulation(true);
        if !gfx.temporal.enabled() {
            eprintln!("skipping: this process does not resolve temporally");
            return None;
        }
        gfx.set_screen_space(false);
        if let Some(resets) = &resets {
            let mut graph = RenderGraphBuilder::new();
            let mut keeper = Through::new("keeper");
            keeper.resets = resets.clone();
            graph
                .add(keeper, Contract::modifies(Resource::Display).history())
                .unwrap();
            gfx.set_render_graph(graph.compile().unwrap());
        }
        let (vertices, indices) = mesh::cuboid(glam::Vec3::ONE);
        let cube = Geometry::new(&gfx, &vertices, &indices);
        let particles = ParticleBatcher::new(cube.clone());
        let wall = |color: [f32; 4], z: f32| {
            let wall = GpuMesh::new(&gfx, cube.clone(), None, color, [1.0; 2], false, 0);
            wall.write_model(
                &gfx,
                glam::Mat4::from_scale_rotation_translation(
                    glam::Vec3::new(60.0, 60.0, 1.0),
                    glam::Quat::IDENTITY,
                    glam::Vec3::new(0.0, 0.0, z),
                ),
            );
            wall
        };
        let red = wall([0.9, 0.1, 0.1, 1.0], -8.0);
        let green = wall([0.1, 0.9, 0.1, 1.0], 8.0);
        let projection = perspective_reverse_z(1.0, width as f32 / height as f32, 0.1, 100.0);
        let frame = |gfx: &mut Gfx, forward: glam::Vec3| {
            let view_proj = projection
                * glam::camera::rh::view::look_at_mat4(glam::Vec3::ZERO, forward, glam::Vec3::Y);
            write_frame(gfx, &camera_at(view_proj));
            gfx.render(
                [&red, &green].into_iter(),
                None,
                &particles,
                &GuiRenderData::default(),
                glam::Vec3::ZERO,
                view_proj,
                effects::PostProcess::default(),
                None,
            )
            .expect("offscreen frame")
        };
        for _ in 0..frames_before_cut {
            frame(&mut gfx, -glam::Vec3::Z);
        }
        if frames_before_cut > 0 {
            gfx.reset_temporal_history();
        }
        frame(&mut gfx, glam::Vec3::Z)
    };
    let resets = Arc::new(AtomicUsize::new(0));
    let (Some(after_cut), Some(fresh)) = (draw(30, Some(resets.clone())), draw(0, None)) else {
        return;
    };
    let worst = after_cut
        .iter()
        .zip(&fresh)
        .map(|(a, b)| a.abs_diff(*b))
        .max()
        .unwrap_or(0);
    assert!(
        worst <= 6,
        "the frame after the cut differs from a fresh first frame by {worst}/255"
    );
    let centre = ((height / 2 * width + width / 2) * 4) as usize;
    assert!(
        after_cut[centre + 1] > after_cut[centre] + 100,
        "the new view is the green wall: {:?}",
        &after_cut[centre..centre + 3]
    );
    assert_eq!(
        resets.load(Ordering::SeqCst),
        1,
        "the game's pass forgot its history with the engine's"
    );
}

#[test]
fn moved_view_rect_leaves_no_trail() {
    const SIZE: (u32, u32) = (160, 64);
    struct Scene {
        wall: GpuMesh,
        block: GpuMesh,
        particles: ParticleBatcher,
    }
    let scene = |gfx: &Gfx| {
        let (vertices, indices) = mesh::cuboid(glam::Vec3::ONE);
        let cube = Geometry::new(gfx, &vertices, &indices);
        let placed = |color: [f32; 4], scale: glam::Vec3, at: glam::Vec3| {
            let mesh = GpuMesh::new(gfx, cube.clone(), None, color, [1.0; 2], false, 0);
            mesh.write_model(
                gfx,
                glam::Mat4::from_scale_rotation_translation(scale, glam::Quat::IDENTITY, at),
            );
            mesh
        };
        Scene {
            wall: placed(
                [0.05, 0.05, 0.05, 1.0],
                glam::Vec3::new(80.0, 80.0, 1.0),
                glam::Vec3::new(0.0, 0.0, -12.0),
            ),
            block: placed(
                [0.9, 0.9, 0.9, 1.0],
                glam::Vec3::splat(1.2),
                glam::Vec3::new(0.0, 0.0, -10.9),
            ),
            particles: ParticleBatcher::new(cube.clone()),
        }
    };
    let draw = |gfx: &mut Gfx, scene: &Scene, rect: [f32; 4], block: bool| -> Vec<f32> {
        gfx.set_world_viewport(Some(rect));
        let view_proj = perspective_reverse_z(1.0, rect[2] / rect[3], 0.1, 100.0)
            * glam::camera::rh::view::look_at_mat4(glam::Vec3::ZERO, -glam::Vec3::Z, glam::Vec3::Y);
        write_frame(gfx, &camera_at(view_proj));
        let meshes = [&scene.wall, &scene.block];
        let pixels = gfx
            .render(
                meshes.into_iter().take(if block { 2 } else { 1 }),
                None,
                &scene.particles,
                &GuiRenderData::default(),
                glam::Vec3::ZERO,
                view_proj,
                effects::PostProcess::default(),
                None,
            )
            .expect("offscreen frame")
            .expect("pixels");
        pixels
            .as_chunks::<4>()
            .0
            .iter()
            .map(|pixel| (f32::from(pixel[0]) + f32::from(pixel[1]) + f32::from(pixel[2])) / 3.0)
            .collect()
    };
    let Some(mut gfx) = offscreen(SIZE.0, SIZE.1) else {
        return;
    };
    gfx.set_temporal_accumulation(true);
    gfx.set_screen_space(true);
    if !gfx.temporal.enabled() {
        eprintln!("skipping: this process does not resolve temporally");
        return;
    }
    let Some(mut fresh) = offscreen(SIZE.0, SIZE.1) else {
        return;
    };
    fresh.set_screen_space(true);
    let (ours, theirs) = (scene(&gfx), scene(&fresh));
    let mut rect = [0.0, 0.0, 112.0, 64.0];
    gfx.set_temporal_hold(false);
    for _ in 0..40 {
        gfx.note_world_change(false);
        draw(&mut gfx, &ours, rect, true);
    }
    gfx.set_temporal_hold(true);
    let mut trail = 0;
    for _ in 0..12 {
        rect[0] += 4.0;
        rect[2] -= 4.0;
        gfx.note_world_change(false);
        let frame = draw(&mut gfx, &ours, rect, true);
        let expected = draw(&mut fresh, &theirs, rect, true);
        let near_block =
            near_differences(SIZE, &expected, &draw(&mut fresh, &theirs, rect, false), 2);
        trail += (0..frame.len())
            .filter(|&at| {
                let x = (at as u32 % SIZE.0) as f32;
                x >= rect[0] && x < rect[0] + rect[2] && !near_block[at]
            })
            .filter(|&at| (frame[at] - expected[at]).abs() > 24.0)
            .count();
    }
    assert_eq!(trail, 0, "wall pixels show the block where it was");
}
