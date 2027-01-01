use crate::mesh;
use crate::render::depth::perspective_reverse_z;
use crate::render::effects;
use crate::render::frame::held_world::STEADY_FRAMES;
use crate::render::geometry::mesh::{Geometry, GpuMesh};
use crate::render::gfx::Gfx;
use crate::render::gui::GuiRenderData;
use crate::render::particles::particle_batch::ParticleBatcher;

use super::temporal::{camera_at, offscreen, write_frame};

fn held(gfx: &Gfx) -> usize {
    gfx.held_world.held_frames.get()
}

#[test]
fn unchanged_world_reuses_frame() {
    let Some(mut gfx) = offscreen(64, 48) else {
        return;
    };
    gfx.set_temporal_accumulation(false);
    let (vertices, indices) = mesh::cuboid(glam::Vec3::ONE);
    let cube = Geometry::new(&gfx, &vertices, &indices);
    let particles = ParticleBatcher::new(cube.clone());
    let mesh = GpuMesh::new(&gfx, cube, None, [0.9, 0.2, 0.1, 1.0], [1.0; 2], false, 0);
    let place = |gfx: &Gfx, x: f32| {
        mesh.write_model(
            gfx,
            glam::Mat4::from_rotation_translation(
                glam::Quat::from_rotation_y(0.4),
                glam::Vec3::new(x, 0.0, -4.0),
            ),
        );
    };
    place(&gfx, 0.0);
    let projection = perspective_reverse_z(1.0, 64.0 / 48.0, 0.1, 100.0);
    let frame = |gfx: &mut Gfx, view: glam::Mat4| {
        let camera = camera_at(projection * view);
        write_frame(gfx, &camera);
        gfx.allow_held_world(true);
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
    let still = glam::Mat4::IDENTITY;
    let mut drawn = Vec::new();
    for _ in 0..STEADY_FRAMES {
        drawn = frame(&mut gfx, still);
    }
    assert_eq!(held(&gfx), 0, "drawn until it has stayed the same a while");
    let first = frame(&mut gfx, still);
    assert_eq!(held(&gfx), 1, "then held");
    assert_eq!(first, drawn, "the held picture is the one drawn");
    assert!(
        first.chunks(4).any(|pixel| pixel[0] > pixel[2] + 40),
        "and shows the cube"
    );
    assert_eq!(frame(&mut gfx, still), drawn);
    assert_eq!(held(&gfx), 2);

    place(&gfx, 1.5);
    gfx.note_world_change(true);
    let moved = frame(&mut gfx, still);
    assert_eq!(held(&gfx), 2);
    assert_ne!(moved, drawn, "the moved cube is drawn");

    for _ in 0..STEADY_FRAMES + 1 {
        frame(&mut gfx, still);
    }
    let before = held(&gfx);
    assert!(before > 2, "held again once steady");
    frame(
        &mut gfx,
        glam::Mat4::from_translation(glam::Vec3::new(0.3, 0.0, 0.0)),
    );
    assert_eq!(held(&gfx), before, "a new view is drawn");

    for _ in 0..STEADY_FRAMES + 1 {
        frame(&mut gfx, still);
    }
    let before = held(&gfx);
    let camera = camera_at(projection * still);
    write_frame(&gfx, &camera);
    gfx.allow_held_world(false);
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
    .unwrap();
    assert_eq!(held(&gfx), before);
}

#[test]
fn held_frames_keep_batched_parts() {
    let Some(mut gfx) = offscreen(64, 48) else {
        return;
    };
    if !gfx
        .device
        .features()
        .contains(wgpu::Features::INDIRECT_FIRST_INSTANCE)
    {
        return;
    }
    gfx.set_temporal_accumulation(false);
    let (vertices, indices) = mesh::cuboid(glam::Vec3::splat(0.2));
    let particles = ParticleBatcher::new(Geometry::new(&gfx, &vertices, &indices));
    let parts: Vec<GpuMesh> = (0..200)
        .map(|index| {
            let mut part = GpuMesh::new(
                &gfx,
                Geometry::new(&gfx, &vertices, &indices),
                None,
                [0.8, 0.3, 0.2, 1.0],
                [1.0; 2],
                false,
                0,
            );
            part.static_shadow = true;
            part.write_model(
                &gfx,
                glam::Mat4::from_translation(glam::Vec3::new(
                    (index % 20) as f32 * 0.3 - 3.0,
                    (index / 20) as f32 * 0.3 - 1.5,
                    -6.0,
                )),
            );
            part
        })
        .collect();
    let projection = perspective_reverse_z(1.0, 64.0 / 48.0, 0.1, 100.0);
    let frame = |gfx: &mut Gfx| {
        let camera = camera_at(projection);
        write_frame(gfx, &camera);
        gfx.allow_held_world(true);
        gfx.render(
            parts.iter(),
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
    for _ in 0..STEADY_FRAMES {
        frame(&mut gfx);
    }
    let batched = gfx.multi_draw_stats().0;
    assert_eq!(batched, 200, "every part batched");
    frame(&mut gfx);
    frame(&mut gfx);
    assert!(held(&gfx) >= 2, "held");
    assert_eq!(gfx.multi_draw_stats().0, 200, "still batched while held");
}

#[test]
fn live_reflection_probes_are_captured_before_holding() {
    use crate::render::lighting::light_probes::{ReflectionProbeDescription, UPDATE_ALWAYS};
    let Some(mut gfx) = offscreen(64, 48) else {
        return;
    };
    if crate::settings::current().profile().reflection_probe_faces == 0 {
        eprintln!("skipping: this preset captures no probes");
        return;
    }
    gfx.set_temporal_accumulation(false);
    let (vertices, indices) = mesh::cuboid(glam::Vec3::ONE);
    let cube = Geometry::new(&gfx, &vertices, &indices);
    let particles = ParticleBatcher::new(cube.clone());
    let mesh = GpuMesh::new(&gfx, cube, None, [0.9, 0.2, 0.1, 1.0], [1.0; 2], false, 0);
    mesh.write_model(
        &gfx,
        glam::Mat4::from_translation(glam::Vec3::new(0.0, 0.0, -4.0)),
    );
    const PROBES: u64 = crate::render::lighting::probes::MAX_REFLECTION_PROBES as u64;
    gfx.set_reflection_probes(
        (0..PROBES)
            .map(|index| ReflectionProbeDescription {
                id: index + 1,
                position: glam::Vec3::new(
                    (index % 8) as f32 * 0.4 - 1.4,
                    (index / 8) as f32 * 0.4 - 0.6,
                    -6.0,
                ),
                rotation: glam::Quat::IDENTITY,
                size: glam::Vec3::splat(0.4),
                blend_distance: 0.0,
                intensity: 1.0,
                parallax: false,
                update_mode: UPDATE_ALWAYS,
                projection_size: glam::Vec3::splat(0.4),
                projection_offset: glam::Vec3::ZERO,
                priority: 0,
                bake: None,
                baked_lighting: String::new(),
                bake_request: 0,
                reflection_only: false,
            })
            .collect(),
    );
    let projection = perspective_reverse_z(1.0, 64.0 / 48.0, 0.1, 100.0);
    let camera = camera_at(projection);
    let mut first_held = None;
    for frame in 0..600 {
        write_frame(&gfx, &camera);
        gfx.allow_held_world(true);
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
        if held(&gfx) > 0 {
            first_held = Some(frame);
            break;
        }
    }
    let first_held = first_held.expect("held once every probe was captured");
    let probes = &gfx.reflection_probes;
    assert!(
        probes.captures.get() >= probes.steady_from.get() + PROBES,
        "held at frame {first_held} with {} captures, {} when it was first steady",
        probes.captures.get(),
        probes.steady_from.get()
    );
}
