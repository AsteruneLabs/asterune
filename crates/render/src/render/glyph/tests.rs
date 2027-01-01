use asterune_text::{GuiFontFace, TextStyle, layout_text};

use crate::render::buffers;
use crate::render::glyph::atlas::{
    GLYPH_ATLAS_SIZE, GlyphAtlas, GlyphEntry, phase_count, quantize_position,
};
use crate::render::gpu_lease::GpuLease;

fn test_device() -> Option<(wgpu::Device, wgpu::Queue, GpuLease)> {
    let lease = GpuLease::acquire();
    let instance = wgpu::Instance::new(wgpu::InstanceDescriptor::new_without_display_handle());
    let adapter = pollster::block_on(instance.request_adapter(&wgpu::RequestAdapterOptions {
        apply_limit_buckets: false,
        power_preference: wgpu::PowerPreference::LowPower,
        compatible_surface: None,
        force_fallback_adapter: false,
    }))
    .ok()?;
    pollster::block_on(adapter.request_device(&wgpu::DeviceDescriptor {
        experimental_features: Default::default(),
        trace: wgpu::Trace::Off,
        label: Some("glyph_test_device"),
        required_features: wgpu::Features::empty(),
        required_limits: wgpu::Limits::downlevel_defaults().using_resolution(adapter.limits()),
        memory_hints: wgpu::MemoryHints::default(),
        default_queue: Default::default(),
    }))
    .ok()
    .map(|(device, queue)| (device, queue, lease))
}

#[test]
fn pen_position_quantizes_to_nearest_phase() {
    assert_eq!(phase_count(13), 4);
    assert_eq!(phase_count(32), 2);
    assert_eq!(phase_count(96), 1);

    assert_eq!(quantize_position(10.0, 13), (10.0, 0));
    assert_eq!(quantize_position(10.24, 13), (10.0, 1));
    assert_eq!(quantize_position(10.5, 13), (10.0, 2));
    assert_eq!(quantize_position(10.8, 13), (10.0, 3));
    assert_eq!(quantize_position(10.95, 13), (11.0, 0));
    assert_eq!(quantize_position(10.4, 32), (10.0, 1));
    assert_eq!(quantize_position(10.2, 32), (10.0, 0));
    assert_eq!(quantize_position(10.6, 96), (11.0, 0));
}

#[test]
fn glyph_phases_rasterized_separately() {
    let Some((device, queue, _lease)) = test_device() else {
        return;
    };
    let mut atlas = GlyphAtlas::new(&device, &queue).unwrap();
    let face = GuiFontFace::DEFAULT;
    let glyph = layout_text("n", TextStyle::new(face, 13), None).lines[0].glyphs[0].glyph_id;
    let entries: Vec<GlyphEntry> = (0..4)
        .map(|phase| atlas.get_glyph(&queue, face, glyph, 13, phase).unwrap())
        .collect();
    assert_eq!(atlas.cached_glyph_count(), 4);
    for (index, entry) in entries.iter().enumerate() {
        for other in &entries[index + 1..] {
            assert_ne!(entry.uv_rect, other.uv_rect);
        }
    }
    assert!(entries[3].size[0] >= entries[0].size[0]);
}

#[test]
fn quantized_positions_within_eighth_pixel() {
    let style = TextStyle::new(GuiFontFace::DEFAULT, 13);
    let layout = layout_text("iiiiiiiiiiiiiiii", style, None);
    for origin in [0.0f32, 0.25, 0.5, 0.7, 100.0, 100.5] {
        let mut previous: Option<f32> = None;
        for glyph in &layout.lines[0].glyphs {
            let exact = origin + glyph.x;
            let (whole, phase) = quantize_position(exact, style.font_size);
            let placed = whole + f32::from(phase) / f32::from(phase_count(style.font_size));
            assert!(
                (placed - exact).abs() <= 0.125 + 1e-4,
                "{exact} was placed at {placed}"
            );
            if let Some(previous) = previous {
                let gap = placed - previous;
                assert!(
                    (gap - 3.25).abs() <= 0.25 + 1e-4,
                    "gap of {gap} between two `i`s"
                );
            }
            previous = Some(placed);
        }
    }
}

