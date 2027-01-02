use asterune_runtime::gui::{GuiClipRect, TextXAlignment, TextYAlignment};
use asterune_text as text_metrics;
use asterune_text::rich_text;
use asterune_text::{FaceSpec, GuiFontFace, TextStyle};

use crate::render::buffers;
use crate::render::glyph::{GlyphAtlas, WHITE_UV_RECT, vector};
use crate::render::gpu_lease::GpuLease;
use crate::render::gui::expand::{
    expand_render_data, prepare_instances, render_gui_sequence_to_rgba, render_gui_to_rgba,
    retain_visible_text_layouts, text_layout_key,
};
use crate::render::gui::pipeline::{GuiPipeline, ScissorRect, TextLayoutKey};
use crate::render::gui::types::{
    GuiGradient, GuiGradientKind, GuiGradientStop, GuiQuad, GuiRenderData, GuiRichRun, GuiStroke,
    GuiSurface, GuiTextRun,
};

#[test]
fn contained_clips_batch_without_widening_partial_or_rotated_quads() {
    let quads: Vec<_> = (0..1000)
        .map(|i| GuiQuad {
            clip_rect: Some(GuiClipRect {
                x: i as f32,
                y: 0.0,
                w: 10.0,
                h: 10.0,
            }),
            ..GuiQuad::new([i as f32 + 2.0, 2.0, 4.0, 4.0], [1.0; 4])
        })
        .collect();
    let prepared = prepare_instances(&quads, &[], (1100, 100), &[]);
    assert_eq!(prepared.instances.len(), 1000);
    assert_eq!(prepared.batches.len(), 1);
    assert_eq!(prepared.batches[0].instance_count, 1000);
    {
        let mut quad = quads[0];
        quad.surface = GuiSurface::Shape {
            stroke: GuiStroke::default(),
        };
        quad.rotation_degrees = 45.0;
        assert_eq!(
            prepare_instances(&[quad], &[], (1100, 100), &[]).batches[0]
                .scissor
                .w,
            10
        );
        quad.rotation_degrees = 0.0;
        quad.rect[0] = 0.0;
        assert_eq!(
            prepare_instances(&[quad], &[], (1100, 100), &[]).batches[0]
                .scissor
                .w,
            10
        );
        quad.rect[0] = -1.0;
        assert_eq!(
            prepare_instances(&[quad], &[], (1100, 100), &[]).batches[0]
                .scissor
                .w,
            10
        );
    }
}

#[test]
fn batched_glyph_clipping_matches_scissor_reference_pixels() {
    use crate::render::gui::expand::render_gui_sequence_with_clipping;
    let mut data = GuiRenderData::default();
    for i in 0..36 {
        let x = (i % 6) as f32 * 24.0;
        let y = (i / 6) as f32 * 20.0;
        data.text_runs.push(GuiTextRun {
            effect: None,
            after_quad: 0,
            rect: [x - 7.0, y - 4.0, 72.0, 28.0],
            text: "Wgjyp AM".into(),
            style: TextStyle::new(GuiFontFace::Regular, 18),
            color: [0.9, 0.7, 0.4, 0.65],
            rich: None,
            max_visible: None,
            wrapped: false,
            x_alignment: TextXAlignment::Left,
            y_alignment: TextYAlignment::Top,
            rotation_degrees: if i % 5 == 0 { 19.0 } else { 0.0 },
            rotation_origin: [x + 10.0, y + 8.0],
            clip_rect: Some(GuiClipRect {
                x: x + 0.2,
                y: y + 0.7,
                w: 20.3,
                h: 16.0,
            }),
            gradient: None,
            clip_mask: None,
            transform: None,
        });
    }
    let frames = [data];
    let optimized =
        render_gui_sequence_with_clipping(&frames, (192, 128), [0.05, 0.1, 0.2, 1.0], true)
            .expect("GPU adapter")
            .0
            .remove(0);
    let reference =
        render_gui_sequence_with_clipping(&frames, (192, 128), [0.05, 0.1, 0.2, 1.0], false)
            .expect("GPU adapter")
            .0
            .remove(0);
    assert!(
        optimized
            .iter()
            .zip(&reference)
            .all(|(a, b)| a.abs_diff(*b) <= 1),
        "clipping must retain glyph UVs, blending, rotation and painter order"
    );
}

#[test]
fn sparse_uploads_match_full_after_resize_and_empty_frames() {
    use crate::render::gui::expand::render_gui_sequence_with_clipping;
    let base = GuiRenderData {
        quads: (0..500)
            .map(|i| {
                GuiQuad::new(
                    [(i % 32) as f32 * 8.0, (i / 32) as f32 * 8.0, 8.0, 8.0],
                    [0.1, 0.8, 0.2, 1.0],
                )
            })
            .collect(),
        ..Default::default()
    };
    let mut changed = base.clone();
    for i in [0, 3, 256, 498, 499] {
        changed.quads[i].color = [0.9, 0.1, 0.7, 0.6];
    }
    let mut small = changed.clone();
    small.quads.truncate(250);
    let mut large = base.clone();
    large.quads.extend_from_slice(&changed.quads);
    let frames = [
        GuiRenderData::default(),
        base.clone(),
        changed.clone(),
        small,
        large,
        base,
        GuiRenderData::default(),
        changed,
    ];
    let optimized =
        render_gui_sequence_with_clipping(&frames, (256, 128), [0.0, 0.0, 0.0, 1.0], true)
            .expect("GPU adapter")
            .0;
    let reference =
        render_gui_sequence_with_clipping(&frames, (256, 128), [0.0, 0.0, 0.0, 1.0], false)
            .expect("GPU adapter")
            .0;
    assert_eq!(
        optimized, reference,
        "retained GPU instance pages must match fresh uploads"
    );
}

