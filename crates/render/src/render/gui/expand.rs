use rustc_hash::FxHashMap;

use asterune_runtime::gui::{EffectTarget, GuiClipRect, TextXAlignment, TextYAlignment};
use asterune_text as text_metrics;
use asterune_text::rich_text::{RichStyle, RichText};
use asterune_text::{TextLayout, TextLine};

use crate::render::glyph::{GlyphAtlas, MAX_VECTOR_SIZE, VectorKey, quantize_position};
#[cfg(any(test, feature = "test-support"))]
use crate::render::gui::pipeline::GuiPipeline;
use crate::render::gui::pipeline::{GuiBatch, ScissorRect, TextLayoutKey};
use crate::render::gui::ramps::GradientRamps;
#[cfg(test)]
use crate::render::gui::ramps::RAMP_CAPACITY;
use crate::render::gui::types::{
    GuiClipEntry, GuiGradient, GuiGradientKind, GuiImageFit, GuiInlineImage, GuiInstance,
    GuiPaintEntry, GuiPath, GuiQuad, GuiRenderData, GuiSlice, GuiStroke, GuiSurface, GuiTextRun,
};
use crate::render::gui_images::GuiImageSlot;

#[cfg(any(test, feature = "test-support"))]
pub fn render_gui_to_rgba(
    data: &GuiRenderData,
    viewport: (u32, u32),
    background: [f32; 4],
) -> Option<Vec<u8>> {
    render_gui_sequence_to_rgba(std::slice::from_ref(data), viewport, background)
        .and_then(|(mut frames, _, _)| frames.pop())
}

#[cfg(any(test, feature = "test-support"))]
pub(super) fn render_gui_sequence_to_rgba(
    frames: &[GuiRenderData],
    viewport: (u32, u32),
    background: [f32; 4],
) -> Option<(Vec<Vec<u8>>, usize, usize)> {
    render_gui_sequence_with_clipping(frames, viewport, background, true)
}

#[cfg(any(test, feature = "test-support"))]
thread_local! {
    static SEQUENCE_CLOCKS: std::cell::RefCell<Vec<f32>> = const { std::cell::RefCell::new(Vec::new()) };
    pub(super) static AS_SOFTWARE: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

#[cfg(test)]
pub(super) fn render_gui_clocked_sequence(
    frames: &[(f32, GuiRenderData)],
    viewport: (u32, u32),
    background: [f32; 4],
) -> Option<(Vec<Vec<u8>>, usize, usize)> {
    clocked(frames, |data| {
        render_gui_sequence_to_rgba(data, viewport, background)
    })
}

#[cfg(test)]
fn clocked<T>(frames: &[(f32, GuiRenderData)], render: impl FnOnce(&[GuiRenderData]) -> T) -> T {
    let _lease = crate::render::gpu_lease::GpuLease::acquire();
    SEQUENCE_CLOCKS
        .with(|clocks| *clocks.borrow_mut() = frames.iter().map(|(at, _)| *at).collect());
    let data: Vec<GuiRenderData> = frames.iter().map(|(_, data)| data.clone()).collect();
    let drawn = render(&data);
    SEQUENCE_CLOCKS.with(|clocks| clocks.borrow_mut().clear());
    super::effects::set_gui_clock(None);
    drawn
}

#[cfg(any(test, feature = "test-support"))]
pub(super) fn render_gui_sequence_with_clipping(
    frames: &[GuiRenderData],
    viewport: (u32, u32),
    background: [f32; 4],
    optimize: bool,
) -> Option<(Vec<Vec<u8>>, usize, usize)> {
    capture_gui_sequence(frames, viewport, background, optimize, false)
}

/// Each frame as a window keeping its picture shows it.
#[cfg(test)]
pub(super) fn render_gui_window_sequence(
    frames: &[(f32, GuiRenderData)],
    viewport: (u32, u32),
    background: [f32; 4],
) -> Option<Vec<Vec<u8>>> {
    clocked(frames, |data| {
        capture_gui_sequence(data, viewport, background, true, true)
    })
    .map(|(frames, ..)| frames)
}

#[cfg(any(test, feature = "test-support"))]
fn capture_gui_sequence(
    frames: &[GuiRenderData],
    viewport: (u32, u32),
    background: [f32; 4],
    optimize: bool,
    window: bool,
) -> Option<(Vec<Vec<u8>>, usize, usize)> {
    let _lease = crate::render::gpu_lease::GpuLease::acquire();
    let instance = wgpu::Instance::new(wgpu::InstanceDescriptor::new_without_display_handle());
    let adapter = pollster::block_on(instance.request_adapter(&wgpu::RequestAdapterOptions {
        apply_limit_buckets: false,
        power_preference: wgpu::PowerPreference::LowPower,
        compatible_surface: None,
        force_fallback_adapter: false,
    }))
    .ok()?;
    let (device, queue) = pollster::block_on(adapter.request_device(&wgpu::DeviceDescriptor {
        experimental_features: Default::default(),
        trace: wgpu::Trace::Off,
        label: Some("gui_capture_device"),
        required_features: wgpu::Features::empty(),
        required_limits: wgpu::Limits::downlevel_defaults().using_resolution(adapter.limits()),
        memory_hints: wgpu::MemoryHints::default(),
        default_queue: Default::default(),
    }))
    .expect("GUI capture device");
    let (width, height) = viewport;
    let mut gui = GuiPipeline::new(&device, &queue, wgpu::TextureFormat::Rgba8Unorm)
        .expect("GUI capture pipeline");
    gui.conservative_clipping = !optimize;
    gui.set_software(
        adapter.get_info().device_type == wgpu::DeviceType::Cpu
            || AS_SOFTWARE.with(std::cell::Cell::get),
    );
    let mut captures = Vec::new();
    for (index, data) in frames.iter().enumerate() {
        if let Some(at) = SEQUENCE_CLOCKS.with(|clocks| clocks.borrow().get(index).copied()) {
            super::effects::set_gui_clock(Some(at));
        }
        gui.prepare(&device, &queue, viewport, data, &[], &[])
            .expect("prepare GUI capture");
        if !data.effects.is_empty() || !data.shaders.is_empty() {
            gui.finish_effects();
            gui.prepare(&device, &queue, viewport, data, &[], &[])
                .expect("prepare GUI capture");
        }
        if window && !gui.plan_window(background) {
            let shown = captures.last().cloned();
            captures.push(shown.expect("the first frame draws"));
            continue;
        }
        let target = device.create_texture(&wgpu::TextureDescriptor {
            label: Some("gui_capture_target"),
            size: wgpu::Extent3d {
                width,
                height,
                depth_or_array_layers: 1,
            },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: wgpu::TextureFormat::Rgba8Unorm,
            usage: wgpu::TextureUsages::RENDER_ATTACHMENT
                | wgpu::TextureUsages::COPY_SRC
                | wgpu::TextureUsages::COPY_DST,
            view_formats: &[],
            texture_binding_view_dimension: None,
        });
        let view = target.create_view(&Default::default());
        let mut encoder = device.create_command_encoder(&wgpu::CommandEncoderDescriptor {
            label: Some("gui_capture_encoder"),
        });
        {
            encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("gui_capture_clear"),
                color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                    depth_slice: None,
                    view: &view,
                    resolve_target: None,
                    ops: wgpu::Operations {
                        load: wgpu::LoadOp::Clear(wgpu::Color {
                            r: background[0] as f64,
                            g: background[1] as f64,
                            b: background[2] as f64,
                            a: background[3] as f64,
                        }),
                        store: wgpu::StoreOp::Store,
                    },
                })],
                depth_stencil_attachment: None,
                timestamp_writes: crate::render::gpu_scopes::render("gui_capture_clear"),
                ..Default::default()
            });
        }
        if window {
            gui.draw_window(&device, &queue, &mut encoder, &target, background, true);
        } else {
            gui.draw_over(&device, &queue, &mut encoder, &view, &target);
        }
        let bytes_per_row = width * 4;
        let readback = crate::render::buffers::readback(
            &device,
            "gui_capture_readback",
            (bytes_per_row * height) as u64,
        );
        encoder.copy_texture_to_buffer(
            target.as_image_copy(),
            wgpu::TexelCopyBufferInfo {
                buffer: &readback,
                layout: wgpu::TexelCopyBufferLayout {
                    offset: 0,
                    bytes_per_row: Some(bytes_per_row),
                    rows_per_image: Some(height),
                },
            },
            wgpu::Extent3d {
                width,
                height,
                depth_or_array_layers: 1,
            },
        );
        queue.submit(std::iter::once(encoder.finish()));
        let slice = readback.slice(..);
        let (sender, receiver) = std::sync::mpsc::channel();
        slice.map_async(wgpu::MapMode::Read, move |result| {
            sender.send(result).unwrap();
        });
        let _ = device.poll(wgpu::PollType::wait_indefinitely());
        receiver
            .recv()
            .expect("GUI readback callback")
            .expect("GUI readback mapping");
        let pixels = slice
            .get_mapped_range()
            .expect("buffer readback must be mapped")
            .to_vec();
        readback.unmap();
        captures.push(pixels);
    }
    Some((captures, gui.preparations, gui.text_quads.expansions))
}