#[test]
fn blank_glyph_cached_as_empty() {
    let Some((device, queue, _lease)) = test_device() else {
        return;
    };
    let mut atlas = GlyphAtlas::new(&device, &queue).unwrap();
    let face = GuiFontFace::DEFAULT;
    let space = layout_text(" ", TextStyle::new(face, 13), None).lines[0].glyphs[0].glyph_id;
    let entry = atlas.get_glyph(&queue, face, space, 13, 0).unwrap();
    assert_eq!(entry.size, [0.0, 0.0]);
    assert_eq!(atlas.cached_glyph_count(), 1);
    atlas.get_glyph(&queue, face, space, 13, 0).unwrap();
    assert_eq!(atlas.cached_glyph_count(), 1);
}

#[test]
fn glyph_coverage_uploaded_to_texture() {
    let Some((device, queue, _lease)) = test_device() else {
        return;
    };
    let mut atlas = GlyphAtlas::new(&device, &queue).unwrap();
    let face = GuiFontFace::DEFAULT;
    let m = layout_text("M", TextStyle::new(face, 18), None).lines[0].glyphs[0].glyph_id;
    let glyph = atlas.get_glyph(&queue, face, m, 18, 0).unwrap();
    let width = glyph.size[0] as u32;
    let height = glyph.size[1] as u32;
    let origin = wgpu::Origin3d {
        x: (glyph.uv_rect[0] * GLYPH_ATLAS_SIZE as f32).round() as u32,
        y: (glyph.uv_rect[1] * GLYPH_ATLAS_SIZE as f32).round() as u32,
        z: 0,
    };
    let readback = buffers::readback(&device, "glyph_atlas_readback", 256 * height as u64);
    let mut encoder = device.create_command_encoder(&Default::default());
    encoder.copy_texture_to_buffer(
        wgpu::TexelCopyTextureInfo {
            texture: &atlas.texture,
            mip_level: 0,
            origin,
            aspect: wgpu::TextureAspect::All,
        },
        wgpu::TexelCopyBufferInfo {
            buffer: &readback,
            layout: wgpu::TexelCopyBufferLayout {
                offset: 0,
                bytes_per_row: Some(256),
                rows_per_image: Some(height),
            },
        },
        wgpu::Extent3d {
            width,
            height,
            depth_or_array_layers: 1,
        },
    );
    queue.submit([encoder.finish()]);
    let slice = readback.slice(..);
    let (sender, receiver) = std::sync::mpsc::channel();
    slice.map_async(wgpu::MapMode::Read, move |result| {
        sender.send(result).unwrap()
    });
    let _ = device.poll(wgpu::PollType::wait_indefinitely());
    receiver.recv().unwrap().unwrap();
    assert!(
        slice
            .get_mapped_range()
            .expect("buffer readback must be mapped")
            .iter()
            .any(|coverage| *coverage > 0)
    );
}

#[test]
fn fallback_fonts_rasterize_scripts() {
    let Some((device, queue, _lease)) = test_device() else {
        return;
    };
    let mut atlas = GlyphAtlas::new(&device, &queue).unwrap();
    for text in ["مرحبا", "שלום", "日本語", "한국어", "汉字", "漢字"] {
        let layout = layout_text(text, TextStyle::new(GuiFontFace::Regular, 18), None);
        for glyph in &layout.lines[0].glyphs {
            assert!(
                glyph.font.face().is_none(),
                "{text} is drawn by a fallback font"
            );
            let entry = atlas
                .get_glyph(&queue, glyph.font, glyph.glyph_id, 18, 0)
                .unwrap();
            assert!(
                entry.size[0] > 0.0 && entry.size[1] > 0.0,
                "{text}: glyph {} drew nothing",
                glyph.glyph_id
            );
        }
    }
}