#[test]
fn clipping_splits_batches_and_rejects_empty_regions() {
    let clip = Some(GuiClipRect {
        x: 10.2,
        y: 20.2,
        w: 30.2,
        h: 40.2,
    });
    let mut data = GuiRenderData {
        effects: Vec::new(),
        shaders: Default::default(),
        quads: vec![
            GuiQuad::new([0.0, 0.0, 10.0, 10.0], [1.0; 4]),
            GuiQuad {
                clip_rect: clip,
                ..GuiQuad::new([0.0, 0.0, 10.0, 10.0], [1.0; 4])
            },
            GuiQuad {
                clip_rect: clip,
                ..GuiQuad::new([0.0, 0.0, 10.0, 10.0], [1.0; 4])
            },
            GuiQuad {
                clip_rect: Some(GuiClipRect {
                    x: 2.0,
                    y: 2.0,
                    w: 0.0,
                    h: 4.0,
                }),
                ..GuiQuad::new([0.0, 0.0, 10.0, 10.0], [1.0; 4])
            },
        ]
        .into(),
        gradients: Vec::new(),
        text_runs: Vec::new().into(),
        scene_views: Vec::new(),
        images: Vec::new(),
        paths: Vec::new(),
    };
    for quad in &mut data.quads {
        quad.surface = GuiSurface::Shape {
            stroke: GuiStroke::default(),
        };
    }
    let prepared = prepare_instances(&data.quads, &data.gradients, (100, 100), &[]);
    let (instances, batches) = (prepared.instances, prepared.batches);
    assert_eq!(instances.len(), 3);
    assert_eq!(batches.len(), 2);
    assert_eq!(batches[1].instance_count, 2);
    assert_eq!(
        batches[1].scissor,
        ScissorRect {
            x: 10,
            y: 20,
            w: 30,
            h: 40
        }
    );
}

#[test]
fn text_run_alignment() {
    let _lease = GpuLease::acquire();
    let instance = wgpu::Instance::new(wgpu::InstanceDescriptor::new_without_display_handle());
    let Ok(adapter) = pollster::block_on(instance.request_adapter(&wgpu::RequestAdapterOptions {
        apply_limit_buckets: false,
        power_preference: wgpu::PowerPreference::LowPower,
        compatible_surface: None,
        force_fallback_adapter: false,
    })) else {
        return;
    };
    let (device, queue) = pollster::block_on(adapter.request_device(&wgpu::DeviceDescriptor {
        experimental_features: Default::default(),
        trace: wgpu::Trace::Off,
        label: Some("gui_text_alignment_device"),
        required_features: wgpu::Features::empty(),
        required_limits: wgpu::Limits::downlevel_defaults().using_resolution(adapter.limits()),
        memory_hints: wgpu::MemoryHints::default(),
        default_queue: Default::default(),
    }))
    .unwrap();
    let mut atlas = GlyphAtlas::new(&device, &queue).unwrap();
    let style = TextStyle::new(GuiFontFace::DEFAULT, 18);
    let measured = text_metrics::layout_text("Align", style, None);
    let glyph_count = measured.lines[0]
        .glyphs
        .iter()
        .filter(|glyph| !glyph.character.is_whitespace())
        .count();
    let base_run = GuiTextRun {
        effect: None,
        gradient: None,
        after_quad: 0,
        rect: [10.0, 20.0, 200.0, 60.0],
        text: "Align".to_owned(),
        style,
        max_visible: None,
        rich: None,
        clip_mask: None,
        color: [1.0; 4],
        wrapped: false,
        x_alignment: TextXAlignment::Center,
        y_alignment: TextYAlignment::Center,
        rotation_degrees: 0.0,
        rotation_origin: [110.0, 50.0],
        clip_rect: None,
        transform: None,
    };
    let data = GuiRenderData {
        effects: Vec::new(),
        shaders: Default::default(),
        quads: Vec::new().into(),
        gradients: Vec::new(),
        text_runs: vec![
            base_run.clone(),
            GuiTextRun {
                x_alignment: TextXAlignment::Right,
                ..base_run
            },
        ]
        .into(),
        scene_views: Vec::new(),
        images: Vec::new(),
        paths: Vec::new(),
    };
    let quads = expand_render_data(&mut atlas, &queue, &data).unwrap();
    assert_eq!(quads.len(), glyph_count * 2);
    let center = quads[0].rect;
    let right = quads[glyph_count].rect;
    let slack = 200.0 - measured.bounds[0];
    assert!(
        (right[0] - center[0] - slack * 0.5).abs() <= 1.0,
        "centred at {}, right-aligned at {}, slack {slack}",
        center[0],
        right[0]
    );
    let baseline = (20.0 + (60.0 - measured.aligned_height) * 0.5 + measured.ascent).round();
    assert!(measured.aligned_height > measured.bounds[1]);
    assert!(center[1] < baseline && center[1] >= baseline - measured.ascent.ceil());
    assert_eq!(center[1], right[1], "one baseline for both runs");
    for quad in &quads {
        assert_eq!(quad.rect[0].fract(), 0.0);
        assert_eq!(quad.rect[1].fract(), 0.0);
    }
}

#[test]
fn vector_icons_rasterize_and_snap() {
    let _lease = GpuLease::acquire();
    let instance = wgpu::Instance::new(wgpu::InstanceDescriptor::new_without_display_handle());
    let Ok(adapter) = pollster::block_on(instance.request_adapter(&wgpu::RequestAdapterOptions {
        apply_limit_buckets: false,
        power_preference: wgpu::PowerPreference::LowPower,
        compatible_surface: None,
        force_fallback_adapter: false,
    })) else {
        return;
    };
    let (device, queue) = pollster::block_on(adapter.request_device(&wgpu::DeviceDescriptor {
        experimental_features: Default::default(),
        trace: wgpu::Trace::Off,
        label: Some("gui_vector_device"),
        required_features: wgpu::Features::empty(),
        required_limits: wgpu::Limits::downlevel_defaults().using_resolution(adapter.limits()),
        memory_hints: wgpu::MemoryHints::default(),
        default_queue: Default::default(),
    }))
    .unwrap();
    let mut atlas = GlyphAtlas::new(&device, &queue).unwrap();
    let icon = vector::vector_index("chat").expect("chat is bundled");

    let quad = |rect: [f32; 4]| GuiQuad {
        surface: GuiSurface::Vector { icon },
        ..GuiQuad::new(rect, [1.0; 4])
    };
    let data = GuiRenderData {
        effects: Vec::new(),
        shaders: Default::default(),
        quads: vec![
            quad([10.4, 20.6, 19.7, 19.7]),
            quad([60.0, 20.0, 32.0, 32.0]),
        ]
        .into(),
        gradients: Vec::new(),
        text_runs: Vec::new().into(),
        scene_views: Vec::new(),
        images: Vec::new(),
        paths: Vec::new(),
    };
    let quads = expand_render_data(&mut atlas, &queue, &data).unwrap();
    assert_eq!(quads.len(), 2);

    assert_eq!(
        quads[0].surface,
        GuiSurface::Glyph { text_px: 0.0 },
        "resolved to the atlas, and not as text"
    );
    assert_eq!(
        quads[0].rect,
        [10.0, 21.0, 20.0, 20.0],
        "the box lands on whole pixels, so the strokes do too"
    );
    assert_ne!(quads[0].uv_rect, WHITE_UV_RECT, "and samples real coverage");
    assert_ne!(
        quads[0].uv_rect, quads[1].uv_rect,
        "20px and 32px are two rasters, not one resampled twice"
    );

    let again = expand_render_data(&mut atlas, &queue, &data).unwrap();
    assert_eq!(again[0].uv_rect, quads[0].uv_rect);

    let missing = GuiRenderData {
        effects: Vec::new(),
        shaders: Default::default(),
        quads: vec![GuiQuad {
            surface: GuiSurface::Vector { icon: u16::MAX },
            ..GuiQuad::new([0.0, 0.0, 20.0, 20.0], [1.0; 4])
        }]
        .into(),
        gradients: Vec::new(),
        text_runs: Vec::new().into(),
        scene_views: Vec::new(),
        images: Vec::new(),
        paths: Vec::new(),
    };
    let missing = expand_render_data(&mut atlas, &queue, &missing).unwrap();
    assert_eq!(
        missing[0].color[3], 0.0,
        "nothing to draw, so nothing drawn"
    );
}

