use super::temporal::{camera_at, offscreen, write_frame};
use crate::mesh;
use crate::render::depth::perspective_reverse_z;
use crate::render::effects;
use crate::render::geometry::mesh::{Geometry, GpuMesh};
use crate::render::gfx::Gfx;
use crate::render::gui::GuiRenderData;
use crate::render::particles::particle_batch::ParticleBatcher;

const SIZE: (u32, u32) = (128, 96);

static METHOD: std::sync::Mutex<()> = std::sync::Mutex::new(());

fn method_lock() -> std::sync::MutexGuard<'static, ()> {
    METHOD
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
}

/// Chooses the anti-aliasing for this test process.
fn choose(method: &str) {
    crate::settings::store("antiAliasing", serde_json::Value::from(method));
}

/// A bright slab, a little tilted, before a dark wall: its long edges are
/// a staircase without anti-aliasing.
struct Slab {
    meshes: Vec<GpuMesh>,
    particles: ParticleBatcher,
}

impl Slab {
    fn new(gfx: &Gfx) -> Self {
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
        let meshes = vec![
            placed(
                [0.05, 0.05, 0.05, 1.0],
                glam::Vec3::new(80.0, 80.0, 1.0),
                0.0,
                glam::Vec3::new(0.0, 0.0, -12.0),
            ),
            placed(
                [1.0; 4],
                glam::Vec3::new(2.5, 9.0, 0.2),
                0.12,
                glam::Vec3::new(0.0, 0.0, -6.0),
            ),
        ];
        Self { meshes, particles }
    }