#[cfg(test)]
pub(super) fn expand_render_data(
    atlas: &mut GlyphAtlas,
    queue: &wgpu::Queue,
    data: &GuiRenderData,
) -> anyhow::Result<Vec<GuiQuad>> {
    let mut quads = Vec::new();
    expand_render_data_cached(
        atlas,
        queue,
        data,
        &mut Default::default(),
        &mut TextQuadCache::default(),
        &mut quads,
        &mut Vec::new(),
    )?;
    Ok(quads)
}

pub(super) fn expand_render_data_cached(
    atlas: &mut GlyphAtlas,
    queue: &wgpu::Queue,
    data: &GuiRenderData,
    cache: &mut rustc_hash::FxHashMap<TextLayoutKey, TextLayout>,
    text_quads: &mut TextQuadCache,
    quads: &mut Vec<GuiQuad>,
    run_starts: &mut Vec<usize>,
) -> anyhow::Result<()> {
    retain_visible_text_layouts(data, cache);
    let fallbacks = text_metrics::fallback_generation();
    if text_quads.fallbacks != fallbacks {
        cache.clear();
        text_quads.runs.clear();
        text_quads.fallbacks = fallbacks;
    }
    for _ in 0..3 {
        let generation = atlas.generation();
        text_quads.invalidate_for_atlas(generation);
        // Touch every reusable run before expanding any changing run. A new
        // glyph early in painter order must not evict a later retained label.
        for (index, run) in data.text_runs.iter().enumerate() {
            if let Some(previous) = text_quads.runs.get_mut(index) {
                previous.reusable = previous.run == *run;
                if previous.reusable {
                    atlas.touch_glyph_usage(&previous.glyphs);
                }
            }
        }
        expand_render_data_once(atlas, queue, data, cache, text_quads, quads, run_starts)?;
        if atlas.generation() == generation {
            return Ok(());
        }
    }
    anyhow::bail!("visible GUI text exceeds the glyph atlas capacity")
}

pub(super) fn text_layout_key(run: &GuiTextRun) -> TextLayoutKey {
    TextLayoutKey {
        text: run.text.clone(),
        style: run.style,
        max_width_bits: run.wrapped.then_some(run.rect[2].to_bits()),
        faces: run
            .rich
            .as_ref()
            .map(|rich| rich.faces.clone())
            .unwrap_or_default(),
        spec: run.rich.as_ref().map(|rich| rich.spec),
        runs: run
            .rich
            .as_ref()
            .map(|rich| {
                rich.text
                    .runs
                    .iter()
                    .map(|span| span.range.end as u32)
                    .collect()
            })
            .unwrap_or_default(),
        images: run
            .rich
            .as_ref()
            .map(|rich| {
                let size = run.style.size();
                rich.text
                    .images
                    .iter()
                    .map(|image| image.size(size)[0].to_bits())
                    .collect()
            })
            .unwrap_or_default(),
    }
}

pub(super) fn retain_visible_text_layouts(
    data: &GuiRenderData,
    cache: &mut rustc_hash::FxHashMap<TextLayoutKey, TextLayout>,
) {
    if cache.len() > data.text_runs.len().saturating_add(1024) {
        let visible: std::collections::HashSet<_> =
            data.text_runs.iter().map(text_layout_key).collect();
        cache.retain(|key, _| visible.contains(key));
    }
}

pub(super) fn glyph_color(run: &GuiTextRun, style: Option<&RichStyle>) -> [f32; 4] {
    let (Some(rich), Some(style)) = (&run.rich, style) else {
        return run.color;
    };
    if rich.stroke {
        return run.color;
    }
    let rgb = style
        .color
        .unwrap_or([run.color[0], run.color[1], run.color[2]]);
    let alpha = match style.transparency {
        Some(transparency) => (1.0 - transparency).clamp(0.0, 1.0) * rich.fade,
        None => run.color[3],
    };
    [rgb[0], rgb[1], rgb[2], alpha]
}

fn decoration_quad(run: &GuiTextRun, rect: [f32; 4], color: [f32; 4]) -> GuiQuad {
    GuiQuad {
        rotation_degrees: run.rotation_degrees,
        rotation_origin: run.rotation_origin,
        clip_mask: run.clip_mask,
        ..GuiQuad::new(rect, color).with_clip(run.clip_rect)
    }
}

fn decorated_spans(line: &TextLine, rich: &RichText) -> Vec<(usize, usize, u32)> {
    let mut spans: Vec<(usize, usize, u32)> = Vec::new();
    for (index, glyph) in line.glyphs.iter().enumerate() {
        let decorated = rich
            .runs
            .get(glyph.run as usize)
            .is_some_and(|run| run.style.decorated());
        if !decorated {
            continue;
        }
        match spans.last_mut() {
            Some(span) if span.2 == glyph.run && span.1 + 1 == index => span.1 = index,
            _ => spans.push((index, index, glyph.run)),
        }
    }
    spans
}

#[derive(Default)]
pub(super) struct TextQuadCache {
    generation: Option<u64>,
    fallbacks: u64,
    runs: Vec<CachedTextRun>,
    #[cfg(any(test, feature = "test-support"))]
    pub(super) expansions: usize,
}

struct CachedTextRun {
    run: GuiTextRun,
    quads: Vec<GuiQuad>,
    glyphs: Vec<usize>,
    reusable: bool,
}

impl TextQuadCache {
    pub(super) fn fallbacks_current(&self) -> bool {
        self.fallbacks == text_metrics::fallback_generation()
    }

    fn invalidate_for_atlas(&mut self, generation: u64) {
        if self.generation != Some(generation) {
            self.runs.clear();
            self.generation = Some(generation);
        }
    }
}