#[test]
fn gui_pipeline_validates() {
    let _lease = GpuLease::acquire();
    let instance = wgpu::Instance::new(wgpu::InstanceDescriptor::new_without_display_handle());
    let Ok(adapter) = pollster::block_on(instance.request_adapter(&wgpu::RequestAdapterOptions {
        apply_limit_buckets: false,
        power_preference: wgpu::PowerPreference::LowPower,
        compatible_surface: None,
        force_fallback_adapter: false,
    })) else {
        return;
    };
    let (device, queue) = pollster::block_on(adapter.request_device(&wgpu::DeviceDescriptor {
        experimental_features: Default::default(),
        trace: wgpu::Trace::Off,
        label: Some("gui_test_device"),
        required_features: wgpu::Features::empty(),
        required_limits: wgpu::Limits::downlevel_defaults().using_resolution(adapter.limits()),
        memory_hints: wgpu::MemoryHints::default(),
        default_queue: Default::default(),
    }))
    .expect("test device");
    let error_scope = device.push_error_scope(wgpu::ErrorFilter::Validation);
    let mut gui = GuiPipeline::new(&device, &queue, wgpu::TextureFormat::Rgba8Unorm).unwrap();
    let mut quads = vec![GuiQuad::new([6.4, 6.4, 19.2, 12.8], [1.0, 0.0, 0.0, 1.0])];
    quads.extend((0..998).map(|_| GuiQuad::new([-10.0, -10.0, 1.0, 1.0], [1.0; 4])));
    quads.push(GuiQuad::new([12.0, 10.0, 8.0, 6.0], [0.0, 1.0, 0.0, 1.0]));
    let data = GuiRenderData {
        effects: Vec::new(),
        shaders: Default::default(),
        quads: quads.into(),
        gradients: Vec::new(),
        text_runs: vec![GuiTextRun {
            effect: None,
            after_quad: 1_000,
            rect: [32.0, 32.0, 24.0, 24.0],
            text: "M".to_owned(),
            style: TextStyle::new(GuiFontFace::DEFAULT, 18),
            max_visible: None,
            rich: None,
            clip_mask: None,
            color: [1.0; 4],
            wrapped: false,
            x_alignment: TextXAlignment::Left,
            y_alignment: TextYAlignment::Top,
            rotation_degrees: 0.0,
            rotation_origin: [44.0, 44.0],
            clip_rect: None,
            gradient: None,
            transform: None,
        }]
        .into(),
        scene_views: Vec::new(),
        images: Vec::new(),
        paths: Vec::new(),
    };
    gui.prepare(&device, &queue, (64, 64), &data, &[], &[])
        .unwrap();
    let target = device.create_texture(&wgpu::TextureDescriptor {
        label: Some("gui_test_target"),
        size: wgpu::Extent3d {
            width: 64,
            height: 64,
            depth_or_array_layers: 1,
        },
        mip_level_count: 1,
        sample_count: 1,
        dimension: wgpu::TextureDimension::D2,
        format: wgpu::TextureFormat::Rgba8Unorm,
        usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::COPY_SRC,
        view_formats: &[],
        texture_binding_view_dimension: None,
    });
    let mut encoder = device.create_command_encoder(&wgpu::CommandEncoderDescriptor {
        label: Some("gui_test_encoder"),
    });
    {
        let _clear = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
            label: Some("gui_test_clear"),
            color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                depth_slice: None,
                view: &target.create_view(&Default::default()),
                resolve_target: None,
                ops: wgpu::Operations {
                    load: wgpu::LoadOp::Clear(wgpu::Color::BLACK),
                    store: wgpu::StoreOp::Store,
                },
            })],
            depth_stencil_attachment: None,
            ..Default::default()
        });
    }
    gui.draw(&mut encoder, &target.create_view(&Default::default()));
    let readback = buffers::readback(&device, "gui_test_readback", 256 * 64);
    encoder.copy_texture_to_buffer(
        target.as_image_copy(),
        wgpu::TexelCopyBufferInfo {
            buffer: &readback,
            layout: wgpu::TexelCopyBufferLayout {
                offset: 0,
                bytes_per_row: Some(256),
                rows_per_image: Some(64),
            },
        },
        wgpu::Extent3d {
            width: 64,
            height: 64,
            depth_or_array_layers: 1,
        },
    );
    let submit_start = std::time::Instant::now();
    queue.submit(std::iter::once(encoder.finish()));
    let _ = device.poll(wgpu::PollType::wait_indefinitely());
    eprintln!(
        "1,000-quad GUI submission and GPU completion: {:?}",
        submit_start.elapsed()
    );
    let error = pollster::block_on(error_scope.pop());
    assert!(error.is_none(), "GUI WGPU validation failed: {error:?}");

    let slice = readback.slice(..);
    let (sender, receiver) = std::sync::mpsc::channel();
    slice.map_async(wgpu::MapMode::Read, move |result| {
        sender.send(result).unwrap();
    });
    let _ = device.poll(wgpu::PollType::wait_indefinitely());
    receiver.recv().unwrap().unwrap();
    let pixels = slice
        .get_mapped_range()
        .expect("buffer readback must be mapped");
    let pixel = |x: usize, y: usize| {
        let offset = y * 256 + x * 4;
        <[u8; 4]>::try_from(&pixels[offset..offset + 4]).unwrap()
    };
    assert_eq!(pixel(8, 8), [255, 0, 0, 255]);
    assert_eq!(pixel(14, 12), [0, 255, 0, 255]);
    assert_eq!(pixel(2, 2), [0, 0, 0, 255]);
    assert!((32..56).any(|y| (32..56).any(|x| pixel(x, y)[0] > 0)));
}

