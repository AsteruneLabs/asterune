use asterune_game_protocol::WaterLook;

use crate::render::buffers;
use crate::render::gfx::Gfx;
use asterune_runtime::world::water::waves::{OCEAN_SIZE, PATCH_SIZES, Sea, spectrum};
use glam::{Vec2, Vec3};

const N: usize = OCEAN_SIZE as usize;

fn read_layer(gfx: &Gfx, layer: u32) -> Vec<[f32; 4]> {
    let row_bytes = OCEAN_SIZE * 8;
    let readback = buffers::readback(
        &gfx.device,
        "ocean_readback",
        u64::from(row_bytes * OCEAN_SIZE),
    );
    let mut encoder = gfx
        .device
        .create_command_encoder(&wgpu::CommandEncoderDescriptor { label: None });
    encoder.copy_texture_to_buffer(
        wgpu::TexelCopyTextureInfo {
            texture: &gfx.water.ocean.texture,
            mip_level: 0,
            origin: wgpu::Origin3d {
                x: 0,
                y: 0,
                z: layer,
            },
            aspect: wgpu::TextureAspect::All,
        },
        wgpu::TexelCopyBufferInfo {
            buffer: &readback,
            layout: wgpu::TexelCopyBufferLayout {
                offset: 0,
                bytes_per_row: Some(row_bytes),
                rows_per_image: Some(OCEAN_SIZE),
            },
        },
        wgpu::Extent3d {
            width: OCEAN_SIZE,
            height: OCEAN_SIZE,
            depth_or_array_layers: 1,
        },
    );
    gfx.queue.submit(Some(encoder.finish()));
    readback.slice(..).map_async(wgpu::MapMode::Read, |_| {});
    let _ = gfx.device.poll(wgpu::PollType::wait_indefinitely());
    let bytes = readback
        .slice(..)
        .get_mapped_range()
        .expect("ocean texels must map");
    let halves: &[u16] = bytemuck::cast_slice(&bytes);
    let f = |bits: u16| half::f16::from_bits(bits).to_f32();
    halves.as_chunks::<4>().0.iter().map(|t| t.map(f)).collect()
}

fn sea_at(look: WaterLook, seconds: f64) -> Sea {
    let mut sea = Sea::default();
    sea.advance(seconds, f32::INFINITY, std::iter::once(look), Vec3::ZERO);
    sea
}

fn make_waves(gfx: &Gfx, sea: &Sea) {
    gfx.water.ocean.update(&gfx.queue, sea);
    gfx.water.ocean.pending.set(true);
    let mut encoder = gfx
        .device
        .create_command_encoder(&wgpu::CommandEncoderDescriptor { label: None });
    gfx.water.ocean.run(&mut encoder);
    gfx.queue.submit(Some(encoder.finish()));
}

fn quick(wave_size: f32) -> WaterLook {
    WaterLook {
        wave_size,
        wave_speed: 10.0,
        ..Default::default()
    }
}

fn correlation(a: &[f32], b: &[f32]) -> f32 {
    let mean = |v: &[f32]| v.iter().sum::<f32>() / v.len() as f32;
    let (ma, mb) = (mean(a), mean(b));
    let (mut ab, mut aa, mut bb) = (0.0, 0.0, 0.0);
    for (x, y) in a.iter().zip(b) {
        ab += (x - ma) * (y - mb);
        aa += (x - ma) * (x - ma);
        bb += (y - mb) * (y - mb);
    }
    ab / (aa * bb).sqrt().max(1e-12)
}