fn expand_render_data_once(
    atlas: &mut GlyphAtlas,
    queue: &wgpu::Queue,
    data: &GuiRenderData,
    cache: &mut rustc_hash::FxHashMap<TextLayoutKey, TextLayout>,
    text_quads: &mut TextQuadCache,
    quads: &mut Vec<GuiQuad>,
    run_starts: &mut Vec<usize>,
) -> anyhow::Result<()> {
    quads.clear();
    quads.reserve(data.quads.len());
    run_starts.clear();
    let mut text_runs = data.text_runs.iter().enumerate().peekable();
    for boundary in 0..=data.quads.len() {
        while text_runs
            .peek()
            .is_some_and(|(_, run)| run.after_quad == boundary)
        {
            let (index, run) = text_runs.next().expect("peeked text run");
            run_starts.push(quads.len());
            if text_quads
                .runs
                .get(index)
                .is_some_and(|previous| previous.reusable)
            {
                quads.extend_from_slice(&text_quads.runs[index].quads);
                continue;
            }
            let mut expanded = text_quads
                .runs
                .get_mut(index)
                .map(|previous| std::mem::take(&mut previous.quads))
                .unwrap_or_default();
            let mut glyphs = text_quads
                .runs
                .get_mut(index)
                .map(|previous| std::mem::take(&mut previous.glyphs))
                .unwrap_or_default();
            expanded.clear();
            glyphs.clear();
            expand_text_run(atlas, queue, run, cache, &mut expanded, &mut glyphs)?;
            for quad in &mut expanded {
                quad.effect = run.effect;
            }
            glyphs.sort_unstable();
            glyphs.dedup();
            quads.extend_from_slice(&expanded);
            if let Some(slot) = text_quads.runs.get_mut(index) {
                slot.run.clone_from(run);
                slot.quads = expanded;
                slot.glyphs = glyphs;
                slot.reusable = true;
            } else {
                text_quads.runs.push(CachedTextRun {
                    run: run.clone(),
                    quads: expanded,
                    glyphs,
                    reusable: true,
                });
            }
            #[cfg(any(test, feature = "test-support"))]
            {
                text_quads.expansions += 1;
            }
        }
        if let Some(quad) = data.quads.get(boundary) {
            quads.push(match quad.surface {
                GuiSurface::Vector { icon } => resolve_vector_quad(atlas, queue, *quad, icon)?,
                _ => *quad,
            });
        }
    }
    text_quads.runs.truncate(data.text_runs.len());
    run_starts.push(quads.len());
    Ok(())
}

fn expand_text_run(
    atlas: &mut GlyphAtlas,
    queue: &wgpu::Queue,
    run: &GuiTextRun,
    cache: &mut rustc_hash::FxHashMap<TextLayoutKey, TextLayout>,
    quads: &mut Vec<GuiQuad>,
    glyphs: &mut Vec<usize>,
) -> anyhow::Result<()> {
    let max_width = run.wrapped.then_some(run.rect[2]);
    let key = text_layout_key(run);
    let layout = match cache.get(&key) {
        Some(layout) => layout,
        None => cache.entry(key).or_insert_with(|| match &run.rich {
            Some(rich) => {
                text_metrics::layout_rich_text(&rich.text, rich.spec, run.style, max_width)
            }
            None => text_metrics::layout_text(&run.text, run.style, max_width),
        }),
    };
    let visible = run.max_visible;
    let y_offset = match run.y_alignment {
        TextYAlignment::Top => 0.0,
        TextYAlignment::Center => (run.rect[3] - layout.aligned_height) * 0.5,
        TextYAlignment::Bottom => run.rect[3] - layout.aligned_height,
    };
    let rotated = run.rotation_degrees.abs() > f32::EPSILON;
    let font_size = run.style.font_size;
    let size = f32::from(font_size);
    let rich = run.rich.as_ref().filter(|rich| !rich.stroke);
    for (index, line) in layout.lines.iter().enumerate() {
        let top = run.rect[1] + y_offset + index as f32 * layout.line_step;
        if !rotated
            && let Some(clip) = run.clip_rect
            && (top + layout.line_step < clip.y || top > clip.y + clip.h)
        {
            continue;
        }
        let x_offset = match run.x_alignment {
            TextXAlignment::Left => 0.0,
            TextXAlignment::Center => (run.rect[2] - line.width) * 0.5,
            TextXAlignment::Right => run.rect[2] - line.width,
        };
        let line_origin = run.rect[0] + x_offset;
        let baseline = top + layout.ascent;
        let baseline = if rotated { baseline } else { baseline.round() };
        let spans = rich
            .map(|rich| decorated_spans(line, &rich.text))
            .unwrap_or_default();
        for &(first, last, run_index) in &spans {
            let Some(mark) = rich
                .and_then(|rich| rich.text.runs.get(run_index as usize))
                .and_then(|span| span.style.mark)
            else {
                continue;
            };
            let from = line_origin + line.glyphs[first].x;
            let to = line_origin + line.glyphs[last].x + line.glyphs[last].advance;
            let alpha =
                (1.0 - mark.transparency).clamp(0.0, 1.0) * rich.map_or(1.0, |rich| rich.fade);
            quads.push(decoration_quad(
                run,
                [
                    from.round(),
                    top.round(),
                    (to - from).round().max(1.0),
                    layout.line_step,
                ],
                [mark.color[0], mark.color[1], mark.color[2], alpha],
            ));
        }
        let clip_x = run.clip_rect.filter(|_| !rotated);
        for glyph in &line.glyphs {
            if visible.is_some_and(|limit| glyph.cluster >= limit)
                || glyph.character.is_whitespace()
            {
                continue;
            }
            if let Some(image) = inline_image_of(run, glyph) {
                if let Some(quad) = rich
                    .and_then(|_| inline_image_quad(run, image, line_origin + glyph.x, top, size))
                {
                    quads.push(match quad.surface {
                        GuiSurface::Vector { icon } => {
                            resolve_vector_quad(atlas, queue, quad, icon)?
                        }
                        _ => quad,
                    });
                }
                continue;
            }
            let pen = line_origin + glyph.x;
            if let Some(clip) = clip_x
                && (pen + glyph.advance < clip.x - size || pen > clip.x + clip.w + size)
            {
                continue;
            }
            let (origin, phase) = if rotated {
                (pen, 0)
            } else {
                quantize_position(pen, font_size)
            };
            let (entry, used) =
                atlas.get_glyph_with_usage(queue, glyph.font, glyph.glyph_id, font_size, phase)?;
            glyphs.push(used);
            if entry.size[0] <= 0.0 || entry.size[1] <= 0.0 {
                continue;
            }
            let rect = [
                origin + entry.left,
                baseline + glyph.y - entry.top,
                entry.size[0],
                entry.size[1],
            ];
            let style = rich
                .and_then(|rich| rich.text.runs.get(glyph.run as usize))
                .map(|span| &span.style);
            quads.push(GuiQuad {
                rect,
                uv_rect: entry.uv_rect,
                color: glyph_color(run, style),
                rotation_degrees: run.rotation_degrees,
                rotation_origin: run.rotation_origin,
                transform: run.transform,
                clip_rect: run.clip_rect,
                corner_radii: [0.0; 4],
                surface: GuiSurface::Glyph {
                    text_px: f32::from(font_size),
                },
                fill_gradient: run.gradient,
                clip_mask: run.clip_mask,
                effect: run.effect,
                paint_transform: paint_transform_within(rect, run.rect),
            });
        }
        let thickness = (size / 14.0).round().max(1.0);
        for &(first, last, run_index) in &spans {
            let Some(style) = rich
                .and_then(|rich| rich.text.runs.get(run_index as usize))
                .map(|span| span.style)
            else {
                continue;
            };
            let from = (line_origin + line.glyphs[first].x).round();
            let to = (line_origin + line.glyphs[last].x + line.glyphs[last].advance).round();
            let color = glyph_color(run, Some(&style));
            if style.underline {
                let y = (baseline + (size * 0.12).max(1.0)).round();
                quads.push(decoration_quad(
                    run,
                    [from, y, (to - from).max(1.0), thickness],
                    color,
                ));
            }
            if style.strikethrough {
                let y = (baseline - size * 0.28).round();
                quads.push(decoration_quad(
                    run,
                    [from, y, (to - from).max(1.0), thickness],
                    color,
                ));
            }
        }
    }
    Ok(())
}

fn inline_image_of<'a>(
    run: &'a GuiTextRun,
    glyph: &text_metrics::PositionedGlyph,
) -> Option<(&'a text_metrics::rich_text::RichImage, GuiInlineImage)> {
    if glyph.character != text_metrics::rich_text::IMAGE {
        return None;
    }
    let rich = run.rich.as_ref()?;
    let image = rich.text.runs.get(glyph.run as usize)?.style.image?;
    let index = usize::from(image) - 1;
    Some((rich.text.images.get(index)?, *rich.images.get(index)?))
}