#[test]
fn paint_and_clip_tables_grow() {
    use asterune_runtime::gui::{GuiClipMask, GuiClipRect};
    let _lease = GpuLease::acquire();
    let instance = wgpu::Instance::new(wgpu::InstanceDescriptor::new_without_display_handle());
    let Ok(adapter) = pollster::block_on(instance.request_adapter(&wgpu::RequestAdapterOptions {
        apply_limit_buckets: false,
        power_preference: wgpu::PowerPreference::LowPower,
        compatible_surface: None,
        force_fallback_adapter: false,
    })) else {
        return;
    };
    let (device, queue) = pollster::block_on(adapter.request_device(&wgpu::DeviceDescriptor {
        experimental_features: Default::default(),
        trace: wgpu::Trace::Off,
        label: Some("gui_table_test_device"),
        required_features: wgpu::Features::empty(),
        required_limits: wgpu::Limits::downlevel_defaults().using_resolution(adapter.limits()),
        memory_hints: wgpu::MemoryHints::default(),
        default_queue: Default::default(),
    }))
    .expect("test device");
    let error_scope = device.push_error_scope(wgpu::ErrorFilter::Validation);
    let mut gui = GuiPipeline::new(&device, &queue, wgpu::TextureFormat::Rgba8Unorm).unwrap();

    const COUNT: usize = 200;
    let mut data = GuiRenderData::default();
    for index in 0..COUNT {
        let stops = vec![
            GuiGradientStop {
                at: 0.0,
                color: [0.0, 1.0, 0.0],
                opacity: 1.0,
            },
            GuiGradientStop {
                at: 1.0,
                color: [0.0, 1.0, 0.0 + index as f32 * 1e-4],
                opacity: 1.0,
            },
        ];
        let row = data.intern_gradient(GuiGradient {
            kind: GuiGradientKind::Linear {
                direction: [1.0, 0.0],
            },
            stops,
        });
        assert_eq!(row, Some(index as u16));
    }
    for index in 0..COUNT {
        data.quads.push(GuiQuad {
            surface: GuiSurface::Shape {
                stroke: GuiStroke::default(),
            },
            clip_mask: Some(GuiClipMask {
                rect: GuiClipRect {
                    x: 0.0,
                    y: 0.0,
                    w: 20.0 + index as f32,
                    h: 20.0,
                },
                radii: [8.0; 4],
                rotation: None,
                transform: None,
            }),
            ..GuiQuad::new([-10.0, -10.0, 1.0, 1.0], [1.0; 4])
        });
    }
    let last_mask = data.quads.last().unwrap().clip_mask;
    data.quads.push(GuiQuad {
        surface: GuiSurface::Shape {
            stroke: GuiStroke::default(),
        },
        fill_gradient: Some((COUNT - 1) as u16),
        clip_mask: Some(GuiClipMask {
            rect: GuiClipRect {
                x: 0.0,
                y: 0.0,
                w: 20.0,
                h: 20.0,
            },
            radii: [8.0; 4],
            rotation: None,
            transform: None,
        }),
        ..GuiQuad::new([0.0, 0.0, 40.0, 40.0], [1.0; 4])
    });
    assert_ne!(data.quads.last().unwrap().clip_mask, last_mask);

    gui.prepare(&device, &queue, (64, 64), &data, &[], &[])
        .unwrap();
    assert!(
        gui.prepared.paints.len() > COUNT,
        "{}",
        gui.prepared.paints.len()
    );
    assert!(
        gui.prepared.clips.len() > COUNT,
        "{}",
        gui.prepared.clips.len()
    );
    let target = device.create_texture(&wgpu::TextureDescriptor {
        label: Some("gui_table_test_target"),
        size: wgpu::Extent3d {
            width: 64,
            height: 64,
            depth_or_array_layers: 1,
        },
        mip_level_count: 1,
        sample_count: 1,
        dimension: wgpu::TextureDimension::D2,
        format: wgpu::TextureFormat::Rgba8Unorm,
        usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::COPY_SRC,
        view_formats: &[],
        texture_binding_view_dimension: None,
    });
    let mut encoder = device.create_command_encoder(&wgpu::CommandEncoderDescriptor {
        label: Some("gui_table_test_encoder"),
    });
    {
        let _clear = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
            label: Some("gui_table_test_clear"),
            color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                depth_slice: None,
                view: &target.create_view(&Default::default()),
                resolve_target: None,
                ops: wgpu::Operations {
                    load: wgpu::LoadOp::Clear(wgpu::Color::BLACK),
                    store: wgpu::StoreOp::Store,
                },
            })],
            depth_stencil_attachment: None,
            ..Default::default()
        });
    }
    gui.draw(&mut encoder, &target.create_view(&Default::default()));
    let readback = buffers::readback(&device, "gui_table_test_readback", 256 * 64);
    encoder.copy_texture_to_buffer(
        target.as_image_copy(),
        wgpu::TexelCopyBufferInfo {
            buffer: &readback,
            layout: wgpu::TexelCopyBufferLayout {
                offset: 0,
                bytes_per_row: Some(256),
                rows_per_image: Some(64),
            },
        },
        wgpu::Extent3d {
            width: 64,
            height: 64,
            depth_or_array_layers: 1,
        },
    );
    queue.submit(std::iter::once(encoder.finish()));
    let _ = device.poll(wgpu::PollType::wait_indefinitely());
    let error = pollster::block_on(error_scope.pop());
    assert!(error.is_none(), "GUI WGPU validation failed: {error:?}");

    let slice = readback.slice(..);
    let (sender, receiver) = std::sync::mpsc::channel();
    slice.map_async(wgpu::MapMode::Read, move |result| {
        sender.send(result).unwrap();
    });
    let _ = device.poll(wgpu::PollType::wait_indefinitely());
    receiver.recv().unwrap().unwrap();
    let pixels = slice
        .get_mapped_range()
        .expect("buffer readback must be mapped");
    let pixel = |x: usize, y: usize| {
        let offset = y * 256 + x * 4;
        <[u8; 4]>::try_from(&pixels[offset..offset + 4]).unwrap()
    };
    let painted = pixel(10, 10);
    assert!(
        painted[0] == 0 && painted[1] == 255 && painted[2] < 8,
        "the 200th gradient paints its (nearly) green: {painted:?}"
    );
    assert_eq!(pixel(19, 19), [0, 0, 0, 255], "the clip cuts the corner");
    assert_eq!(
        pixel(30, 30),
        [0, 0, 0, 255],
        "and the quad outside the clip"
    );
}