    fn draw(&self, gfx: &mut Gfx, eye: glam::Vec3) -> Vec<f32> {
        let (width, height) = SIZE;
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
}

fn between(luma: &[f32]) -> usize {
    let dark = luma.iter().copied().fold(f32::MAX, f32::min);
    let bright = luma.iter().copied().fold(f32::MIN, f32::max);
    let margin = (bright - dark) / 6.0;
    luma.iter()
        .filter(|&&value| value > dark + margin && value < bright - margin)
        .count()
}

fn renderer() -> Option<Gfx> {
    let gfx = offscreen(SIZE.0, SIZE.1)?;
    gfx.set_temporal_accumulation(true);
    gfx.set_screen_space(false);
    Some(gfx)
}

fn assert_valid(gfx: &Gfx, scope: wgpu::ErrorScopeGuard) {
    let _ = gfx.device.poll(wgpu::PollType::wait_indefinitely());
    let error = pollster::block_on(scope.pop());
    assert!(
        error.is_none(),
        "the SMAA path failed validation: {error:?}"
    );
}

#[test]
fn smaa_smooths_slanted_edge() {
    let _method = method_lock();
    choose("off");
    let Some(mut gfx) = renderer() else { return };
    if asterune_env::ANTI_ALIASING.is_set() || crate::render::multisample::world_multisampled() {
        eprintln!("skipping: this process chooses its own anti-aliasing");
        return;
    }
    let slab = Slab::new(&gfx);
    let plain = between(&slab.draw(&mut gfx, glam::Vec3::ZERO));

    choose("smaa");
    assert_eq!(
        gfx.temporal.smaa_mode(),
        Some(false),
        "SMAA applies at once"
    );
    let scope = gfx.device.push_error_scope(wgpu::ErrorFilter::Validation);
    let smoothed = between(&slab.draw(&mut gfx, glam::Vec3::ZERO));
    assert_valid(&gfx, scope);
    assert!(
        smoothed >= plain + SIZE.1 as usize,
        "SMAA leaves {smoothed} pixels between the wall and the slab, the plain picture {plain}"
    );
}

#[test]
fn smaa_t2x_settles_on_still_view() {
    let _method = method_lock();
    choose("smaa_t2x");
    let Some(mut gfx) = renderer() else { return };
    if gfx.temporal.smaa_mode() != Some(true) || crate::render::multisample::world_multisampled() {
        eprintln!("skipping: this process chooses its own anti-aliasing");
        return;
    }
    assert!(gfx.temporal.jitters(), "T2x jitters its frames");
    let slab = Slab::new(&gfx);
    let scope = gfx.device.push_error_scope(wgpu::ErrorFilter::Validation);
    let frames: Vec<Vec<f32>> = (0..6)
        .map(|_| slab.draw(&mut gfx, glam::Vec3::ZERO))
        .collect();
    assert_valid(&gfx, scope);
    assert!(gfx.temporal.smaa.has_resolved(), "the frames were resolved");
    let (last, before) = (&frames[5], &frames[4]);
    let moved = last
        .iter()
        .zip(before)
        .map(|(a, b)| (a - b).abs())
        .fold(0.0, f32::max);
    assert!(
        moved <= 3.0,
        "a still view changes by {moved} between frames"
    );
    assert!(
        between(last) >= SIZE.1 as usize,
        "T2x smooths the edge: {} pixels between",
        between(last)
    );
}

#[test]
fn smaa_t2x_leaves_no_trail_behind_moving_block() {
    let _method = method_lock();
    let (width, height) = SIZE;
    let slide = |with_block: bool| -> Option<Vec<f32>> {
        choose("smaa_t2x");
        let mut gfx = renderer()?;
        if gfx.temporal.smaa_mode() != Some(true)
            || crate::render::multisample::world_multisampled()
        {
            eprintln!("skipping: this process chooses its own anti-aliasing");
            return None;
        }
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
        let view_proj = projection
            * glam::camera::rh::view::look_at_mat4(glam::Vec3::ZERO, -glam::Vec3::Z, glam::Vec3::Y);
        let mut luma = Vec::new();
        for step in 0..16 {
            write_frame(&gfx, &camera_at(view_proj));
            block.write_model(
                &gfx,
                glam::Mat4::from_rotation_translation(
                    glam::Quat::from_rotation_z(std::f32::consts::FRAC_PI_4),
                    glam::Vec3::new(-3.0 + 0.4 * step as f32, 0.0, -5.0),
                ),
            );
            let meshes: &[&GpuMesh] = if with_block {
                &[&wall, &block]
            } else {
                &[&wall]
            };
            let pixels = gfx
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
            luma = pixels
                .as_chunks::<4>()
                .0
                .iter()
                .map(|pixel| f32::from(pixel[0]))
                .collect();
        }
        Some(luma)
    };
    let (Some(slid), Some(wall_alone)) = (slide(true), slide(false)) else {
        return;
    };
    let mut rows = 0;
    for y in 0..height {
        let at = |pixels: &[f32], x: u32| pixels[(y * width + x) as usize];
        let covered: Vec<u32> = (0..width)
            .filter(|&x| at(&slid, x) > at(&wall_alone, x) + 150.0)
            .collect();
        let Some(&left) = covered.first() else {
            continue;
        };
        rows += 1;
        for x in left.saturating_sub(12)..left.saturating_sub(3) {
            let difference = (at(&slid, x) - at(&wall_alone, x)).abs();
            assert!(
                difference <= 8.0,
                "at ({x}, {y}), behind the block from {left}: {} against the wall's {}",
                at(&slid, x),
                at(&wall_alone, x)
            );
        }
    }
    assert!(rows > 8, "the block crosses {rows} rows");
}

#[test]
fn msaa_taa_resolves_world_before_temporal_resolve() {
    let _method = method_lock();
    use crate::render::multisample::{sample_count, world_resolved, world_sample_count};
    use crate::settings::AntiAliasing;
    choose("msaa_taa");
    let Some(mut gfx) = renderer() else { return };
    if !world_resolved() {
        eprintln!("skipping: this process chooses its own anti-aliasing");
        return;
    }
    assert!(world_sample_count() > 1, "the world is multisampled");
    assert_eq!(sample_count(), 1, "and the scene after it is not");
    assert!(gfx.temporal.enabled(), "the temporal resolve runs on it");
    assert_eq!(
        gfx.anti_aliasing_in_force(),
        AntiAliasing::TemporalMultisample
    );
    gfx.set_screen_space(true);
    let slab = Slab::new(&gfx);
    let scope = gfx.device.push_error_scope(wgpu::ErrorFilter::Validation);
    let mut luma = Vec::new();
    for _ in 0..12 {
        luma = slab.draw(&mut gfx, glam::Vec3::ZERO);
    }
    assert_valid(&gfx, scope);
    assert!(gfx.temporal.history_valid.get(), "the frames were resolved");
    assert!(
        between(&luma) >= SIZE.1 as usize,
        "the edge is smoothed: {} pixels between",
        between(&luma)
    );

    if asterune_env::ANTI_ALIASING.is_set() {
        return;
    }
    choose("msaa");
    assert!(!gfx.temporal.enabled());
    assert_eq!(gfx.anti_aliasing_in_force(), AntiAliasing::Multisample);
    let scope = gfx.device.push_error_scope(wgpu::ErrorFilter::Validation);
    slab.draw(&mut gfx, glam::Vec3::ZERO);
    assert_valid(&gfx, scope);
}

#[test]
fn viewmodel_pieces_hide_each_other_under_msaa_taa() {
    let _method = method_lock();
    choose("msaa_taa");
    let Some(gfx) = offscreen(64, 64) else { return };
    if !crate::render::multisample::world_resolved() {
        eprintln!("skipping: this process chooses its own anti-aliasing");
        return;
    }
    super::materials::viewmodel_cutouts_case(gfx);
}

#[test]
#[ignore = "a benchmark: prints each pass's GPU time"]
fn anti_aliasing_cost() {
    use crate::render::schedule::{Pass, frame_order};
    let size = (2560, 1440);
    let Some(mut gfx) = offscreen(size.0, size.1) else {
        return;
    };
    gfx.set_temporal_accumulation(true);
    let (vertices, indices) = mesh::cuboid(glam::Vec3::ONE);
    let cube = Geometry::new(&gfx, &vertices, &indices);
    let particles = ParticleBatcher::new(cube.clone());
    let mut meshes = Vec::new();
    let mut place = |color: [f32; 4], scale: glam::Vec3, angle: f32, at: glam::Vec3| {
        let mesh = GpuMesh::new(&gfx, cube.clone(), None, color, [1.0; 2], false, 0);
        mesh.write_model(
            &gfx,
            glam::Mat4::from_scale_rotation_translation(
                scale,
                glam::Quat::from_rotation_z(angle),
                at,
            ),
        );
        meshes.push(mesh);
    };
    place(
        [0.3, 0.3, 0.3, 1.0],
        glam::Vec3::new(80.0, 6.0, 1.0),
        0.0,
        glam::Vec3::new(0.0, -1.0, -14.0),
    );
    for index in 0..60 {
        let shade = 0.2 + 0.8 * (index % 5) as f32 / 4.0;
        place(
            [shade, 0.6, 1.0 - shade, 1.0],
            glam::Vec3::new(0.05 + 0.02 * (index % 4) as f32, 9.0, 0.3),
            0.05 * index as f32,
            glam::Vec3::new(-6.0 + index as f32 * 0.2, 0.0, -6.0 - (index % 7) as f32),
        );
    }
    let mut samples: Vec<[f32; Pass::COUNT]> = Vec::new();
    let mut totals = Vec::new();
    for frame in 0..120 {
        let eye = glam::Vec3::new(0.03, 0.01, 0.0) * frame as f32;
        let view_proj = perspective_reverse_z(1.0, size.0 as f32 / size.1 as f32, 0.1, 100.0)
            * glam::camera::rh::view::look_at_mat4(eye, eye - glam::Vec3::Z, glam::Vec3::Y);
        write_frame(&gfx, &camera_at(view_proj));
        gfx.render(
            meshes.iter(),
            None,
            &particles,
            &GuiRenderData::default(),
            eye,
            view_proj,
            effects::PostProcess::default(),
            None,
        )
        .expect("offscreen frame");
        let _ = gfx.device.poll(wgpu::PollType::wait_indefinitely());
        if frame >= 30
            && let Some(timings) = gfx.gpu_pass_timings()
        {
            samples.push(timings.pass_ms);
            totals.push(timings.total_ms());
        }
    }
    if samples.is_empty() {
        eprintln!("skipping: this adapter cannot time passes");
        return;
    }
    let median = |mut values: Vec<f32>| {
        values.sort_by(f32::total_cmp);
        values[values.len() / 2]
    };
    eprintln!(
        "{:?} at {}x{}",
        gfx.anti_aliasing_in_force(),
        size.0,
        size.1
    );
    for &pass in frame_order() {
        let ms = median(samples.iter().map(|frame| frame[pass.index()]).collect());
        if ms >= 0.005 {
            eprintln!("  {:<24} {ms:.3} ms", pass.label());
        }
    }
    eprintln!("  {:<24} {:.3} ms", "total", median(totals));
}