fn inline_image_quad(
    run: &GuiTextRun,
    (image, source): (&text_metrics::rich_text::RichImage, GuiInlineImage),
    left: f32,
    top: f32,
    size: f32,
) -> Option<GuiQuad> {
    let [width, height] = image.size(size);
    let alpha = run.color[3] * (1.0 - image.transparency).clamp(0.0, 1.0);
    if width <= 0.0 || height <= 0.0 || alpha <= 0.0 {
        return None;
    }
    let mut rect = [left, top + (size - height) * 0.5, width, height];
    if run.rotation_degrees.abs() <= f32::EPSILON {
        rect = rect.map(f32::round);
    }
    let surface = match source {
        GuiInlineImage::Raster(index) => GuiSurface::Image {
            image: index,
            slice: None,
            pixelated: false,
            fit: GuiImageFit::Stretch,
        },
        GuiInlineImage::Vector(icon) => GuiSurface::Vector { icon },
        GuiInlineImage::Missing => return None,
    };
    let uv_rect = match (source, image.rect) {
        (GuiInlineImage::Raster(_), Some(cell)) => cell,
        (GuiInlineImage::Raster(_), None) => [0.0; 4],
        _ => [0.0, 0.0, 1.0, 1.0],
    };
    Some(GuiQuad {
        rect,
        uv_rect,
        color: [image.color[0], image.color[1], image.color[2], alpha],
        rotation_degrees: run.rotation_degrees,
        rotation_origin: run.rotation_origin,
        transform: run.transform,
        clip_rect: run.clip_rect,
        corner_radii: [0.0; 4],
        surface,
        fill_gradient: None,
        clip_mask: run.clip_mask,
        paint_transform: [1.0, 1.0, 0.0, 0.0],
        effect: run.effect,
    })
}

fn resolve_vector_quad(
    atlas: &mut GlyphAtlas,
    queue: &wgpu::Queue,
    quad: GuiQuad,
    icon: u16,
) -> anyhow::Result<GuiQuad> {
    let snapped = if quad.rotation_degrees.abs() <= f32::EPSILON {
        [
            quad.rect[0].round(),
            quad.rect[1].round(),
            quad.rect[2].round().max(0.0),
            quad.rect[3].round().max(0.0),
        ]
    } else {
        quad.rect
    };
    let key = VectorKey {
        icon,
        width: snapped[2].round().clamp(0.0, MAX_VECTOR_SIZE as f32) as u16,
        height: snapped[3].round().clamp(0.0, MAX_VECTOR_SIZE as f32) as u16,
    };
    let Some(uv_rect) = atlas.get_vector(queue, key)? else {
        return Ok(GuiQuad {
            color: [0.0; 4],
            surface: GuiSurface::Glyph { text_px: 0.0 },
            ..quad
        });
    };
    Ok(GuiQuad {
        rect: [snapped[0], snapped[1], key.width as f32, key.height as f32],
        uv_rect,
        surface: GuiSurface::Glyph { text_px: 0.0 },
        ..quad
    })
}

fn paint_transform_within(quad: [f32; 4], region: [f32; 4]) -> [f32; 4] {
    let width = if region[2].abs() > f32::EPSILON {
        region[2]
    } else {
        1.0
    };
    let height = if region[3].abs() > f32::EPSILON {
        region[3]
    } else {
        1.0
    };
    [
        quad[2] / width,
        quad[3] / height,
        (quad[0] - region[0]) / width,
        (quad[1] - region[1]) / height,
    ]
}

fn build_paint_table(
    gradients: &[GuiGradient],
    ramp_rows: u32,
    table: &mut Vec<GuiPaintEntry>,
    rows: &mut Vec<f32>,
) {
    table.clear();
    rows.clear();
    table.push(GuiPaintEntry::default());
    for (index, gradient) in gradients.iter().enumerate() {
        let Some(ramp) = GradientRamps::row_coordinate(index, ramp_rows) else {
            rows.push(0.0);
            continue;
        };
        table.push(match gradient.kind {
            GuiGradientKind::Linear { direction } => GuiPaintEntry {
                sweep: [0.0, ramp, direction[0], direction[1]],
                shape: [0.0; 4],
            },
            GuiGradientKind::Radial {
                center,
                radius,
                aspect,
            } => GuiPaintEntry {
                sweep: [1.0, ramp, 0.0, 0.0],
                shape: [center[0], center[1], radius, aspect],
            },
            GuiGradientKind::Angular {
                center,
                start_turns,
            } => GuiPaintEntry {
                sweep: [2.0, ramp, 0.0, 0.0],
                shape: [center[0], center[1], start_turns, 0.0],
            },
        });
        rows.push((table.len() - 1) as f32);
    }
}

fn build_clip_table(
    quads: &[GuiQuad],
    table: &mut Vec<GuiClipEntry>,
    rows: &mut Vec<f32>,
    indices: &mut FxHashMap<[u32; 12], usize>,
) {
    table.clear();
    table.push(GuiClipEntry::default());
    rows.clear();
    rows.reserve(quads.len());
    indices.clear();
    let mut last_mask: Option<(asterune_runtime::gui::GuiClipMask, usize)> = None;
    let mut last = None;
    for quad in quads {
        let Some(mask) = &quad.clip_mask else {
            rows.push(0.0);
            continue;
        };
        if let Some((prev_mask, index)) = &last_mask
            && prev_mask == mask
        {
            rows.push(*index as f32);
            continue;
        }
        let entry = GuiClipEntry::from_mask(mask);
        if let Some((resident, index)) = last
            && resident == entry
        {
            last_mask = Some((*mask, index));
            rows.push(index as f32);
            continue;
        }
        let floats: &[f32] = bytemuck::cast_slice(std::slice::from_ref(&entry));
        let mut key = [0; 12];
        let comparable = !floats.iter().any(|value| value.is_nan());
        for (bits, value) in key.iter_mut().zip(floats) {
            *bits = if *value == 0.0 { 0 } else { value.to_bits() };
        }
        let index = if comparable {
            *indices.entry(key).or_insert_with(|| {
                table.push(entry);
                table.len() - 1
            })
        } else {
            table.push(entry);
            table.len() - 1
        };
        last = Some((entry, index));
        last_mask = Some((*mask, index));
        rows.push(index as f32);
    }
}

#[derive(Clone, Debug, Default)]
pub(super) struct EffectPlan {
    pub(super) pipeline: Option<u16>,
    pub(super) row: u32,
    pub(super) center: [f32; 2],
    pub(super) target: EffectTarget,
    pub(super) overflow: f32,
    pub(super) behind: u16,
    pub(super) clip_rect: Option<GuiClipRect>,
    pub(super) clip_mask: Option<asterune_runtime::gui::GuiClipMask>,
    pub(super) layer: Option<LayerPlan>,
}

#[derive(Clone, Debug, Default)]
pub(super) struct LayerPlan {
    pub(super) element: u64,
    pub(super) content: std::ops::Range<usize>,
    pub(super) bounds: [u32; 4],
}

#[derive(Clone, Debug, Default)]
pub(super) struct GuiLayerBatches {
    pub(super) element: u64,
    pub(super) batches: Vec<GuiBatch>,
    pub(super) bounds: [u32; 4],
    pub(super) row: u32,
}

#[derive(Default)]
pub(super) struct GuiInstanceData {
    pub(super) instances: Vec<GuiInstance>,
    pub(super) batches: Vec<GuiBatch>,
    pub(super) layers: Vec<GuiLayerBatches>,
    pub(super) paints: Vec<GuiPaintEntry>,
    pub(super) clips: Vec<GuiClipEntry>,
    pub(super) points: Vec<[f32; 4]>,
    paint_rows: Vec<f32>,
    clip_rows: Vec<f32>,
    pub(super) quad_instance: Vec<u32>,
    clip_indices: FxHashMap<[u32; 12], usize>,
}

#[cfg(test)]
pub(super) fn prepare_instances(
    quads: &[GuiQuad],
    gradients: &[GuiGradient],
    viewport: (u32, u32),
    scene_uvs: &[[f32; 4]],
) -> GuiInstanceData {
    prepare_instances_with_paths(quads, gradients, &[], viewport, scene_uvs)
}