#[test]
fn font_wire_value_selects_glyph_face() {
    let _lease = GpuLease::acquire();
    let instance = wgpu::Instance::new(wgpu::InstanceDescriptor::new_without_display_handle());
    let Ok(adapter) = pollster::block_on(instance.request_adapter(&wgpu::RequestAdapterOptions {
        apply_limit_buckets: false,
        power_preference: wgpu::PowerPreference::LowPower,
        compatible_surface: None,
        force_fallback_adapter: false,
    })) else {
        return;
    };
    let (device, queue) = pollster::block_on(adapter.request_device(&wgpu::DeviceDescriptor {
        experimental_features: Default::default(),
        trace: wgpu::Trace::Off,
        label: Some("gui_font_face_device"),
        required_features: wgpu::Features::empty(),
        required_limits: wgpu::Limits::downlevel_defaults().using_resolution(adapter.limits()),
        memory_hints: wgpu::MemoryHints::default(),
        default_queue: Default::default(),
    }))
    .unwrap();
    let _atlas = GlyphAtlas::new(&device, &queue).unwrap();
    let regular = text_metrics::layout_text(
        "Weighty",
        TextStyle::new(GuiFontFace::from_weight(400, false), 24),
        None,
    )
    .bounds[0];
    let bold = text_metrics::layout_text(
        "Weighty",
        TextStyle::new(GuiFontFace::from_weight(700, false), 24),
        None,
    )
    .bounds[0];
    assert!(
        bold > regular,
        "bold {bold} should exceed regular {regular}"
    );
}

#[test]
fn resizing_invalidates_retained_gui_scissors() {
    let _lease = GpuLease::acquire();
    let instance = wgpu::Instance::new(wgpu::InstanceDescriptor::new_without_display_handle());
    let Ok(adapter) =
        pollster::block_on(instance.request_adapter(&wgpu::RequestAdapterOptions::default()))
    else {
        return;
    };
    let (device, queue) = pollster::block_on(adapter.request_device(&wgpu::DeviceDescriptor {
        experimental_features: Default::default(),
        trace: wgpu::Trace::Off,
        required_limits: wgpu::Limits::downlevel_defaults().using_resolution(adapter.limits()),
        ..Default::default()
    }))
    .unwrap();
    let mut gui = GuiPipeline::new(&device, &queue, wgpu::TextureFormat::Rgba8Unorm).unwrap();
    let mut data = GuiRenderData::default();
    data.quads
        .push(GuiQuad::new([0.0, 0.0, 128.0, 128.0], [1.0; 4]));
    gui.prepare(&device, &queue, (64, 64), &data, &[], &[])
        .unwrap();
    gui.prepare(&device, &queue, (64, 64), &data, &[], &[])
        .unwrap();
    assert_eq!(gui.preparations, 1);
    gui.prepare(&device, &queue, (128, 96), &data, &[], &[])
        .unwrap();
    assert_eq!(gui.preparations, 2);
    assert_eq!(
        gui.prepared.batches[0].scissor,
        ScissorRect {
            x: 0,
            y: 0,
            w: 128,
            h: 96
        }
    );
}

#[test]
fn retained_gpu_frame_matches_cold_render() {
    let mut initial = GuiRenderData::default();
    initial
        .quads
        .push(GuiQuad::new([2.0, 2.0, 35.0, 30.0], [1.0, 0.0, 0.0, 1.0]));
    initial.text_runs.push(GuiTextRun {
        effect: None,
        after_quad: 1,
        rect: [3.0, 3.0, 60.0, 32.0],
        text: "HUD".to_owned(),
        style: TextStyle::new(GuiFontFace::DEFAULT, 14),
        color: [1.0; 4],
        max_visible: None,
        rich: None,
        wrapped: false,
        x_alignment: TextXAlignment::Left,
        y_alignment: TextYAlignment::Top,
        rotation_degrees: 0.0,
        rotation_origin: [0.0; 2],
        clip_rect: None,
        gradient: None,
        clip_mask: None,
        transform: None,
    });
    let mut changed = initial.clone();
    changed.text_runs[0].text = "165".to_owned();
    changed.quads[0].rect[0] = 15.0;
    changed.quads[0].clip_rect = Some(GuiClipRect {
        x: 20.0,
        y: 0.0,
        w: 40.0,
        h: 64.0,
    });
    changed.gradients.push(GuiGradient {
        kind: GuiGradientKind::Linear {
            direction: [1.0, 0.0],
        },
        stops: vec![
            GuiGradientStop {
                at: 0.0,
                color: [0.0, 1.0, 0.0],
                opacity: 1.0,
            },
            GuiGradientStop {
                at: 1.0,
                color: [0.0, 0.0, 1.0],
                opacity: 1.0,
            },
        ],
    });
    changed.quads[0].color = [1.0; 4];
    changed.quads[0].fill_gradient = Some(0);
    let empty = GuiRenderData::default();
    let mut animated_panel = changed.clone();
    animated_panel.quads[0].rect[1] += 4.0;
    let frames = [
        initial.clone(),
        initial.clone(),
        changed.clone(),
        changed.clone(),
        animated_panel.clone(),
        empty.clone(),
        empty,
        initial.clone(),
    ];
    let Some((pixels, preparations, expansions)) =
        render_gui_sequence_to_rgba(&frames, (64, 64), [0.0; 4])
    else {
        eprintln!("no GPU adapter; skipping retained GUI render test");
        return;
    };
    assert_eq!(
        preparations, 5,
        "repeated frames must not expand or upload GUI data"
    );
    assert_eq!(pixels[0], pixels[1]);
    assert_eq!(pixels[2], pixels[3]);
    assert_eq!(
        expansions, 3,
        "animating a panel retains the unchanged text's glyph quads"
    );
    assert_eq!(pixels[5], pixels[6]);
    assert_eq!(pixels[0], pixels[7], "restoring an emptied HUD redraws it");
    assert_ne!(
        pixels[0], pixels[2],
        "text, clipping and paint changes reach the GPU"
    );
    assert!(pixels[5].iter().all(|byte| *byte == 0));
    assert_eq!(
        pixels[4],
        render_gui_to_rgba(&animated_panel, (64, 64), [0.0; 4]).unwrap()
    );
    assert_eq!(
        pixels[2],
        render_gui_to_rgba(&changed, (64, 64), [0.0; 4]).unwrap()
    );
}

