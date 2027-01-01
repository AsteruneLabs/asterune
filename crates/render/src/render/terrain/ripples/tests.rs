use super::*;

const FRAME: f32 = 1.0 / 60.0;

struct Pond {
    gfx: crate::render::Gfx,
    ripples: Ripples,
}

impl Pond {
    fn new() -> Option<Self> {
        let gfx = crate::render::Gfx::new_offscreen(8, 8).ok()?;
        let ripples = Ripples::new(&gfx.device, &Waterside::new(&gfx.device));
        Some(Self { gfx, ripples })
    }

    fn step(&self, eye: Vec3, stirs: &[Stir]) {
        self.ripples.stir(&self.gfx.queue, eye, FRAME, stirs);
        let mut encoder = self.gfx.device.create_command_encoder(&Default::default());
        self.ripples.run(&mut encoder);
        self.gfx.queue.submit(Some(encoder.finish()));
    }

    fn heights(&self) -> impl Fn(f32, f32) -> f32 {
        let [left, top, scale, there] = self.ripples.place();
        assert_eq!(there, 1.0);
        let buffer = buffers::readback(&self.gfx.device, "ripples", u64::from(SIDE * SIDE * 8));
        let mut encoder = self.gfx.device.create_command_encoder(&Default::default());
        encoder.copy_texture_to_buffer(
            self.ripples.kept.as_image_copy(),
            wgpu::TexelCopyBufferInfo {
                buffer: &buffer,
                layout: wgpu::TexelCopyBufferLayout {
                    offset: 0,
                    bytes_per_row: Some(SIDE * 8),
                    rows_per_image: None,
                },
            },
            self.ripples.kept.size(),
        );
        self.gfx.queue.submit(Some(encoder.finish()));
        buffer.slice(..).map_async(wgpu::MapMode::Read, |_| {});
        let _ = self.gfx.device.poll(wgpu::PollType::wait_indefinitely());
        let bytes = buffer.slice(..).get_mapped_range().expect("it is mapped");
        let halves: Vec<[u16; 4]> = bytemuck::pod_collect_to_vec(&bytes);
        move |x, z| {
            let texel = |at: f32, corner: f32| ((at - corner) * scale * SIDE as f32) as usize;
            let index = texel(z, top) * SIDE as usize + texel(x, left);
            crate::render::lighting::probes::f16_to_f32(halves[index][0])
        }
    }
}

fn drop_at(at: [f32; 2]) -> Stir {
    Stir {
        before: at,
        now: at,
        deep: [0.0, 0.5],
        radius: 0.5,
        ..Stir::default()
    }
}

#[test]
fn impact_ripple_expands_and_decays() {
    let Some(pond) = Pond::new() else {
        return;
    };
    pond.step(Vec3::ZERO, &[drop_at([0.0, 0.0])]);
    let highest = |heights: &dyn Fn(f32, f32) -> f32, from: f32, to: f32| {
        let steps = ((to - from) / CELL) as i32;
        let along = (0..steps).map(|step| heights(from + step as f32 * CELL, 0.1).abs());
        along.fold(0.0f32, f32::max)
    };
    assert!(highest(&pond.heights(), 4.0, 12.0) < 1e-4);
    for _ in 0..120 {
        pond.step(Vec3::ZERO, &[]);
    }
    let heights = pond.heights();
    assert!(highest(&heights, 4.0, 6.5) > 0.004);
    assert!(highest(&heights, 7.0, 12.0) < 0.002);
    for (x, z) in [(5.1, 0.1), (3.6, 3.6)] {
        let round = [
            heights(x, z),
            heights(-x, z),
            heights(x, -z),
            heights(-z, x),
        ];
        let (low, high) = round.iter().fold((f32::MAX, f32::MIN), |(low, high), at| {
            (low.min(*at), high.max(*at))
        });
        assert!(high - low < 0.004, "{round:?} round ({x}, {z})");
    }
    for _ in 0..600 {
        pond.step(Vec3::ZERO, &[]);
    }
    assert!(highest(&pond.heights(), -20.0, 20.0) < 0.003);
}

#[test]
fn waves_remain_world_aligned_during_camera_motion() {
    let (Some(still), Some(moved)) = (Pond::new(), Pond::new()) else {
        return;
    };
    for step in 0..40 {
        let stirs = [drop_at([2.0, 1.0])];
        let stirs = if step == 0 { &stirs[..] } else { &[] };
        still.step(Vec3::ZERO, stirs);
        moved.step(
            Vec3::new(step as f32 * 0.13, 0.0, step as f32 * -0.07),
            stirs,
        );
    }
    let (still, moved) = (still.heights(), moved.heights());
    let mut most = 0.0f32;
    for (x, z) in [(2.1, 1.1), (3.1, 1.1), (3.6, 1.1), (2.1, 2.6), (0.6, 0.1)] {
        most = most.max(still(x, z).abs());
        assert!((still(x, z) - moved(x, z)).abs() < 1e-3, "at ({x}, {z})");
    }
    assert!(most > 0.005, "there is something to compare");
}

#[test]
fn wake_trails_objects_faster_than_waves() {
    let Some(pond) = Pond::new() else {
        return;
    };
    let speed = 8.0;
    let at = |step: i32| -10.0 + step as f32 * FRAME * speed;
    for step in 1..=150 {
        let boat = Stir {
            before: [at(step - 1), 0.0],
            now: [at(step), 0.0],
            along: [1.5, 0.0],
            deep: [0.5; 2],
            radius: 0.8,
            ..Stir::default()
        };
        pond.step(Vec3::ZERO, &[boat]);
    }
    let heights = pond.heights();
    let row = |z: f32| {
        let along = (0..80).map(|step| -12.0 + step as f32 * CELL);
        along.map(|x| heights(x, z).abs()).fold(0.0f32, f32::max)
    };
    assert!(heights(11.0, 6.0).abs() < 1e-3);
    assert!(row(3.0) > 0.01, "{}", row(3.0));
}