#[cfg(test)]
pub(super) fn prepare_instances_with_paths(
    quads: &[GuiQuad],
    gradients: &[GuiGradient],
    paths: &[GuiPath],
    viewport: (u32, u32),
    scene_uvs: &[[f32; 4]],
) -> GuiInstanceData {
    let mut prepared = GuiInstanceData::default();
    prepare_instances_into(
        quads,
        gradients,
        paths,
        RAMP_CAPACITY,
        viewport,
        scene_uvs,
        &[],
        &[],
        &mut prepared,
        true,
    );
    prepared
}

const MAX_TILES: f32 = 4096.0;

pub(super) fn image_pieces(
    quad: &GuiQuad,
    slot: Option<&GuiImageSlot>,
    slice: Option<GuiSlice>,
    fit: super::types::GuiImageFit,
) -> Vec<([f32; 4], [f32; 4])> {
    let Some(slot) = slot else {
        return Vec::new();
    };
    let [width, height] = slot.size;
    if width <= 0.0 || height <= 0.0 {
        return Vec::new();
    }
    let [mut sx, mut sy, mut sw, mut sh] = quad.uv_rect;
    if sw <= 0.0 || sh <= 0.0 {
        (sx, sy, sw, sh) = (0.0, 0.0, width, height);
    }
    sx = sx.clamp(0.0, width);
    sy = sy.clamp(0.0, height);
    sw = sw.min(width - sx);
    sh = sh.min(height - sy);
    if sw <= 0.0 || sh <= 0.0 {
        return Vec::new();
    }
    let atlas = |x: f32, y: f32, w: f32, h: f32| {
        [
            slot.uv[0] + x / width * slot.uv[2],
            slot.uv[1] + y / height * slot.uv[3],
            w / width * slot.uv[2],
            h / height * slot.uv[3],
        ]
    };
    let [rx, ry, rw, rh] = quad.rect;
    let Some(slice) = slice
        .filter(|slice| slice.center[2] > slice.center[0] && slice.center[3] > slice.center[1])
    else {
        return fitted_pieces(pixel_exact(quad, sw, sh), [sx, sy, sw, sh], fit, atlas);
    };

    let left = slice.center[0].clamp(0.0, sw);
    let top = slice.center[1].clamp(0.0, sh);
    let right = (sw - slice.center[2]).clamp(0.0, sw - left);
    let bottom = (sh - slice.center[3]).clamp(0.0, sh - top);
    let scale = if slice.scale.is_finite() {
        slice.scale.max(0.0)
    } else {
        1.0
    };
    let fit = |a: f32, b: f32, room: f32| {
        let total = (a + b) * scale;
        let shrink = if total > room && total > 0.0 {
            room / total
        } else {
            1.0
        };
        (a * scale * shrink, b * scale * shrink)
    };
    let (screen_left, screen_right) = fit(left, right, rw);
    let (screen_top, screen_bottom) = fit(top, bottom, rh);

    let columns = [
        (rx, screen_left, sx, left),
        (
            rx + screen_left,
            rw - screen_left - screen_right,
            sx + left,
            sw - left - right,
        ),
        (rx + rw - screen_right, screen_right, sx + sw - right, right),
    ];
    let rows = [
        (ry, screen_top, sy, top),
        (
            ry + screen_top,
            rh - screen_top - screen_bottom,
            sy + top,
            sh - top - bottom,
        ),
        (
            ry + rh - screen_bottom,
            screen_bottom,
            sy + sh - bottom,
            bottom,
        ),
    ];
    let mut pieces = Vec::with_capacity(9);
    for (y, h, source_y, source_h) in rows {
        for (x, w, source_x, source_w) in columns {
            if w > 0.0 && h > 0.0 && source_w > 0.0 && source_h > 0.0 {
                pieces.push(([x, y, w, h], atlas(source_x, source_y, source_w, source_h)));
            }
        }
    }
    pieces
}

fn pixel_exact(quad: &GuiQuad, width: f32, height: f32) -> [f32; 4] {
    let [x, y, w, h] = quad.rect;
    if quad.rotation_degrees.abs() > f32::EPSILON
        || (w - width).abs() > 1.0
        || (h - height).abs() > 1.0
    {
        return quad.rect;
    }
    [
        (x + (w - width) * 0.5).round(),
        (y + (h - height) * 0.5).round(),
        width,
        height,
    ]
}

fn fitted_pieces(
    rect: [f32; 4],
    source: [f32; 4],
    fit: super::types::GuiImageFit,
    atlas: impl Fn(f32, f32, f32, f32) -> [f32; 4],
) -> Vec<([f32; 4], [f32; 4])> {
    use super::types::GuiImageFit;
    let [rx, ry, rw, rh] = rect;
    let [sx, sy, sw, sh] = source;
    match fit {
        GuiImageFit::Stretch => vec![(rect, atlas(sx, sy, sw, sh))],
        GuiImageFit::Fit => {
            let scale = (rw / sw).min(rh / sh);
            let (w, h) = (sw * scale, sh * scale);
            vec![(
                [rx + (rw - w) * 0.5, ry + (rh - h) * 0.5, w, h],
                atlas(sx, sy, sw, sh),
            )]
        }
        GuiImageFit::Crop => {
            let scale = (rw / sw).max(rh / sh);
            let (w, h) = (rw / scale, rh / scale);
            vec![(rect, atlas(sx + (sw - w) * 0.5, sy + (sh - h) * 0.5, w, h))]
        }
        GuiImageFit::Tile([tile_w, tile_h]) => {
            if !(tile_w > 0.0 && tile_h > 0.0) {
                return Vec::new();
            }
            let across = (rw / tile_w).ceil().max(1.0);
            let down = (rh / tile_h).ceil().max(1.0);
            let grow = ((across * down) / MAX_TILES).sqrt().max(1.0);
            let (tile_w, tile_h) = (tile_w * grow, tile_h * grow);
            let mut pieces = Vec::new();
            let mut y = 0.0;
            while y < rh {
                let h = tile_h.min(rh - y);
                let mut x = 0.0;
                while x < rw {
                    let w = tile_w.min(rw - x);
                    pieces.push((
                        [rx + x, ry + y, w, h],
                        atlas(sx, sy, sw * w / tile_w, sh * h / tile_h),
                    ));
                    x += tile_w;
                }
                y += tile_h;
            }
            pieces
        }
    }
}