#[test]
fn retained_visible_text_survives_glyph_lru_eviction() {
    use crate::render::glyph::GlyphKey;
    use crate::render::gui::expand::{TextQuadCache, expand_render_data_cached};
    let _lease = GpuLease::acquire();
    let instance = wgpu::Instance::new(wgpu::InstanceDescriptor::new_without_display_handle());
    let adapter = pollster::block_on(instance.request_adapter(&Default::default())).unwrap();
    let (device, queue) = pollster::block_on(adapter.request_device(&Default::default())).unwrap();
    let mut atlas = GlyphAtlas::new(&device, &queue).unwrap();
    let style = TextStyle::new(GuiFontFace::DEFAULT, 18);
    let glyph = |text| GlyphKey {
        font: style.face.into(),
        glyph_id: text_metrics::layout_text(text, style, None).lines[0].glyphs[0].glyph_id,
        font_size: style.font_size,
        phase: 0,
        ink: 0,
    };
    let (visible, stale, other) = (glyph("A"), glyph("B"), glyph("C"));
    let mut data = GuiRenderData::default();
    data.text_runs.push(GuiTextRun {
        effect: None,
        gradient: None,
        after_quad: 0,
        rect: [0.0, 0.0, 100.0, 20.0],
        text: "A".into(),
        style,
        max_visible: None,
        clip_mask: None,
        color: [1.0; 4],
        wrapped: false,
        rich: None,
        x_alignment: TextXAlignment::Left,
        y_alignment: TextYAlignment::Top,
        rotation_degrees: 0.0,
        rotation_origin: [0.0; 2],
        clip_rect: None,
        transform: None,
    });
    let mut cache = rustc_hash::FxHashMap::default();
    let mut retained = TextQuadCache::default();
    let mut quads = Vec::new();
    for key in [stale, other] {
        atlas
            .get_glyph(&queue, key.font, key.glyph_id, key.font_size, key.phase)
            .unwrap();
    }
    expand_render_data_cached(
        &mut atlas,
        &queue,
        &data,
        &mut cache,
        &mut retained,
        &mut quads,
        &mut Vec::new(),
    )
    .unwrap();
    for key in [stale, other] {
        atlas
            .get_glyph(&queue, key.font, key.glyph_id, key.font_size, key.phase)
            .unwrap();
    }
    data.quads
        .push(GuiQuad::new([0.0, 30.0, 10.0, 10.0], [1.0; 4]));
    expand_render_data_cached(
        &mut atlas,
        &queue,
        &data,
        &mut cache,
        &mut retained,
        &mut quads,
        &mut Vec::new(),
    )
    .unwrap();
    assert_eq!(retained.expansions, 1);
    atlas.test_evict_lru(&queue).unwrap();
    assert!(
        atlas.test_contains_glyph(&visible),
        "a retained visible glyph is recent"
    );
    assert!(!atlas.test_contains_glyph(&stale));
    assert!(!atlas.test_contains_glyph(&other));
    let previous_uv = quads[0].uv_rect;
    expand_render_data_cached(
        &mut atlas,
        &queue,
        &data,
        &mut cache,
        &mut retained,
        &mut quads,
        &mut Vec::new(),
    )
    .unwrap();
    assert_ne!(
        quads[0].uv_rect, previous_uv,
        "repacking moved the retained glyph"
    );
    assert_eq!(
        quads,
        expand_render_data(&mut atlas, &queue, &data).unwrap(),
        "repacking invalidates cached glyph positions and usage slots"
    );
    data.text_runs.clear();
    expand_render_data_cached(
        &mut atlas,
        &queue,
        &data,
        &mut cache,
        &mut retained,
        &mut quads,
        &mut Vec::new(),
    )
    .unwrap();
    for key in [stale, other] {
        atlas
            .get_glyph(&queue, key.font, key.glyph_id, key.font_size, key.phase)
            .unwrap();
    }
    atlas.test_evict_lru(&queue).unwrap();
    assert!(
        !atlas.test_contains_glyph(&visible),
        "hidden text can be evicted"
    );
}