#[test]
fn ocean_waves_have_spectrum_and_consistent_slopes() {
    let Ok(gfx) = Gfx::new_offscreen(64, 64) else {
        eprintln!("skipping ocean test: no compatible GPU adapter");
        return;
    };
    let wave_size = 0.5;
    make_waves(&gfx, &sea_at(quick(wave_size), 37.25));
    let displacement = read_layer(&gfx, 0);
    let slopes = read_layer(&gfx, 3);

    let heights: Vec<f32> = displacement.iter().map(|t| t[1]).collect();
    let mean = heights.iter().sum::<f32>() / heights.len() as f32;
    let deviation =
        (heights.iter().map(|h| (h - mean).powi(2)).sum::<f32>() / heights.len() as f32).sqrt();
    let sigma = spectrum(wave_size, &WaterLook::default()).height_sigma;
    assert!(mean.abs() < sigma * 0.2, "the sea level moved: mean {mean}");
    assert!(
        deviation > sigma * 0.6 && deviation < sigma * 1.3,
        "swell height deviation {deviation}, spectrum's {sigma}"
    );
    assert!(
        displacement.iter().flatten().all(|v| v.is_finite()),
        "the transform made a NaN"
    );

    let texel = PATCH_SIZES[0] / OCEAN_SIZE as f32;
    let at = |x: usize, z: usize| heights[(z % N) * N + (x % N)];
    let mut finite_x = Vec::with_capacity(N * N);
    let mut finite_z = Vec::with_capacity(N * N);
    for z in 0..N {
        for x in 0..N {
            finite_x.push((at(x + 1, z) - at(x + N - 1, z)) / (2.0 * texel));
            finite_z.push((at(x, z + 1) - at(x, z + N - 1)) / (2.0 * texel));
        }
    }
    let slope_x: Vec<f32> = slopes.iter().map(|t| t[0]).collect();
    let slope_z: Vec<f32> = slopes.iter().map(|t| t[1]).collect();
    let cx = correlation(&finite_x, &slope_x);
    let cz = correlation(&finite_z, &slope_z);
    assert!(
        cx > 0.9 && cz > 0.9,
        "slopes against heights: x {cx}, z {cz}"
    );

    let stretch: Vec<f32> = slopes.iter().map(|t| t[2] + t[3]).collect();
    let pinch = correlation(&heights, &stretch);
    assert!(pinch < -0.3, "crests must be the compressed part: {pinch}");

    make_waves(&gfx, &sea_at(quick(0.0), 12.0));
    let calm = read_layer(&gfx, 4);
    let ripple = calm
        .iter()
        .map(|t| t[0].abs().max(t[1].abs()))
        .fold(0.0, f32::max);
    assert!(ripple > 0.01, "still water lost its ripples");

    make_waves(&gfx, &sea_at(quick(wave_size), 37.75));
    let later = read_layer(&gfx, 0);
    let moved = later
        .iter()
        .zip(&displacement)
        .filter(|(a, b)| (a[1] - b[1]).abs() > sigma * 0.05)
        .count();
    assert!(moved > N * N / 4, "half a second later the sea stood still");
}

#[test]
fn buoyancy_height_matches_rendered_waves() {
    let Ok(gfx) = Gfx::new_offscreen(64, 64) else {
        eprintln!("skipping ocean test: no compatible GPU adapter");
        return;
    };
    let look = WaterLook {
        wave_direction: [0.3, 0.0, -0.9],
        ..quick(0.3)
    };
    let mut sea = sea_at(look, 41.5);
    make_waves(&gfx, &sea);
    let drawn = read_layer(&gfx, 0);
    let waves = sea.on(&look).expect("a rough sea lifts what floats");
    let texel = PATCH_SIZES[0] / OCEAN_SIZE as f32;
    let (mut found, mut expected) = (Vec::new(), Vec::new());
    for z in (0..N).step_by(8) {
        for x in (0..N).step_by(8) {
            let [across, height, down, _] = drawn[z * N + x];
            let rest = (Vec2::new(x as f32, z as f32) + 0.5) * texel;
            found.push(waves.lift(rest + Vec2::new(across, down), 100.0));
            expected.push(height);
        }
    }
    let deviation = |of: &dyn Fn(usize) -> f32| {
        let sum: f32 = (0..found.len()).map(|index| of(index).powi(2)).sum();
        (sum / found.len() as f32).sqrt()
    };
    let off = deviation(&|index| found[index] - expected[index]);
    let high = deviation(&|index| expected[index]);
    assert!(high > 0.2, "{high}");
    assert!(off < high * 0.1, "{off} off waves of {high}");
}