pub(super) fn prepare_instances_into(
    quads: &[GuiQuad],
    gradients: &[GuiGradient],
    paths: &[GuiPath],
    ramp_rows: u32,
    viewport: (u32, u32),
    scene_uvs: &[[f32; 4]],
    image_slots: &[Option<GuiImageSlot>],
    effects: &[EffectPlan],
    prepared: &mut GuiInstanceData,
    optimize_clips: bool,
) {
    build_paint_table(
        gradients,
        ramp_rows,
        &mut prepared.paints,
        &mut prepared.paint_rows,
    );
    build_clip_table(
        quads,
        &mut prepared.clips,
        &mut prepared.clip_rows,
        &mut prepared.clip_indices,
    );
    let GuiInstanceData {
        instances,
        batches,
        layers,
        clips,
        points,
        paint_rows,
        clip_rows,
        quad_instance,
        ..
    } = prepared;
    points.clear();
    points.push([0.0; 4]);
    instances.clear();
    instances.reserve(quads.len());
    quad_instance.clear();
    quad_instance.reserve(quads.len() + 1);
    batches.clear();
    layers.clear();
    let paint_row = |gradient: Option<u16>| {
        gradient
            .and_then(|index| paint_rows.get(usize::from(index)).copied())
            .unwrap_or(0.0)
    };
    let mut opening: Vec<&EffectPlan> = effects
        .iter()
        .filter(|plan| plan.pipeline.is_some())
        .filter(|plan| {
            plan.layer
                .as_ref()
                .is_some_and(|layer| !layer.content.is_empty())
        })
        .collect();
    opening.sort_by_key(|plan| {
        let content = &plan.layer.as_ref().expect("filtered to layers").content;
        (content.start, std::cmp::Reverse(content.end))
    });
    let mut opening = opening.into_iter().peekable();
    let mut open: Vec<(usize, usize)> = Vec::new();
    let mut taken = 0u32;
    let mut captured: Vec<Option<u32>> = vec![None; effects.len()];
    for (index, quad) in quads.iter().enumerate() {
        quad_instance.push(instances.len() as u32);
        while open.last().is_some_and(|(_, end)| *end <= index) {
            open.pop();
        }
        while let Some(plan) = opening.next_if(|plan| {
            plan.layer
                .as_ref()
                .is_some_and(|layer| layer.content.start <= index)
        }) {
            let layer = plan.layer.as_ref().expect("filtered to layers");
            if layer.content.end <= index {
                continue;
            }
            let Some(scissor) = scissor_rect(plan.clip_rect, viewport) else {
                continue;
            };
            let clip_row = plan.clip_mask.as_ref().map_or(0.0, |mask| {
                clips.push(GuiClipEntry::from_mask(mask));
                (clips.len() - 1) as f32
            });
            let list = layers.len();
            let [x, y, w, h] = layer.bounds;
            instances.push(GuiInstance {
                color: [1.0; 4],
                screen_rect: [x as f32, y as f32, w as f32, h as f32],
                uv_rect: [0.0, 0.0, 1.0, 1.0],
                rotation: [1.0, 0.0, 0.0, 0.0],
                radii: [0.0; 4],
                stroke_color: [0.0; 4],
                shape: [MODE_LAYER, 0.0, 0.0, 0.0],
                effect: [0.0; 4],
                paint_transform: [1.0, 1.0, 0.0, 0.0],
                slots: [0.0, 0.0, clip_row, 0.0],
                transform: GuiInstance::UPRIGHT[0],
                transform_offset: GuiInstance::UPRIGHT[1],
                effect_row: [plan.row as f32, plan.center[0], plan.center[1], 0.0],
            });
            let into = match open.last() {
                Some((list, _)) => &mut layers[*list].batches,
                None => &mut *batches,
            };
            taken += u32::from(plan.behind > 0);
            push_batch(
                into,
                GuiBatch {
                    first_instance: instances.len() as u32 - 1,
                    instance_count: 1,
                    scissor,
                    backdrop: plan.behind,
                    pipeline: plan.pipeline.map_or(0, |slot| slot + 1),
                    layer: list as u16 + 1,
                },
            );
            layers.push(GuiLayerBatches {
                element: layer.element,
                batches: Vec::new(),
                bounds: layer.bounds,
                row: plan.row,
            });
            open.push((list, layer.content.end));
        }
        let list = open.last().map(|(list, _)| *list);
        let batches: &mut Vec<GuiBatch> = match list {
            Some(list) => &mut layers[list].batches,
            None => &mut *batches,
        };
        let effect = quad
            .effect
            .and_then(|index| effects.get(usize::from(index)))
            .filter(|plan| plan.pipeline.is_some() && plan.layer.is_none());
        let stroked = match &quad.surface {
            GuiSurface::Shape { stroke } => stroke.thickness > 0.0 && stroke.color[3] > 0.0,
            _ => false,
        };
        if quad.rect[2] <= 0.0
            || quad.rect[3] <= 0.0
            || (quad.color[3] <= 0.0 && !stroked && effect.is_none())
        {
            continue;
        }
        let clipped;
        let quad = if optimize_clips
            && quad.clip_rect.is_some()
            && quad.rotation_degrees == 0.0
            && quad.fill_gradient.is_none()
            && quad.corner_radii.iter().all(|radius| *radius <= 0.0)
            && matches!(quad.surface, GuiSurface::Glyph { .. })
        {
            let Some(value) = clip_glyph(*quad, viewport) else {
                continue;
            };
            clipped = value;
            &clipped
        } else {
            quad
        };
        let reach = effect
            .filter(|plan| plan.target == EffectTarget::Fill)
            .map_or(0.0, |plan| plan.overflow);
        let Some(scissor) = (if optimize_clips {
            quad_scissor(quad, viewport, reach)
        } else {
            scissor_rect(quad.clip_rect, viewport)
        }) else {
            continue;
        };
        let (sin, cos) = if quad.rotation_degrees == 0.0 {
            (0.0, 1.0)
        } else {
            quad.rotation_degrees.to_radians().sin_cos()
        };
        if let GuiSurface::Path { path } = quad.surface {
            let Some(path) = paths.get(path as usize) else {
                continue;
            };
            let clip_row = clip_rows.get(index).copied().unwrap_or(0.0);
            let from = instances.len();
            path_instances(
                quad,
                path,
                (sin, cos),
                paint_row(path.gradient),
                clip_row,
                points,
                instances,
            );
            for instance in from..instances.len() {
                push_batch(batches, GuiBatch::plain(instance as u32, scissor));
            }
            continue;
        }
        let stroke = match quad.surface {
            GuiSurface::Shape { stroke } => stroke,
            _ => GuiStroke::default(),
        };
        let paint_effect = match quad.surface {
            GuiSurface::Shadow {
                blur,
                spread,
                offset,
                ..
            } => [blur, spread, offset[0], offset[1]],
            GuiSurface::Glyph { text_px } => [text_px, 0.0, 0.0, 0.0],
            GuiSurface::Shape { stroke } => [
                stroke.dash[0],
                stroke.dash[1],
                f32::from(u8::from(stroke.square)),
                0.0,
            ],
            GuiSurface::Backdrop { saturation, .. } => [saturation, 0.0, 0.0, 0.0],
            _ => [0.0; 4],
        };
        let mut backdrop = match (quad.surface, quad.effect, effect) {
            (GuiSurface::Backdrop { blur, .. }, ..) => {
                taken += 1;
                blur.round().clamp(1.0, 512.0) as u16
            }
            (_, Some(at), Some(plan)) if plan.behind > 0 => {
                let own = &mut captured[usize::from(at)];
                if *own == Some(taken) {
                    0
                } else {
                    taken += 1;
                    *own = Some(taken);
                    plan.behind
                }
            }
            _ => 0,
        };
        let uv_rect = match quad.surface {
            GuiSurface::Scene { view } => scene_uvs
                .get(view as usize)
                .copied()
                .unwrap_or(quad.uv_rect),
            _ => quad.uv_rect,
        };
        let image_word = match quad.surface {
            GuiSurface::Image {
                image, pixelated, ..
            } => {
                let page = image_slots
                    .get(image as usize)
                    .and_then(Option::as_ref)
                    .map_or(0, |slot| slot.layer);
                (page * 2 + u32::from(pixelated)) as f32
            }
            _ => 0.0,
        };
        let image_pieces = match quad.surface {
            GuiSurface::Image {
                image, slice, fit, ..
            } => Some(image_pieces(
                quad,
                image_slots.get(image as usize).and_then(Option::as_ref),
                slice,
                fit,
            )),
            _ => None,
        };
        let single_piece = [(quad.rect, uv_rect)];
        let moved = GuiInstance::moved_by(quad.transform);
        let pipeline = effect
            .and_then(|plan| plan.pipeline)
            .map_or(0, |slot| slot + 1);
        let effect_row = effect.map_or([0.0; 4], |plan| {
            [plan.row as f32, plan.center[0], plan.center[1], 0.0]
        });
        for &(screen_rect, uv_rect) in image_pieces.as_deref().unwrap_or(&single_piece) {
            instances.push(GuiInstance {
                color: quad.color,
                screen_rect,
                uv_rect,
                rotation: [cos, sin, quad.rotation_origin[0], quad.rotation_origin[1]],
                radii: quad.corner_radii,
                stroke_color: stroke.color,
                shape: [
                    quad.surface.mode(),
                    stroke.thickness,
                    stroke.center,
                    quad.surface.padding().max(reach),
                ],
                effect: paint_effect,
                paint_transform: quad.paint_transform,
                slots: [
                    paint_row(quad.fill_gradient),
                    paint_row(stroke.gradient),
                    clip_rows.get(index).copied().unwrap_or(0.0),
                    image_word,
                ],
                transform: moved[0],
                transform_offset: moved[1],
                effect_row,
            });
            push_batch(
                batches,
                GuiBatch {
                    backdrop: std::mem::take(&mut backdrop),
                    pipeline,
                    ..GuiBatch::plain(instances.len() as u32 - 1, scissor)
                },
            );
        }
    }
    quad_instance.push(instances.len() as u32);
}