#[test]
fn text_cache_retains_visible_evicts_stale() {
    let style = TextStyle::new(GuiFontFace::DEFAULT, 12);
    let mut data = GuiRenderData::default();
    let mut cache = rustc_hash::FxHashMap::default();
    for i in 0..2300 {
        let text = i.to_string();
        cache.insert(
            TextLayoutKey {
                text: text.clone(),
                style,
                max_width_bits: None,
                faces: Vec::new(),
                spec: None,
                runs: Vec::new(),
                images: Vec::new(),
            },
            text_metrics::layout_text(&text, style, None),
        );
        if i < 1200 {
            data.text_runs.push(GuiTextRun {
                effect: None,
                gradient: None,
                after_quad: 0,
                rect: [0.0, 0.0, 100.0, 20.0],
                text,
                style,
                max_visible: None,
                clip_mask: None,
                color: [1.0; 4],
                wrapped: false,
                rich: None,
                x_alignment: TextXAlignment::Left,
                y_alignment: TextYAlignment::Top,
                rotation_degrees: 0.0,
                rotation_origin: [0.0; 2],
                clip_rect: None,
                transform: None,
            });
        }
    }
    let key = TextLayoutKey {
        text: "20".into(),
        style,
        max_width_bits: None,
        faces: Vec::new(),
        spec: None,
        runs: Vec::new(),
        images: Vec::new(),
    };
    let glyphs = cache[&key].lines[0].glyphs.as_ptr();
    retain_visible_text_layouts(&data, &mut cache);
    assert_eq!(cache.len(), 1200);
    for i in 1200..1300 {
        let mut run = data.text_runs[0].clone();
        run.text = i.to_string();
        cache.insert(
            text_layout_key(&run),
            text_metrics::layout_text(&run.text, style, None),
        );
    }
    for _ in 0..3 {
        retain_visible_text_layouts(&data, &mut cache);
        assert_eq!(
            cache.len(),
            1300,
            "large visible sets must not prune on every frame"
        );
        assert_eq!(cache[&key].lines[0].glyphs.as_ptr(), glyphs);
    }
    data.text_runs[20].wrapped = true;
    for i in 1300..2300 {
        let mut run = data.text_runs[0].clone();
        run.text = i.to_string();
        cache.insert(
            text_layout_key(&run),
            text_metrics::layout_text(&run.text, style, None),
        );
    }
    retain_visible_text_layouts(&data, &mut cache);
    assert!(!cache.contains_key(&key));
    assert_eq!(cache.len(), 1199);
}

/// Glyphs carry the index of their rich run, so the same words marked in
/// two places (a references list: `Room.__index = Room`, once per `Room`)
/// must not share a layout.
#[test]
fn rich_text_markup_distinguishes_layouts() {
    let style = TextStyle::new(GuiFontFace::DEFAULT, 12);
    let run = |markup: &str| {
        let text = std::sync::Arc::new(rich_text::parse(markup).expect("markup"));
        GuiTextRun {
            effect: None,
            gradient: None,
            after_quad: 0,
            rect: [0.0, 0.0, 200.0, 20.0],
            text: text.content.clone(),
            style,
            max_visible: None,
            clip_mask: None,
            color: [1.0; 4],
            wrapped: false,
            rich: Some(GuiRichRun {
                text,
                spec: FaceSpec {
                    weight: 400,
                    italic: false,
                    mono: false,
                    custom: None,
                    system: false,
                },
                faces: Vec::new(),
                fade: 1.0,
                stroke: false,
                images: Vec::new(),
            }),
            x_alignment: TextXAlignment::Left,
            y_alignment: TextYAlignment::Top,
            rotation_degrees: 0.0,
            rotation_origin: [0.0; 2],
            clip_rect: None,
            transform: None,
        }
    };
    let first = run("<mark color=\"#ff0000\">Room</mark>.__index = Room");
    let second = run("Room.__index = <mark color=\"#ff0000\">Room</mark>");
    assert_eq!(first.text, second.text);
    assert_ne!(text_layout_key(&first), text_layout_key(&second));
}

fn pixel(frame: &[u8], width: u32, x: u32, y: u32) -> [u8; 4] {
    let at = ((y * width + x) * 4) as usize;
    [frame[at], frame[at + 1], frame[at + 2], frame[at + 3]]
}

#[test]
fn backdrop_blurs_underlying_content() {
    let mut data = GuiRenderData::default();
    data.quads
        .push(GuiQuad::new([0.0, 0.0, 64.0, 96.0], [1.0, 0.0, 0.0, 1.0]));
    data.quads
        .push(GuiQuad::new([64.0, 0.0, 64.0, 96.0], [0.0, 0.0, 1.0, 1.0]));
    data.quads.push(GuiQuad {
        corner_radii: [8.0; 4],
        surface: GuiSurface::Backdrop {
            blur: 24.0,
            saturation: 1.0,
        },
        ..GuiQuad::new([16.0, 16.0, 96.0, 64.0], [1.0, 1.0, 1.0, 1.0])
    });
    let Some(frame) = render_gui_to_rgba(&data, (128, 96), [0.0, 0.0, 0.0, 1.0]) else {
        return;
    };
    assert_eq!(pixel(&frame, 128, 62, 4)[..3], [255, 0, 0]);
    assert_eq!(pixel(&frame, 128, 66, 4)[..3], [0, 0, 255]);
    let left = pixel(&frame, 128, 60, 48);
    let right = pixel(&frame, 128, 68, 48);
    assert!(
        left[0] > 60 && left[2] > 40,
        "left of the seam mixes: {left:?}"
    );
    assert!(
        right[2] > 60 && right[0] > 40,
        "right of the seam mixes: {right:?}"
    );
    assert!(pixel(&frame, 128, 22, 48)[0] > 180);
}

/// A small backdrop copies and blurs only the screen round it: what an
/// earlier frame left past that must not reach it.
#[test]
fn small_backdrop_excludes_previous_frame() {
    let (width, height) = (1024, 733);
    let screen = |color: [f32; 4], backdrop: [f32; 4]| {
        let mut data = GuiRenderData::default();
        data.quads
            .push(GuiQuad::new([0.0, 0.0, width as f32, height as f32], color));
        data.quads.push(GuiQuad {
            surface: GuiSurface::Backdrop {
                blur: 64.0,
                saturation: 1.0,
            },
            ..GuiQuad::new(backdrop, [1.0, 1.0, 1.0, 1.0])
        });
        data
    };
    let white = screen([1.0; 4], [0.0, 0.0, width as f32, height as f32]);
    let black = screen([0.0, 0.0, 0.0, 1.0], [640.0, 400.0, 24.0, 24.0]);
    let Some((frames, ..)) =
        render_gui_sequence_to_rgba(&[white, black], (width, height), [0.0, 0.0, 0.0, 1.0])
    else {
        return;
    };
    let lit = |frame: &[u8]| {
        (640..664)
            .flat_map(|x| (400..424).map(move |y| (x, y)))
            .map(|(x, y)| pixel(frame, width, x, y)[0])
            .max()
    };
    assert_eq!(lit(&frames[0]), Some(255));
    assert_eq!(lit(&frames[1]), Some(0));
}