#[allow(clippy::too_many_arguments)]
pub(super) fn try_patch_text_runs(
    atlas: &mut GlyphAtlas,
    queue: &wgpu::Queue,
    viewport: (u32, u32),
    data: &GuiRenderData,
    prev_data: &mut GuiRenderData,
    cache: &mut rustc_hash::FxHashMap<TextLayoutKey, TextLayout>,
    text_quads: &mut TextQuadCache,
    expanded_quads: &mut [GuiQuad],
    run_starts: &[usize],
    prepared: &mut GuiInstanceData,
    instance_buffer: &wgpu::Buffer,
    optimize_clips: bool,
) -> anyhow::Result<bool> {
    if !data.effects.is_empty()
        || !prev_data.effects.is_empty()
        || !prepared.layers.is_empty()
        || prepared.instances.is_empty()
        || data.text_runs.is_empty()
        || data.text_runs.len() != prev_data.text_runs.len()
        || text_quads.runs.len() != data.text_runs.len()
        || run_starts.len() != data.text_runs.len() + 1
        || prepared.quad_instance.len() != expanded_quads.len() + 1
        || data.gradients != prev_data.gradients
        || data.paths != prev_data.paths
        || data.scene_views != prev_data.scene_views
        || data.images != prev_data.images
        || data.shaders != prev_data.shaders
        || data.quads != prev_data.quads
    {
        return Ok(false);
    }
    let generation = atlas.generation();
    if text_quads.generation != Some(generation) {
        return Ok(false);
    }
    let mut dirty = Vec::new();
    for (i, (run, prev)) in data.text_runs.iter().zip(&prev_data.text_runs).enumerate() {
        if run == prev {
            continue;
        }
        if run.after_quad != prev.after_quad
            || run.clip_rect != prev.clip_rect
            || run.clip_mask != prev.clip_mask
            || run.rich.is_some()
            || prev.rich.is_some()
            || run.effect.is_some()
            || prev.effect.is_some()
            || run.gradient.is_some()
            || prev.gradient.is_some()
        {
            return Ok(false);
        }
        dirty.push(i);
    }
    if dirty.is_empty() || dirty.len() > data.text_runs.len() / 2 {
        return Ok(false);
    }
    retain_visible_text_layouts(data, cache);
    let mut dirty_cursor = 0usize;
    for (i, cached) in text_quads.runs.iter().enumerate() {
        if dirty.get(dirty_cursor) == Some(&i) {
            dirty_cursor += 1;
        } else {
            atlas.touch_glyph_usage(&cached.glyphs);
        }
    }
    struct Patch {
        run_index: usize,
        q_start: usize,
        inst_start: usize,
        quads: Vec<GuiQuad>,
        glyphs: Vec<usize>,
        instances: Vec<GuiInstance>,
    }
    let mut patches = Vec::with_capacity(dirty.len());
    for &i in &dirty {
        let q_start = run_starts[i];
        let q_len = text_quads.runs[i].quads.len();
        if q_len == 0 || q_start + q_len > expanded_quads.len() {
            return Ok(false);
        }
        let inst_start = prepared.quad_instance[q_start] as usize;
        let inst_end = prepared.quad_instance[q_start + q_len] as usize;
        if inst_end - inst_start != q_len {
            return Ok(false);
        }
        let b_idx = prepared
            .batches
            .partition_point(|b| (b.first_instance + b.instance_count) as usize <= inst_start);
        let Some(batch) = prepared.batches.get(b_idx) else {
            return Ok(false);
        };
        if (batch.first_instance as usize) > inst_start
            || ((batch.first_instance + batch.instance_count) as usize) < inst_end
            || batch.backdrop != 0
            || batch.pipeline != 0
            || batch.layer != 0
        {
            return Ok(false);
        }
        let expected_scissor = batch.scissor;
        let clip_row = prepared.clip_rows.get(q_start).copied().unwrap_or(0.0);
        let mut new_quads = Vec::with_capacity(q_len);
        let mut new_glyphs = Vec::with_capacity(q_len);
        expand_text_run(
            atlas,
            queue,
            &data.text_runs[i],
            cache,
            &mut new_quads,
            &mut new_glyphs,
        )?;
        if atlas.generation() != generation || new_quads.len() != q_len {
            return Ok(false);
        }
        new_glyphs.sort_unstable();
        new_glyphs.dedup();
        let mut new_instances = Vec::with_capacity(q_len);
        for raw_quad in &new_quads {
            if raw_quad.rect[2] <= 0.0 || raw_quad.rect[3] <= 0.0 || raw_quad.color[3] <= 0.0 {
                return Ok(false);
            }
            let clipped;
            let quad = if optimize_clips
                && raw_quad.clip_rect.is_some()
                && raw_quad.rotation_degrees == 0.0
                && raw_quad.fill_gradient.is_none()
                && raw_quad.corner_radii.iter().all(|radius| *radius <= 0.0)
                && matches!(raw_quad.surface, GuiSurface::Glyph { .. })
            {
                let Some(value) = clip_glyph(*raw_quad, viewport) else {
                    return Ok(false);
                };
                clipped = value;
                &clipped
            } else {
                raw_quad
            };
            let Some(scissor) = (if optimize_clips {
                quad_scissor(quad, viewport, 0.0)
            } else {
                scissor_rect(quad.clip_rect, viewport)
            }) else {
                return Ok(false);
            };
            if scissor != expected_scissor {
                return Ok(false);
            }
            let (sin, cos) = if quad.rotation_degrees == 0.0 {
                (0.0, 1.0)
            } else {
                quad.rotation_degrees.to_radians().sin_cos()
            };
            let text_px = match quad.surface {
                GuiSurface::Glyph { text_px } => text_px,
                _ => return Ok(false),
            };
            let moved = GuiInstance::moved_by(quad.transform);
            new_instances.push(GuiInstance {
                color: quad.color,
                screen_rect: quad.rect,
                uv_rect: quad.uv_rect,
                rotation: [cos, sin, quad.rotation_origin[0], quad.rotation_origin[1]],
                radii: quad.corner_radii,
                stroke_color: [0.0; 4],
                shape: [quad.surface.mode(), 0.0, 0.0, quad.surface.padding()],
                effect: [text_px, 0.0, 0.0, 0.0],
                paint_transform: quad.paint_transform,
                slots: [0.0, 0.0, clip_row, 0.0],
                transform: moved[0],
                transform_offset: moved[1],
                effect_row: [0.0; 4],
            });
        }
        patches.push(Patch {
            run_index: i,
            q_start,
            inst_start,
            quads: new_quads,
            glyphs: new_glyphs,
            instances: new_instances,
        });
    }
    const STRIDE: usize = std::mem::size_of::<GuiInstance>();
    let mut upload_ranges: Vec<std::ops::Range<usize>> = Vec::new();
    for patch in patches {
        let len = patch.instances.len();
        let inst_end = patch.inst_start + len;
        prepared.instances[patch.inst_start..inst_end].copy_from_slice(&patch.instances);
        expanded_quads[patch.q_start..patch.q_start + len].copy_from_slice(&patch.quads);
        let slot = &mut text_quads.runs[patch.run_index];
        slot.run.clone_from(&data.text_runs[patch.run_index]);
        slot.quads = patch.quads;
        slot.glyphs = patch.glyphs;
        slot.reusable = true;
        match upload_ranges.last_mut() {
            Some(last) if patch.inst_start <= last.end + 64 => {
                last.end = last.end.max(inst_end);
            }
            _ => upload_ranges.push(patch.inst_start..inst_end),
        }
    }
    prev_data.text_runs = data.text_runs.clone();
    #[cfg(any(test, feature = "test-support"))]
    {
        text_quads.expansions += dirty.len();
    }
    let bytes: &[u8] = bytemuck::cast_slice(&prepared.instances);
    for range in upload_ranges {
        let from = range.start * STRIDE;
        let to = range.end * STRIDE;
        queue.write_buffer(instance_buffer, from as u64, &bytes[from..to]);
    }
    Ok(true)
}

const MODE_LAYER: f32 = 9.0;

fn push_batch(batches: &mut Vec<GuiBatch>, next: GuiBatch) {
    match batches.last_mut() {
        Some(batch)
            if batch.scissor == next.scissor
                && next.backdrop == 0
                && next.layer == 0
                && batch.layer == 0
                && batch.pipeline == next.pipeline
                && batch.first_instance + batch.instance_count == next.first_instance =>
        {
            batch.instance_count += next.instance_count;
        }
        _ => batches.push(next),
    }
}

const PATH_WINDOW: f32 = 24.0;

fn path_instances(
    quad: &GuiQuad,
    path: &GuiPath,
    (sin, cos): (f32, f32),
    paint_row: f32,
    clip_row: f32,
    points: &mut Vec<[f32; 4]>,
    instances: &mut Vec<GuiInstance>,
) {
    let first = points.len();
    let origin = quad.rotation_origin;
    let place = |point: [f32; 2]| {
        let at = [quad.rect[0] + point[0], quad.rect[1] + point[1]];
        if sin == 0.0 && cos == 1.0 {
            return at;
        }
        let offset = [at[0] - origin[0], at[1] - origin[1]];
        [
            origin[0] + offset[0] * cos - offset[1] * sin,
            origin[1] + offset[0] * sin + offset[1] * cos,
        ]
    };
    let mut along = 0.0;
    let mut previous: Option<[f32; 2]> = None;
    let mut shortest = f32::MAX;
    let closing = path.closed.then(|| path.points[0]);
    for point in path.points.iter().copied().chain(closing) {
        let at = place(point);
        if let Some(before) = previous {
            let length = ((at[0] - before[0]).powi(2) + (at[1] - before[1]).powi(2)).sqrt();
            along += length;
            shortest = shortest.min(length);
        }
        points.push([at[0], at[1], along, 0.0]);
        previous = Some(at);
    }
    let pieces = points.len() - first - 1;
    if pieces == 0 {
        points.truncate(first);
        return;
    }
    let reach = path.reach();
    let window = (2.0 * reach / shortest.max(1e-3))
        .ceil()
        .clamp(1.0, PATH_WINDOW)
        + 1.0;
    let closed = if path.closed { 1.0 } else { 0.0 };
    let shared = [first as f32, pieces as f32, along, closed];
    if path.closed && path.fill[3] > 0.0 && pieces >= 3 {
        let (mut low, mut high) = ([f32::MAX; 2], [f32::MIN; 2]);
        for point in &points[first..] {
            low = [low[0].min(point[0]), low[1].min(point[1])];
            high = [high[0].max(point[0]), high[1].max(point[1])];
        }
        instances.push(GuiInstance {
            color: path.fill,
            screen_rect: [
                low[0] - 1.0,
                low[1] - 1.0,
                high[0] - low[0] + 2.0,
                high[1] - low[1] + 2.0,
            ],
            uv_rect: [0.0; 4],
            rotation: [1.0, 0.0, 0.0, 0.0],
            radii: shared,
            stroke_color: [0.0; 4],
            shape: [8.0, 0.0, 0.0, 0.0],
            effect: [0.0; 4],
            paint_transform: [1.0, 1.0, 0.0, 0.0],
            slots: [0.0, 0.0, clip_row, 0.0],
            transform: GuiInstance::UPRIGHT[0],
            transform_offset: GuiInstance::UPRIGHT[1],
            effect_row: [0.0; 4],
        });
    }
    let stroked = path.thickness > 0.0 && path.color[3] > 0.0;
    let glowing = path.glow > 0.0 && path.glow_opacity > 0.0;
    if !stroked && !glowing {
        return;
    }
    for piece in 0..pieces {
        let a = points[first + piece];
        let b = points[first + piece + 1];
        let (dx, dy) = (b[0] - a[0], b[1] - a[1]);
        let length = (dx * dx + dy * dy).sqrt();
        let (turn_sin, turn_cos) = if length > 0.0 {
            (dy / length, dx / length)
        } else {
            (0.0, 1.0)
        };
        let centre = [(a[0] + b[0]) * 0.5, (a[1] + b[1]) * 0.5];
        instances.push(GuiInstance {
            color: path.color,
            screen_rect: [
                centre[0] - length * 0.5 - reach,
                centre[1] - reach,
                length + reach * 2.0,
                reach * 2.0,
            ],
            uv_rect: [(first + piece) as f32, 0.0, 0.0, 0.0],
            rotation: [turn_cos, turn_sin, centre[0], centre[1]],
            radii: shared,
            stroke_color: [
                path.color[0],
                path.color[1],
                path.color[2],
                path.glow_opacity,
            ],
            shape: [7.0, if stroked { path.thickness } else { 0.0 }, 0.0, 0.0],
            effect: [path.dash[0], path.dash[1], path.glow, window],
            paint_transform: [1.0, 1.0, 0.0, 0.0],
            slots: [paint_row, 0.0, clip_row, 0.0],
            transform: GuiInstance::UPRIGHT[0],
            transform_offset: GuiInstance::UPRIGHT[1],
            effect_row: [0.0; 4],
        });
    }
}

fn clip_glyph(mut quad: GuiQuad, viewport: (u32, u32)) -> Option<GuiQuad> {
    let clip = scissor_rect(quad.clip_rect, viewport)?;
    let [x, y, w, h] = quad.rect;
    let left = x.max(clip.x as f32);
    let top = y.max(clip.y as f32);
    let right = (x + w).min((clip.x + clip.w) as f32);
    let bottom = (y + h).min((clip.y + clip.h) as f32);
    if right <= left || bottom <= top {
        return None;
    }
    let [u, v, uw, vh] = quad.uv_rect;
    quad.rect = [left, top, right - left, bottom - top];
    quad.uv_rect = [
        u + (left - x) / w * uw,
        v + (top - y) / h * vh,
        (right - left) / w * uw,
        (bottom - top) / h * vh,
    ];
    quad.clip_rect = None;
    Some(quad)
}

fn quad_scissor(quad: &GuiQuad, viewport: (u32, u32), reach: f32) -> Option<ScissorRect> {
    if viewport.0 == 0 || viewport.1 == 0 {
        return None;
    }
    let whole = ScissorRect {
        x: 0,
        y: 0,
        w: viewport.0,
        h: viewport.1,
    };
    if quad.clip_rect.is_none() {
        return Some(whole);
    }
    let scissor = scissor_rect(quad.clip_rect, viewport)?;
    if scissor == whole {
        return Some(whole);
    }
    let [x, y, w, h] = quad.rect;
    let pad = quad.surface.padding().max(reach);
    if quad.rotation_degrees == 0.0
        && x - pad >= scissor.x as f32
        && y - pad >= scissor.y as f32
        && x + w + pad <= (scissor.x + scissor.w) as f32
        && y + h + pad <= (scissor.y + scissor.h) as f32
    {
        return Some(whole);
    }
    Some(scissor)
}

fn scissor_rect(clip: Option<GuiClipRect>, viewport: (u32, u32)) -> Option<ScissorRect> {
    let clip = clip.unwrap_or(GuiClipRect {
        x: 0.0,
        y: 0.0,
        w: viewport.0 as f32,
        h: viewport.1 as f32,
    });
    let left = clip.x.round().clamp(0.0, viewport.0 as f32) as u32;
    let top = clip.y.round().clamp(0.0, viewport.1 as f32) as u32;
    let right = (clip.x + clip.w).round().clamp(0.0, viewport.0 as f32) as u32;
    let bottom = (clip.y + clip.h).round().clamp(0.0, viewport.1 as f32) as u32;
    (right > left && bottom > top).then_some(ScissorRect {
        x: left,
        y: top,
        w: right - left,
        h: bottom - top,
    })
}