#[test]
fn backdrop_without_saturation_is_grey() {
    let mut data = GuiRenderData::default();
    data.quads
        .push(GuiQuad::new([0.0, 0.0, 64.0, 64.0], [1.0, 0.0, 0.0, 1.0]));
    data.quads.push(GuiQuad {
        surface: GuiSurface::Backdrop {
            blur: 4.0,
            saturation: 0.0,
        },
        ..GuiQuad::new([0.0, 0.0, 64.0, 64.0], [1.0, 1.0, 1.0, 1.0])
    });
    let Some(frame) = render_gui_to_rgba(&data, (64, 64), [0.0, 0.0, 0.0, 1.0]) else {
        return;
    };
    let [r, g, b, _] = pixel(&frame, 64, 32, 32);
    assert!(
        r.abs_diff(g) <= 2 && g.abs_diff(b) <= 2,
        "grey: {r} {g} {b}"
    );
}

#[test]
fn dashed_stroke_alternates_along_outline() {
    let mut data = GuiRenderData::default();
    data.quads.push(GuiQuad {
        surface: GuiSurface::Shape {
            stroke: GuiStroke {
                thickness: 2.0,
                center: -1.0,
                color: [1.0, 1.0, 1.0, 1.0],
                gradient: None,
                dash: [6.0, 6.0],
                square: false,
            },
        },
        ..GuiQuad::new([4.0, 4.0, 120.0, 40.0], [0.0, 0.0, 0.0, 0.0])
    });
    let Some(frame) = render_gui_to_rgba(&data, (128, 48), [0.0, 0.0, 0.0, 1.0]) else {
        return;
    };
    let mut flips = 0;
    let mut lit = pixel(&frame, 128, 8, 5)[0] > 128;
    for x in 8..120 {
        let now = pixel(&frame, 128, x, 5)[0] > 128;
        if now != lit {
            flips += 1;
            lit = now;
        }
    }
    assert!(
        (14..=22).contains(&flips),
        "dashes flip {flips} times along the top"
    );
    assert_eq!(pixel(&frame, 128, 64, 24)[0], 0);
}

#[test]
fn incremental_text_patch_matches_cold_render() {
    let make_frame = |first_text: &str| {
        let mut data = GuiRenderData::default();
        for row in 0..4 {
            let y = 4.0 + row as f32 * 24.0;
            data.quads
                .push(GuiQuad::new([4.0, y, 120.0, 20.0], [0.15, 0.2, 0.25, 1.0]));
            data.text_runs.push(GuiTextRun {
                after_quad: data.quads.len(),
                rect: [8.0, y, 112.0, 20.0],
                text: if row == 0 {
                    first_text.to_owned()
                } else {
                    format!("R{row:02}")
                },
                style: TextStyle::new(GuiFontFace::DEFAULT, 14),
                color: [1.0, 1.0, 1.0, 1.0],
                rich: None,
                x_alignment: TextXAlignment::Left,
                y_alignment: TextYAlignment::Center,
                wrapped: false,
                max_visible: None,
                rotation_degrees: 0.0,
                rotation_origin: [64.0, y + 10.0],
                transform: None,
                clip_rect: None,
                clip_mask: None,
                gradient: None,
                effect: None,
            });
        }
        data
    };
    let frames = [make_frame("0001"), make_frame("0002"), make_frame("99999")];
    let Some((rendered, _, _)) =
        render_gui_sequence_to_rgba(&frames, (128, 112), [0.0, 0.0, 0.0, 1.0])
    else {
        return;
    };
    let Some(cold_patched) = render_gui_to_rgba(&frames[1], (128, 112), [0.0, 0.0, 0.0, 1.0])
    else {
        return;
    };
    let Some(cold_resized) = render_gui_to_rgba(&frames[2], (128, 112), [0.0, 0.0, 0.0, 1.0])
    else {
        return;
    };
    assert_eq!(rendered[1], cold_patched);
    assert_eq!(rendered[2], cold_resized);
}

#[test]
fn system_tone_corrects_coverage_by_ink() {
    use asterune_text::raster::TextTone;

    let _lease = GpuLease::acquire();
    let draw = |ink: f32, tone| {
        let mut data = GuiRenderData::default();
        data.text_runs.push(GuiTextRun {
            effect: None,
            after_quad: 0,
            rect: [2.0, 2.0, 124.0, 60.0],
            text: "Sage 08".to_owned(),
            style: TextStyle::new(GuiFontFace::DEFAULT, 28),
            color: [ink, ink, ink, 1.0],
            max_visible: None,
            rich: None,
            wrapped: false,
            x_alignment: TextXAlignment::Left,
            y_alignment: TextYAlignment::Top,
            rotation_degrees: 0.0,
            rotation_origin: [0.0; 2],
            clip_rect: None,
            gradient: None,
            clip_mask: None,
            transform: None,
        });
        crate::render::gui::expand::TEXT_TONE.with(|set| set.set(Some(tone)));
        let paper = 1.0 - ink;
        let pixels = render_gui_to_rgba(&data, (128, 64), [paper, paper, paper, 1.0]);
        crate::render::gui::expand::TEXT_TONE.with(|set| set.set(None));
        pixels.map(|pixels| {
            let coverage = |pixel: &[u8; 4]| (f32::from(pixel[0]) / 255.0 - paper).abs();
            pixels
                .as_chunks::<4>()
                .0
                .iter()
                .map(coverage)
                .collect::<Vec<_>>()
        })
    };
    let linear = TextTone::System {
        gamma_ratios: [0.0; 4],
        contrast: 0.0,
    };
    let windows = TextTone::System {
        gamma_ratios: [0.148_054_42, -0.894_594_55, 1.475_908, -0.324_668_26],
        contrast: 1.0,
    };
    // What DirectWrite's formula makes of half coverage at its default settings.
    for (ink, expected) in [(0.0, 0.462), (1.0, 0.694)] {
        let (Some(plain), Some(corrected)) = (draw(ink, linear), draw(ink, windows)) else {
            return;
        };
        let halves: Vec<f32> = plain
            .iter()
            .zip(&corrected)
            .filter(|(plain, _)| (**plain - 0.5).abs() < 0.02)
            .map(|(_, corrected)| *corrected)
            .collect();
        assert!(!halves.is_empty());
        for half in halves {
            assert!(
                (half - expected).abs() < 0.03,
                "ink {ink}: {half} is not {expected}"
            );
        }
    }
}
