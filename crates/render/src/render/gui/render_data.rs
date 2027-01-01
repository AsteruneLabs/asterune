use asterune_core_types::enums::{SCENE_RENDER_ALWAYS, SCENE_RENDER_MANUAL};
use asterune_runtime::gui;
use asterune_runtime::gui::{
    Caret, GradientPaint, GuiClipRect, GuiLayoutRect, SceneProperties, TextBoxProperties,
    TextContent, TextXAlignment, TextYAlignment, resolve_gui_layout_in_rect,
};
use asterune_runtime::instance::{
    ClassId, ComponentClass, InstanceArena, InstanceComponent, InstanceId,
};
use asterune_text as text_metrics;
use asterune_text::{FaceSpec, GuiFontFace};

use asterune_runtime::gui::EffectTarget;

use crate::render::gui::effects;
use crate::render::gui::types::{
    GuiComposition, GuiEffectDraw, GuiFocusRing, GuiFrameBuilder, GuiGradient, GuiGradientKind,
    GuiGradientStop, GuiInteraction, GuiLayerSpan, GuiPath, GuiQuad, GuiRenderData, GuiRichRun,
    GuiScenePart, GuiSceneView, GuiSlice, GuiStroke, GuiSurface, GuiTextRun,
};
use crate::render::gui_images;
#[cfg(any(test, feature = "test-support"))]
use crate::render::gui_input::collect_gui_layouts;
use crate::render::materials::material_library;
use crate::text_geometry::TextGeometry;
use crate::{render, text_geometry};

impl GuiRenderData {
    #[cfg(any(test, feature = "test-support"))]
    pub fn from_arena(
        arena: &InstanceArena,
        viewport: (u32, u32),
        gui_inset: (f32, f32, f32, f32),
    ) -> Self {
        Self::from_arena_with_interaction(arena, viewport, gui_inset, None, None, None)
    }

    #[cfg(any(test, feature = "test-support"))]
    pub fn from_arena_with_interaction(
        arena: &InstanceArena,
        viewport: (u32, u32),
        gui_inset: (f32, f32, f32, f32),
        hovered: Option<u64>,
        pressed: Option<u64>,
        focused: Option<u64>,
    ) -> Self {
        Self::from_arena_with_interaction_and_caret(
            arena, viewport, gui_inset, hovered, pressed, focused, true,
        )
    }

    #[cfg(any(test, feature = "test-support"))]
    pub fn from_arena_with_interaction_and_caret(
        arena: &InstanceArena,
        viewport: (u32, u32),
        gui_inset: (f32, f32, f32, f32),
        hovered: Option<u64>,
        pressed: Option<u64>,
        focused: Option<u64>,
        caret_visible: bool,
    ) -> Self {
        let layouts = collect_gui_layouts(arena, viewport, gui_inset);
        Self::from_layout_with_interaction(
            Some(arena),
            layouts.iter(),
            hovered,
            pressed,
            focused,
            caret_visible,
            None,
        )
    }

    #[cfg(any(test, feature = "test-support"))]
    pub fn push_focus_ring(
        &mut self,
        arena: &InstanceArena,
        viewport: (u32, u32),
        gui_inset: (f32, f32, f32, f32),
        ring: GuiFocusRing,
    ) {
        let layouts = collect_gui_layouts(arena, viewport, gui_inset);
        if let Some((layout, ring, inset)) = ring_target(layouts.iter(), ring)
            && let Some(quad) = focus_ring_quad(&layout, ring, inset)
        {
            self.quads.push(quad);
        }
    }

    #[cfg(test)]
    pub fn from_arena_with_world_layers(
        arena: &InstanceArena,
        viewport: (u32, u32),
        gui_inset: (f32, f32, f32, f32),
        interaction: GuiInteraction,
        view_proj: glam::Mat4,
        camera: &WorldLayerCamera<'_>,
    ) -> Self {
        let screens = collect_gui_layouts(arena, viewport, gui_inset);
        Self::from_screen_layouts_with_world_layers(
            arena,
            &[&screens],
            viewport,
            interaction,
            view_proj,
            camera,
        )
    }

    pub fn from_screen_layouts_with_world_layers(
        arena: &InstanceArena,
        screens: &[&[GuiLayoutRect]],
        viewport: (u32, u32),
        interaction: GuiInteraction,
        view_proj: glam::Mat4,
        camera: &WorldLayerCamera<'_>,
    ) -> Self {
        let world_layers = collect_world_layer_layouts(arena, viewport, view_proj, camera);
        Self::from_screen_layers_and_world_layouts(arena, screens, &world_layers.drawn, interaction)
    }

    pub fn from_screen_and_world_layouts(
        arena: &InstanceArena,
        screens: &[GuiLayoutRect],
        world_layers: &[GuiLayoutRect],
        interaction: GuiInteraction,
    ) -> Self {
        Self::from_screen_layers_and_world_layouts(arena, &[screens], world_layers, interaction)
    }

    pub fn from_screen_layers_and_world_layouts(
        arena: &InstanceArena,
        screens: &[&[GuiLayoutRect]],
        world_layers: &[GuiLayoutRect],
        interaction: GuiInteraction,
    ) -> Self {
        let screens = || screens.iter().flat_map(|layer| layer.iter());
        let ring = interaction
            .focus_ring
            .and_then(|ring| ring_target(world_layers.iter().chain(screens()), ring));
        if let Some((layout, _, _)) = &ring
            && layout.component.focus.ring.is_some()
        {
            let mut layouts = world_layers.to_vec();
            layouts.extend(screens().cloned());
            append_own_ring(arena, &mut layouts, layout.instance_id);
            return Self::from_layout_with_interaction(
                Some(arena),
                layouts.iter(),
                interaction.hovered,
                interaction.pressed,
                interaction.focused,
                interaction.caret_visible,
                interaction.composition.as_ref(),
            );
        }
        let mut data = Self::from_layout_with_interaction(
            Some(arena),
            world_layers.iter().chain(screens()),
            interaction.hovered,
            interaction.pressed,
            interaction.focused,
            interaction.caret_visible,
            interaction.composition.as_ref(),
        );
        if let Some((layout, ring, inset)) = ring
            && let Some(quad) = focus_ring_quad(&layout, ring, inset)
        {
            data.quads.push(quad);
        }
        data
    }

    pub(super) fn from_layout_with_interaction<'a>(
        arena: Option<&InstanceArena>,
        layouts: impl Iterator<Item = &'a GuiLayoutRect>,
        hovered: Option<u64>,
        pressed: Option<u64>,
        focused: Option<u64>,
        caret_visible: bool,
        composition: Option<&GuiComposition>,
    ) -> Self {
        let mut data = GuiFrameBuilder::default();
        let hint = layouts.size_hint().0;
        if hint > 0 {
            data.quads.reserve(hint);
            data.text_runs.reserve(hint);
        }
        let mut closing: Vec<(InstanceId, Closing)> = Vec::new();
        for layout in layouts.filter(|layout| layout.visible) {
            while let Some((owner, _)) = closing.last() {
                if arena.is_some_and(|arena| arena.is_descendant_of(layout.instance_id, *owner)) {
                    break;
                }
                let (_, item) = closing.pop().expect("something is waiting");
                item.close(&mut data);
            }
            if layout.w <= 0.0 || layout.h <= 0.0 {
                continue;
            }
            let rect = [layout.x, layout.y, layout.w, layout.h];
            let origin = [layout.x + layout.w * 0.5, layout.y + layout.h * 0.5];
            let clip = layout.clip.rect;
            let clip_mask = layout.clip.mask;
            let fade = layout.opacity.clamp(0.0, 1.0);
            let alpha = (1.0 - layout.component.background_transparency).clamp(0.0, 1.0) * fade;
            let radii = layout.component.radii();
            let rounded = radii.iter().any(|radius| *radius > 0.0);
            let border = layout.component.border_size_pixel.max(0) as f32;
            let decor = layout.component.decor.as_deref();
            let own_quads = data.quads.len();
            let own_runs = data.text_runs.len();
            let effect = decor
                .as_ref()
                .and_then(|decor| decor.effect)
                .filter(|_| fade > 0.0 && data.effects.len() < effects::MAX_EFFECTS)
                .and_then(|settings| {
                    let shader = effect_code(arena, settings.shader)?;
                    let state = u32::from(hovered == Some(layout.instance_id))
                        | u32::from(pressed == Some(layout.instance_id)) << 1
                        | u32::from(focused == Some(layout.instance_id)) << 2;
                    let layer = (settings.target == EffectTarget::Layer).then_some(GuiLayerSpan {
                        start: (own_quads as u32, own_runs as u32),
                        end: (own_quads as u32, own_runs as u32),
                    });
                    data.effects.push(GuiEffectDraw {
                        element: layout.instance_id,
                        shader,
                        settings,
                        rect,
                        radii,
                        color: gui_color(button_background_color(layout, hovered, pressed), alpha),
                        state,
                        rotation_degrees: layout.rotation_degrees,
                        rotation_origin: origin,
                        transform: layout.transform,
                        clip_rect: clip,
                        clip_mask,
                        layer,
                    });
                    Some((settings.target, (data.effects.len() - 1) as u16))
                });
            let effect_on = |target: EffectTarget| {
                effect.and_then(|(on, index)| (on == target).then_some(index))
            };
            if let Some(index) = effect_on(EffectTarget::Layer) {
                closing.push((layout.instance_id, Closing::Layer(usize::from(index))));
            }

            if let Some(decor) = &decor {
                for shadow in decor.shadows.iter().filter(|shadow| !shadow.inset) {
                    data.quads.push(GuiQuad {
                        color: gui_color(shadow.color, shadow.opacity.clamp(0.0, 1.0) * fade),
                        rotation_degrees: layout.rotation_degrees,
                        rotation_origin: origin,
                        corner_radii: radii,
                        surface: GuiSurface::Shadow {
                            blur: shadow.blur.max(0.0),
                            spread: shadow.spread,
                            offset: shadow.offset,
                            inner: false,
                        },
                        ..GuiQuad::new(rect, [0.0; 4])
                            .with_clip(clip)
                            .with_clip_mask(clip_mask)
                    });
                }
            }

            if let Some(backdrop) = decor.as_ref().and_then(|decor| decor.backdrop)
                && fade > 0.0
            {
                data.quads.push(GuiQuad {
                    color: [1.0, 1.0, 1.0, fade],
                    rotation_degrees: layout.rotation_degrees,
                    rotation_origin: origin,
                    corner_radii: radii,
                    surface: GuiSurface::Backdrop {
                        blur: backdrop.blur.max(0.0),
                        saturation: backdrop.saturation.max(0.0),
                    },
                    ..GuiQuad::new(rect, [0.0; 4])
                        .with_clip(clip)
                        .with_clip_mask(clip_mask)
                });
            }

            let painted = rounded || decor.is_some();
            let stroke_alpha = decor
                .as_ref()
                .map(|decor| decor.stroke_opacity.clamp(0.0, 1.0))
                .unwrap_or_else(|| {
                    (1.0 - layout.component.background_transparency).clamp(0.0, 1.0)
                })
                * fade;
            let outlined = border > 0.0 && stroke_alpha > 0.0;
            let has_content = layout.component.image.is_some()
                || layout.component.scene.is_some()
                || layout.component.video.is_some();
            let mut stroke_after_content = None;
            let fill_effect = effect_on(EffectTarget::Fill);
            if (alpha > 0.0 || outlined || fill_effect.is_some()) && painted {
                let align = decor
                    .as_ref()
                    .map(|decor| decor.stroke_align)
                    .unwrap_or_default();
                let thickness = border.min(layout.w * 0.5).min(layout.h * 0.5);
                let fill_gradient = decor
                    .as_ref()
                    .and_then(|decor| decor.fill_gradient.clone())
                    .and_then(|paint| data.intern_gradient(gradient_for(&paint)));
                let stroke_gradient = decor
                    .as_ref()
                    .and_then(|decor| decor.stroke_gradient.clone())
                    .and_then(|paint| data.intern_gradient(gradient_for(&paint)));
                let stroke = GuiStroke {
                    thickness,
                    center: align.centerline(thickness),
                    color: gui_color(layout.component.border_color, stroke_alpha),
                    gradient: stroke_gradient,
                    dash: decor.as_ref().map_or([0.0; 2], |decor| decor.stroke_dash),
                    square: false,
                };
                let shape = |color: [f32; 4], stroke: GuiStroke, fill_gradient| GuiQuad {
                    color,
                    rotation_degrees: layout.rotation_degrees,
                    rotation_origin: origin,
                    corner_radii: radii,
                    surface: GuiSurface::Shape { stroke },
                    fill_gradient,
                    ..GuiQuad::new(rect, [0.0; 4])
                        .with_clip(clip)
                        .with_clip_mask(clip_mask)
                };
                let fill = gui_color(button_background_color(layout, hovered, pressed), alpha);
                if has_content && outlined {
                    data.quads.push(shape(
                        fill,
                        GuiStroke {
                            thickness: 0.0,
                            ..stroke
                        },
                        fill_gradient,
                    ));
                    stroke_after_content = Some(shape([0.0; 4], stroke, None));
                } else {
                    data.quads.push(shape(fill, stroke, fill_gradient));
                }
                if let Some(quad) = data.quads.last_mut() {
                    quad.effect = fill_effect;
                }
            } else if alpha > 0.0 {
                let surface = (border > 0.0).then(|| {
                    let thickness = border.min(layout.w * 0.5).min(layout.h * 0.5);
                    let align = match layout.component.border_mode {
                        0 => asterune_runtime::gui::StrokeAlign::Outside,
                        1 => asterune_runtime::gui::StrokeAlign::Center,
                        _ => asterune_runtime::gui::StrokeAlign::Inside,
                    };
                    GuiSurface::Shape {
                        stroke: GuiStroke {
                            thickness,
                            center: align.centerline(thickness),
                            color: gui_color(layout.component.border_color, alpha),
                            gradient: None,
                            dash: [0.0; 2],
                            square: true,
                        },
                    }
                });
                let quad = GuiQuad::new(
                    rect,
                    gui_color(button_background_color(layout, hovered, pressed), alpha),
                );
                data.quads.push(GuiQuad {
                    rotation_degrees: layout.rotation_degrees,
                    rotation_origin: origin,
                    surface: surface.unwrap_or(quad.surface),
                    ..quad.with_clip(clip).with_clip_mask(clip_mask)
                });
            }

            if let Some(decor) = &decor {
                for shadow in decor.shadows.iter().filter(|shadow| shadow.inset) {
                    data.quads.push(GuiQuad {
                        color: gui_color(shadow.color, shadow.opacity.clamp(0.0, 1.0) * fade),
                        rotation_degrees: layout.rotation_degrees,
                        rotation_origin: origin,
                        corner_radii: radii,
                        surface: GuiSurface::Shadow {
                            blur: shadow.blur.max(0.0),
                            spread: shadow.spread,
                            offset: shadow.offset,
                            inner: true,
                        },
                        ..GuiQuad::new(rect, [0.0; 4])
                            .with_clip(clip)
                            .with_clip_mask(clip_mask)
                    });
                }
            }

            if let Some(paint) = decor.as_ref().and_then(|decor| decor.line.as_deref())
                && let Some((quad, path)) = path_quad(&mut data, layout, paint, fade)
            {
                data.paths.push(path);
                data.quads.push(GuiQuad {
                    surface: GuiSurface::Path {
                        path: (data.paths.len() - 1) as u32,
                    },
                    rotation_degrees: layout.rotation_degrees,
                    rotation_origin: origin,
                    ..quad.with_clip(clip).with_clip_mask(clip_mask)
                });
            }

            if let Some(image) = &layout.component.image {
                let image_alpha = (1.0 - image.image_transparency).clamp(0.0, 1.0) * fade;
                let vector = super::super::glyph::vector_index_for_content(&image.image);
                if image_alpha > 0.0
                    && vector.is_none()
                    && gui_images::is_raster_source(&image.image)
                {
                    let index = data.intern_image(&image.image);
                    let sliced = image.scale_type == 1;
                    let fit = match image.scale_type {
                        2 => {
                            let [x, y] = image.tile_size;
                            super::types::GuiImageFit::Tile([
                                x.scale * rect[2] + x.offset as f32,
                                y.scale * rect[3] + y.offset as f32,
                            ])
                        }
                        3 => super::types::GuiImageFit::Fit,
                        4 => super::types::GuiImageFit::Crop,
                        _ => super::types::GuiImageFit::Stretch,
                    };
                    data.quads.push(GuiQuad {
                        uv_rect: [
                            image.image_rect_offset[0].max(0.0),
                            image.image_rect_offset[1].max(0.0),
                            image.image_rect_size[0].max(0.0),
                            image.image_rect_size[1].max(0.0),
                        ],
                        color: gui_color(image.image_color, image_alpha),
                        rotation_degrees: layout.rotation_degrees,
                        rotation_origin: origin,
                        corner_radii: if sliced { [0.0; 4] } else { radii },
                        surface: GuiSurface::Image {
                            image: index,
                            slice: sliced.then_some(GuiSlice {
                                center: image.slice_center,
                                scale: image.slice_scale,
                            }),
                            pixelated: image.resample_mode == 1,
                            fit,
                        },
                        effect: effect_on(EffectTarget::Image),
                        ..GuiQuad::new(rect, [0.0; 4])
                            .with_clip(clip)
                            .with_clip_mask(clip_mask)
                    });
                }
                if image_alpha > 0.0
                    && !image.image.is_empty()
                    && let Some(icon) = vector
                {
                    data.quads.push(GuiQuad {
                        uv_rect: [0.0, 0.0, 1.0, 1.0],
                        color: gui_color(image.image_color, image_alpha),
                        rotation_degrees: layout.rotation_degrees,
                        rotation_origin: origin,
                        corner_radii: radii,
                        surface: GuiSurface::Vector { icon },
                        effect: effect_on(EffectTarget::Image),
                        ..GuiQuad::new(rect, [0.0; 4])
                            .with_clip(clip)
                            .with_clip_mask(clip_mask)
                    });
                }
            }

            if let Some(scene) = &layout.component.scene {
                let tint_alpha = (1.0 - scene.tint_transparency).clamp(0.0, 1.0) * fade;
                if tint_alpha > 0.0
                    && let Some(arena) = arena
                    && let Some(view) = resolve_scene_view(arena, layout, scene)
                {
                    let index = u32::try_from(data.scene_views.len()).unwrap_or(u32::MAX);
                    data.scene_views.push(view);
                    data.quads.push(GuiQuad {
                        uv_rect: [0.0, 0.0, 1.0, 1.0],
                        color: gui_color(scene.tint, tint_alpha),
                        rotation_degrees: layout.rotation_degrees,
                        rotation_origin: origin,
                        corner_radii: radii,
                        surface: GuiSurface::Scene { view: index },
                        ..GuiQuad::new(rect, [0.0; 4])
                            .with_clip(clip)
                            .with_clip_mask(clip_mask)
                    });
                }
            }

            if let Some(video) = &layout.component.video {
                let video_alpha = (1.0 - video.transparency).clamp(0.0, 1.0) * fade;
                if video_alpha > 0.0 && !video.asset.trim().is_empty() {
                    let content = if render::video_frames::is_live(layout.instance_id) {
                        render::video_frames::live_content(layout.instance_id)
                    } else {
                        render::video_frames::still_content(&video.asset, video.position)
                    };
                    let index = data.intern_image(&content);
                    data.quads.push(GuiQuad {
                        uv_rect: [0.0; 4],
                        color: gui_color(video.color, video_alpha),
                        rotation_degrees: layout.rotation_degrees,
                        rotation_origin: origin,
                        corner_radii: radii,
                        surface: GuiSurface::Image {
                            image: index,
                            slice: None,
                            pixelated: video.resample_mode == 1,
                            fit: match video.scale_type {
                                3 => super::types::GuiImageFit::Fit,
                                4 => super::types::GuiImageFit::Crop,
                                _ => super::types::GuiImageFit::Stretch,
                            },
                        },
                        ..GuiQuad::new(rect, [0.0; 4])
                            .with_clip(clip)
                            .with_clip_mask(clip_mask)
                    });
                }
            }

            if let Some(stroke) = stroke_after_content {
                data.quads.push(stroke);
            }

            if let Some(text) = &layout.component.text {
                let rect = layout.text_rect();
                let text_box = layout.component.text_box.as_ref();
                let owns_caret = focused == Some(layout.instance_id);
                let composing = composition
                    .filter(|_| owns_caret)
                    .filter(|composition| !composition.text.is_empty())
                    .zip(text_box.filter(|properties| properties.text_editable));
                let hinting = text_box.is_some() && text.text.is_empty() && composing.is_none();
                let content = if hinting {
                    TextContent::Plain(text.placeholder.as_str())
                } else {
                    text_geometry::box_content(text, text_box, owns_caret)
                };
                let composed;
                let composed_properties;
                let (content, text_box) = match composing {
                    Some((composition, properties)) => {
                        let source = content.as_str();
                        let at = gui::clamp_text_index(source, properties.cursor_position);
                        composed =
                            format!("{}{}{}", &source[..at], composition.text, &source[at..]);
                        composed_properties = TextBoxProperties {
                            cursor_position: at + composition.caret.min(composition.text.len()),
                            selection_start: None,
                            ..properties.clone()
                        };
                        (
                            TextContent::Plain(composed.as_str()),
                            Some(&composed_properties),
                        )
                    }
                    None => (content, text_box),
                };
                let ink = if hinting {
                    text.placeholder_color
                } else {
                    text.text_color
                };
                let text_alpha = (1.0 - text.text_transparency).clamp(0.0, 1.0) * fade;
                let editable = text_box.is_some();
                let own_clip = if layout.component.clips_descendants || editable {
                    let own_rotation = (layout.rotation_degrees != 0.0)
                        .then_some((layout.rotation_degrees, origin));
                    layout.clip.intersect(layout.rect(), [0.0; 4], own_rotation)
                } else {
                    layout.clip
                };
                let clip_rect = own_clip.rect;
                let point_size = if text.text_scaled {
                    let [smallest, largest] = text.scaled_size_range;
                    text_metrics::scaled_text_size(
                        content.as_str(),
                        text.font_weight,
                        text.font_italic,
                        rect[2],
                        rect[3],
                        text.text_wrapped,
                    )
                    .clamp(f32::from(smallest), f32::from(largest))
                } else {
                    text.text_size
                };
                let mut geometry = TextGeometry::new(&content, text, point_size, rect);
                let caret = text_box
                    .filter(|_| owns_caret && !hinting)
                    .map(|properties| properties.cursor_position);
                let truncates = (text.text_truncate != 0 || hinting) && !text.text_wrapped;
                if editable && !text.text_wrapped && !truncates {
                    geometry.scroll_single_line(caret);
                }
                if (text_alpha > 0.0 || owns_caret) && !content.as_str().is_empty() {
                    let whole_words = text.text_truncate == 1;
                    let truncated_rich = match content.rich() {
                        Some(rich) if truncates => truncate_rich(
                            rich,
                            text.face_spec(),
                            geometry.style(),
                            rect[2],
                            whole_words,
                        ),
                        _ => None,
                    };
                    let truncated = if let Some(rich) = &truncated_rich {
                        Some(rich.content.clone())
                    } else if truncates && content.rich().is_none() {
                        text_metrics::truncate_text(
                            content.as_str(),
                            point_size,
                            rect[2],
                            text.face(),
                            whole_words,
                        )
                    } else {
                        None
                    };
                    let x_alignment = if geometry.scroll_x() > 0.0 {
                        TextXAlignment::Left
                    } else {
                        text.text_x_alignment
                    };
                    let run_rect = [rect[0] - geometry.scroll_x(), rect[1], rect[2], rect[3]];

                    if let Some(properties) = text_box
                        && owns_caret
                        && !hinting
                        && let Some((start, end)) =
                            Caret::read(properties, content.as_str()).selection()
                    {
                        let from_line = geometry.line_of(start);
                        let to_line = geometry.line_of(end);
                        let visible = geometry.visible_lines(clip_rect);
                        let height = geometry.pitch().max(geometry.line_box()).round();
                        for line in from_line.max(visible.start)
                            ..=to_line.min(visible.end.saturating_sub(1))
                        {
                            let mut spans = geometry.selection_spans(line, start, end);
                            if line != to_line {
                                let edge = geometry.line_x(line) + geometry.line_width(line);
                                let tail = (point_size * 0.3).round();
                                match spans.last_mut() {
                                    Some(span) if (span[1] - edge).abs() < 0.5 => span[1] += tail,
                                    _ => spans.push([edge, edge + tail]),
                                }
                            }
                            for [x0, x1] in spans {
                                let width = (x1 - x0).max(1.0);
                                data.quads.push(GuiQuad {
                                    rotation_degrees: layout.rotation_degrees,
                                    rotation_origin: origin,
                                    ..GuiQuad::new(
                                        [
                                            x0.round(),
                                            geometry.line_y(line).round(),
                                            width.round().max(1.0),
                                            height,
                                        ],
                                        [0.36, 0.38, 0.78, 0.55 * fade],
                                    )
                                    .with_clip(clip_rect)
                                    .with_clip_mask(own_clip.mask)
                                });
                            }
                        }
                    }

                    let gradient = decor
                        .as_ref()
                        .and_then(|decor| decor.fill_gradient.clone())
                        .filter(|_| alpha <= 0.0)
                        .and_then(|paint| data.intern_gradient(gradient_for(&paint)));
                    if text_alpha > 0.0 {
                        let run_clip = clip_rect;
                        let upright = layout.rotation_degrees == 0.0;
                        let max_visible = usize::try_from(text.max_visible_graphemes).ok();
                        let window = (truncated.is_none()
                            && upright
                            && !text.text_wrapped
                            && max_visible.is_none()
                            && gradient.is_none()
                            && run_clip.is_some()
                            && geometry.line_count() > WINDOWED_LINES)
                            .then(|| geometry.visible_lines(run_clip));
                        let (run_text, run_rich, window_rect, y_alignment) = match window {
                            Some(lines) => {
                                let first = geometry.line_bytes(lines.start).start;
                                let last = geometry
                                    .line_bytes(lines.end.saturating_sub(1).max(lines.start))
                                    .end;
                                let top = geometry.line_y(lines.start);
                                (
                                    content.as_str()[first..last].to_owned(),
                                    content.rich().map(|rich| rich_slice(rich, first..last)),
                                    [
                                        run_rect[0],
                                        top,
                                        run_rect[2],
                                        (rect[1] + rect[3] - top).max(0.0),
                                    ],
                                    TextYAlignment::Top,
                                )
                            }
                            None => (
                                truncated.unwrap_or_else(|| content.as_str().to_owned()),
                                match (&content, truncated_rich) {
                                    (_, Some(cut)) => Some(cut),
                                    (TextContent::Rich(rich), None) => {
                                        Some(std::sync::Arc::clone(rich))
                                    }
                                    (TextContent::Plain(_), None) => None,
                                },
                                run_rect,
                                text.text_y_alignment,
                            ),
                        };
                        let images = run_rich
                            .as_ref()
                            .map(|rich| {
                                rich.images
                                    .iter()
                                    .map(|image| inline_image(&mut data, &image.src))
                                    .collect()
                            })
                            .unwrap_or_default();
                        let run = GuiTextRun {
                            after_quad: data.quads.len(),
                            rect: window_rect,
                            text: run_text,
                            style: geometry.style(),
                            color: gui_color(ink, text_alpha),
                            rich: run_rich.map(|rich| GuiRichRun {
                                faces: rich_faces(&rich, text.face_spec()),
                                text: rich,
                                spec: text.face_spec(),
                                fade,
                                stroke: false,
                                images,
                            }),
                            wrapped: text.text_wrapped,
                            x_alignment,
                            y_alignment,
                            rotation_degrees: layout.rotation_degrees,
                            rotation_origin: origin,
                            clip_rect: run_clip,
                            gradient,
                            max_visible,
                            clip_mask: own_clip.mask,
                            transform: None,
                            effect: None,
                        };
                        let stroke_alpha =
                            (1.0 - text.text_stroke_transparency).clamp(0.0, 1.0) * fade;
                        if stroke_alpha > 0.0 && text.stroke_thickness > 0.0 {
                            let reach = text.stroke_thickness.clamp(0.0, 32.0);
                            let diagonal = reach * std::f32::consts::FRAC_1_SQRT_2;
                            let thick = [
                                [-reach, 0.0],
                                [reach, 0.0],
                                [0.0, -reach],
                                [0.0, reach],
                                [-diagonal, -diagonal],
                                [diagonal, -diagonal],
                                [-diagonal, diagonal],
                                [diagonal, diagonal],
                            ];
                            let offsets: &[[f32; 2]] = if reach > 1.0 {
                                &thick
                            } else {
                                &[[-1.0, 0.0], [1.0, 0.0], [0.0, -1.0], [0.0, 1.0]]
                            };
                            for offset in offsets {
                                let mut stroke = run.clone();
                                stroke.rect[0] += offset[0];
                                stroke.rect[1] += offset[1];
                                stroke.color = gui_color(text.text_stroke_color, stroke_alpha);
                                stroke.gradient = None;
                                if let Some(rich) = &mut stroke.rich {
                                    rich.stroke = true;
                                }
                                data.text_runs.push(stroke);
                            }
                        }
                        let mut run = run;
                        if let Some(index) = effect_on(EffectTarget::Text) {
                            run.effect = Some(index);
                            data.effects[usize::from(index)].color = run.color;
                        }
                        data.text_runs.push(run);
                    }
                }
                if caret_visible
                    && owns_caret
                    && let Some(properties) = text_box
                {
                    let index = if hinting {
                        0
                    } else {
                        properties.cursor_position
                    };
                    let (x, line) = geometry.caret(index);
                    let height = geometry.line_box().min(layout.h);
                    let x = x.round().clamp(rect[0], rect[0] + (rect[2] - 1.0).max(0.0));
                    data.quads.push(GuiQuad {
                        rotation_degrees: layout.rotation_degrees,
                        rotation_origin: origin,
                        ..GuiQuad::new(
                            [x, geometry.line_y(line).round(), 1.0, height.max(1.0)],
                            [1.0, 1.0, 1.0, fade],
                        )
                        .with_clip(clip_rect)
                        .with_clip_mask(own_clip.mask)
                    });
                }
            }
            if let Some(moved) = layout.transform {
                for quad in &mut data.quads[own_quads..] {
                    if !matches!(quad.surface, GuiSurface::Path { .. }) {
                        quad.transform = Some(moved);
                    }
                }
                for run in &mut data.text_runs[own_runs..] {
                    run.transform = Some(moved);
                }
            }
            if let Some(scrolling) = &layout.component.scrolling {
                let canvas_h = (layout.h * scrolling.canvas_size[1].scale
                    + scrolling.canvas_size[1].offset as f32)
                    .max(layout.h);
                if canvas_h > layout.h && scrolling.scroll_bar_thickness > 0 {
                    let thickness = scrolling.scroll_bar_thickness as f32;
                    let thumb_h = (layout.h * layout.h / canvas_h).max(thickness * 2.0);
                    let travel = (layout.h - thumb_h).max(0.0);
                    let progress = scrolling.canvas_position[1] / (canvas_h - layout.h);
                    closing.push((
                        layout.instance_id,
                        Closing::Bar(GuiQuad {
                            surface: GuiSurface::Shape {
                                stroke: GuiStroke::default(),
                            },
                            transform: layout.transform,
                            ..GuiQuad::new(
                                [
                                    layout.x + layout.w - thickness,
                                    layout.y + travel * progress,
                                    thickness,
                                    thumb_h,
                                ],
                                gui_color(
                                    scrolling.scroll_bar_color,
                                    scrolling.scroll_bar_opacity.clamp(0.0, 1.0) * fade,
                                ),
                            )
                            .with_radius(thickness * 0.5)
                            .with_clip(layout.clip.rect)
                            .with_clip_mask(layout.clip.mask)
                        }),
                    ));
                }
            }
        }
        while let Some((_, item)) = closing.pop() {
            item.close(&mut data);
        }
        let mut finished = data.finish();
        if let Some(arena) = arena {
            finished.shaders = effects::shaders_in(arena);
        }
        finished
    }
}

enum Closing {
    Bar(GuiQuad),
    Layer(usize),
}

impl Closing {
    fn close(self, data: &mut GuiFrameBuilder) {
        match self {
            Self::Bar(bar) => data.quads.push(bar),
            Self::Layer(index) => {
                let end = (data.quads.len() as u32, data.text_runs.len() as u32);
                if let Some(layer) = data.effects.get_mut(index).and_then(|e| e.layer.as_mut()) {
                    layer.end = end;
                }
            }
        }
    }
}

fn effect_code(
    arena: Option<&InstanceArena>,
    shader: Option<InstanceId>,
) -> Option<super::types::GuiShaderCode> {
    let node = arena?.get(shader?)?;
    if node.class != ClassId::GuiShader {
        return None;
    }
    match &node.component {
        InstanceComponent::ShaderSource(code) if !code.source.trim().is_empty() => {
            Some(effects::code(&code.source))
        }
        _ => None,
    }
}

const CURVE_TOLERANCE: f32 = 0.08;
const MIN_PIECE: f32 = 1.5;

pub(super) fn flatten_path(paint: &asterune_runtime::gui::GuiLinePaint) -> Vec<[f32; 2]> {
    let given = &paint.points;
    let mut out: Vec<[f32; 2]> = Vec::with_capacity(given.len() * 4);
    let mut push = |point: [f32; 2], last: bool| {
        if !point.iter().all(|value| value.is_finite()) {
            return;
        }
        match out.last() {
            Some(previous)
                if ((point[0] - previous[0]).powi(2) + (point[1] - previous[1]).powi(2)).sqrt()
                    < if last { 0.01 } else { MIN_PIECE } => {}
            _ => out.push(point),
        }
    };
    if paint.curved && given.len() >= 4 {
        push(given[0], false);
        let curves = (given.len() - 1) / 3;
        for curve in 0..curves {
            let [p0, c1, c2, p3] =
                [0, 1, 2, 3].map(|offset| glam::Vec2::from(given[curve * 3 + offset]));
            let bend = (p0 - 2.0 * c1 + c2)
                .length()
                .max((c1 - 2.0 * c2 + p3).length());
            let pieces = ((0.75 * bend / CURVE_TOLERANCE).sqrt().ceil() as usize).clamp(1, 256);
            for step in 1..=pieces {
                let t = step as f32 / pieces as f32;
                let u = 1.0 - t;
                let point = p0 * (u * u * u)
                    + c1 * (3.0 * u * u * t)
                    + c2 * (3.0 * u * t * t)
                    + p3 * (t * t * t);
                push(point.into(), curve + 1 == curves && step == pieces);
            }
        }
    } else {
        let count = given.len();
        for (index, point) in given.iter().enumerate() {
            push(*point, index + 1 == count);
        }
    }
    if paint.closed && out.len() > 2 && out.first() == out.last() {
        out.pop();
    }
    out
}

fn path_quad(
    data: &mut GuiFrameBuilder,
    layout: &GuiLayoutRect,
    paint: &asterune_runtime::gui::GuiLinePaint,
    fade: f32,
) -> Option<(GuiQuad, GuiPath)> {
    let mut points = flatten_path(paint);
    if points.len() < 2 {
        return None;
    }
    if let Some(moved) = layout.transform {
        for point in &mut points {
            let [x, y] = moved.apply([layout.x + point[0], layout.y + point[1]]);
            *point = [x - layout.x, y - layout.y];
        }
    }
    let gradient = data.intern_gradient(GuiGradient {
        kind: GuiGradientKind::Linear {
            direction: [1.0, 0.0],
        },
        stops: paint
            .stops
            .iter()
            .map(|stop| GuiGradientStop {
                at: stop.at,
                color: stop.color,
                opacity: stop.opacity,
            })
            .collect(),
    });
    let mut path = GuiPath {
        points,
        closed: paint.closed,
        thickness: paint.thickness,
        color: if gradient.is_some() {
            [1.0, 1.0, 1.0, paint.opacity * fade]
        } else {
            gui_color(paint.color, paint.opacity * fade)
        },
        gradient,
        dash: paint.dash,
        glow: paint.glow,
        glow_opacity: paint.glow_opacity * fade,
        fill: gui_color(paint.fill, paint.fill_opacity * fade),
    };
    let drawn = (path.thickness > 0.0 && path.color[3] > 0.0)
        || (path.glow > 0.0 && path.glow_opacity > 0.0)
        || (path.closed && path.fill[3] > 0.0);
    if !drawn {
        return None;
    }
    let reach = path.reach();
    let (mut low, mut high) = ([f32::MAX; 2], [f32::MIN; 2]);
    for point in &path.points {
        low = [low[0].min(point[0]), low[1].min(point[1])];
        high = [high[0].max(point[0]), high[1].max(point[1])];
    }
    let rect = [
        layout.x + low[0] - reach,
        layout.y + low[1] - reach,
        high[0] - low[0] + reach * 2.0,
        high[1] - low[1] + reach * 2.0,
    ];
    let shift = [low[0] - reach, low[1] - reach];
    for point in &mut path.points {
        *point = [point[0] - shift[0], point[1] - shift[1]];
    }
    Some((GuiQuad::new(rect, [1.0; 4]), path))
}

fn gradient_for(paint: &GradientPaint) -> GuiGradient {
    use asterune_runtime::gui::GradientStyle;
    let kind = match paint.style {
        GradientStyle::Linear => {
            let radians = paint.angle_degrees.to_radians();
            GuiGradientKind::Linear {
                direction: [radians.cos(), radians.sin()],
            }
        }
        GradientStyle::Radial => GuiGradientKind::Radial {
            center: paint.center,
            radius: paint.radius.max(1e-4),
            aspect: if paint.aspect.abs() > 1e-4 {
                paint.aspect
            } else {
                1.0
            },
        },
        GradientStyle::Angular => GuiGradientKind::Angular {
            center: paint.center,
            start_turns: paint.angle_degrees / 360.0,
        },
    };
    GuiGradient {
        kind,
        stops: paint
            .stops
            .iter()
            .map(|stop| GuiGradientStop {
                at: stop.at.clamp(0.0, 1.0),
                color: [
                    stop.color[0].clamp(0.0, 1.0),
                    stop.color[1].clamp(0.0, 1.0),
                    stop.color[2].clamp(0.0, 1.0),
                ],
                opacity: stop.opacity.clamp(0.0, 1.0),
            })
            .collect(),
    }
}

fn ring_target<'a>(
    layouts: impl Iterator<Item = &'a GuiLayoutRect> + Clone,
    ring: GuiFocusRing,
) -> Option<(GuiLayoutRect, GuiFocusRing, bool)> {
    let find = |id: u64| {
        layouts
            .clone()
            .find(|layout| layout.instance_id == id && layout.visible)
    };
    let focused = find(ring.target)?;
    if !focused.component.focus.show_ring {
        return None;
    }
    match focused.component.focus.active_descendant.and_then(find) {
        Some(row) => Some((row.clone(), ring, true)),
        None => Some((focused.clone(), ring, false)),
    }
}

fn focus_ring_quad(layout: &GuiLayoutRect, ring: GuiFocusRing, inset: bool) -> Option<GuiQuad> {
    let thickness = ring.thickness.clamp(0.0, 8.0);
    if thickness <= 0.0 || layout.w <= 0.0 || layout.h <= 0.0 {
        return None;
    }
    let center = if inset {
        -(thickness * 0.5 + 1.0)
    } else {
        thickness * 0.5 + 2.0
    };
    let rect = [layout.x, layout.y, layout.w, layout.h];
    Some(GuiQuad {
        rotation_degrees: layout.rotation_degrees,
        rotation_origin: [layout.x + layout.w * 0.5, layout.y + layout.h * 0.5],
        transform: layout.transform,
        corner_radii: layout.component.radii(),
        surface: GuiSurface::Shape {
            stroke: GuiStroke {
                thickness,
                center,
                color: gui_color(ring.color, layout.opacity.clamp(0.0, 1.0)),
                gradient: None,
                dash: [0.0; 2],
                square: false,
            },
        },
        ..GuiQuad::new(rect, [0.0; 4])
            .with_clip(layout.clip.rect)
            .with_clip_mask(layout.clip.mask)
    })
}

fn append_own_ring(arena: &InstanceArena, layouts: &mut Vec<GuiLayoutRect>, selected: u64) {
    let Some(index) = layouts
        .iter()
        .position(|layout| layout.instance_id == selected)
    else {
        return;
    };
    let target = layouts[index].clone();
    if !target.visible {
        return;
    }
    let Some((instance_id, component)) = target
        .component
        .focus
        .ring
        .and_then(|id| arena.get(id).map(|node| (id, node)))
        .and_then(|(id, node)| match &node.component {
            InstanceComponent::GuiObject(gui) => Some((id, gui.clone())),
            _ => None,
        })
    else {
        return;
    };
    if !component.visible {
        return;
    }
    let w = target.w * component.size[0].scale + component.size[0].offset as f32;
    let h = target.h * component.size[1].scale + component.size[1].offset as f32;
    let x = target.x + target.w * component.position[0].scale + component.position[0].offset as f32
        - w * component.anchor_point[0];
    let y = target.y + target.h * component.position[1].scale + component.position[1].offset as f32
        - h * component.anchor_point[1];
    let insert_at = layouts
        .iter()
        .enumerate()
        .filter(|(_, layout)| {
            layout.instance_id == selected
                || arena
                    .get(layout.instance_id)
                    .is_some_and(|_| arena.is_descendant_of(layout.instance_id, selected))
        })
        .map(|(index, _)| index + 1)
        .max()
        .unwrap_or(index + 1);
    layouts.insert(
        insert_at,
        GuiLayoutRect {
            instance_id,
            class: arena
                .get(instance_id)
                .map_or(target.class, |node| node.class),
            x,
            y,
            w,
            h,
            z_index: target.z_index,
            rotation_degrees: target.rotation_degrees + component.rotation_degrees,
            clips_descendants: component.clips_descendants,
            visible: true,
            clip: target.clip,
            opacity: target.opacity,
            padding: [0.0; 4],
            component,
            transform: None,
        },
    );
}

const WINDOWED_LINES: usize = 48;

pub(super) fn rich_slice(
    rich: &asterune_text::rich_text::RichText,
    range: std::ops::Range<usize>,
) -> std::sync::Arc<asterune_text::rich_text::RichText> {
    use asterune_text::rich_text::{RichRun, RichText};
    let first = rich
        .runs
        .partition_point(|run| run.range.end <= range.start);
    let runs = rich.runs[first..]
        .iter()
        .take_while(|run| run.range.start < range.end)
        .map(|run| RichRun {
            range: run.range.start.max(range.start) - range.start
                ..run.range.end.min(range.end) - range.start,
            style: run.style,
        })
        .filter(|run| !run.range.is_empty())
        .collect();
    std::sync::Arc::new(RichText {
        content: rich.content[range].to_owned(),
        runs,
        links: rich.links.clone(),
        images: rich.images.clone(),
    })
}

fn inline_image(
    data: &mut super::types::GuiFrameBuilder,
    src: &str,
) -> super::types::GuiInlineImage {
    use super::types::GuiInlineImage;
    if let Some(icon) = super::super::glyph::vector_index_for_content(src) {
        GuiInlineImage::Vector(icon)
    } else if gui_images::is_raster_source(src) {
        GuiInlineImage::Raster(data.intern_image(src))
    } else {
        GuiInlineImage::Missing
    }
}

pub(super) fn truncate_rich(
    rich: &asterune_text::rich_text::RichText,
    spec: FaceSpec,
    style: text_metrics::TextStyle,
    max_width: f32,
    whole_words: bool,
) -> Option<std::sync::Arc<asterune_text::rich_text::RichText>> {
    let width = |rich: &asterune_text::rich_text::RichText| {
        text_metrics::layout_rich_text(rich, spec, style, None).bounds[0]
    };
    if max_width <= 0.0 || rich.content.is_empty() || width(rich) <= max_width {
        return None;
    }
    let ellipsis = text_metrics::ELLIPSIS.to_string();
    let cut_at = |cut: usize| {
        let mut head = (*rich_slice(rich, 0..cut)).clone();
        head.content.truncate(head.content.trim_end().len());
        let end = head.content.len();
        head.runs.retain(|run| run.range.start < end);
        if let Some(last) = head.runs.last_mut() {
            last.range.end = last.range.end.min(end);
            if last.range.end == end {
                last.range.end += ellipsis.len();
            }
        }
        head.content.push_str(&ellipsis);
        head
    };
    let boundaries: Vec<usize> = rich
        .content
        .char_indices()
        .map(|(index, _)| index)
        .collect();
    let (mut low, mut high) = (0usize, boundaries.len() - 1);
    while low < high {
        let mid = (low + high).div_ceil(2);
        if width(&cut_at(boundaries[mid])) <= max_width {
            low = mid;
        } else {
            high = mid - 1;
        }
    }
    let mut cut = boundaries[low];
    if whole_words && cut > 0 {
        let head = &rich.content[..cut];
        if !head.ends_with(char::is_whitespace)
            && let Some(space) = head.rfind(char::is_whitespace)
            && space as f32 > cut as f32 * 0.5
        {
            cut = space;
        }
    }
    Some(std::sync::Arc::new(cut_at(cut)))
}

fn rich_faces(
    rich: &asterune_text::rich_text::RichText,
    spec: FaceSpec,
) -> Vec<(u32, GuiFontFace)> {
    let mut faces: Vec<(u32, GuiFontFace)> = Vec::new();
    for run in &rich.runs {
        let face = spec.with(&run.style);
        let end = u32::try_from(run.range.end).unwrap_or(u32::MAX);
        match faces.last_mut() {
            Some(last) if last.1 == face => last.0 = end,
            _ => faces.push((end, face)),
        }
    }
    faces
}

/// The largest a scene is drawn on a side; `SCRATCH_MAX_SIDE` in
/// `scene_view.rs` must match.
const MAX_SCENE_SIDE: u32 = 2048;

fn resolve_scene_view(
    arena: &InstanceArena,
    layout: &GuiLayoutRect,
    scene: &SceneProperties,
) -> Option<GuiSceneView> {
    let scale = scene.resolution.clamp(0.25, 4.0);
    let width = ((layout.w * scale).round() as u32).clamp(1, MAX_SCENE_SIDE);
    let height = ((layout.h * scale).round() as u32).clamp(1, MAX_SCENE_SIDE);
    let aspect = (layout.w / layout.h.max(0.001)).max(0.001);
    if scene.shows_world {
        return world_scene_view(arena, layout.instance_id, scene, (width, height), aspect);
    }
    let (eye, rotation, field_of_view) =
        gui::scene_camera(arena, layout.instance_id, scene, aspect);
    let parts: Vec<_> = gui::scene_parts(arena, layout.instance_id)
        .into_iter()
        .map(|part| {
            let look = part.renderable;
            let size = part.size();
            let slot = material_library::installed_material_slot(look.material_asset());
            material_library::want_pictures(look.material, slot);
            GuiScenePart {
                model: glam::Mat4::from_scale_rotation_translation(
                    size,
                    part.rotation,
                    part.position,
                )
                .to_cols_array_2d(),
                color: {
                    let mut color = look.color;
                    color[3] = scene_part_alpha(look.material, look.transparency, look.reflectance);
                    color
                },
                uv_scale: [(size.x / 2.0).max(1.0), (size.z / 2.0).max(1.0)],
                size: size.to_array(),
                shape: part
                    .geometry
                    .shape()
                    .unwrap_or(asterune_runtime::instance::object::Shape::Block)
                    as u8,
                material: look.material,
                material_asset: slot,
                reflectance: look.reflectance,
                surface_types: [crate::render::FACE_OUTLINED; 6],
            }
        })
        .collect();
    let projection =
        render::perspective_reverse_z(field_of_view.to_radians(), aspect, 0.05, 8_192.0);
    let view = glam::Mat4::from_rotation_translation(rotation, eye).inverse();
    Some(GuiSceneView {
        instance_id: layout.instance_id,
        pixels: (width, height),
        signature: gui::scene_signature(arena, layout.instance_id, scene, (width, height)),
        render_mode: scene.render_mode,
        redraw_request: scene.redraw_request,
        eye: eye.to_array(),
        view_proj: (projection * view).to_cols_array_2d(),
        ambient: scene.ambient,
        light_color: scene.light_color,
        light_direction: scene
            .light_direction
            .normalize_or(glam::Vec3::NEG_Y)
            .to_array(),
        brightness: scene.brightness.max(0.0),
        environment: scene.environment,
        parts,
        world: None,
    })
}

fn world_scene_view(
    arena: &InstanceArena,
    id: u64,
    scene: &SceneProperties,
    pixels: (u32, u32),
    aspect: f32,
) -> Option<GuiSceneView> {
    let camera = scene
        .current_camera
        .and_then(|camera| match &arena.get(camera)?.component {
            InstanceComponent::Camera(camera) => Some(camera.clone()),
            _ => None,
        })?;
    let near = camera.near_clip.clamp(0.001, 1000.0);
    let projection = if let Some(custom) = camera.custom_projection {
        let reverse = glam::Mat4::from_cols(
            glam::Vec4::X,
            glam::Vec4::Y,
            glam::Vec4::new(0.0, 0.0, -1.0, 0.0),
            glam::Vec4::new(0.0, 0.0, 1.0, 1.0),
        );
        reverse * glam::Mat4::from_cols_array(&custom)
    } else if camera.projection_type == 1 {
        let half_height = (camera.orthographic_size * 0.5).max(0.01);
        let half_width = half_height * aspect;
        render::orthographic_reverse_z(
            -half_width,
            half_width,
            -half_height,
            half_height,
            near,
            camera.view_distance.max(near + 1.0),
        )
    } else {
        render::perspective_infinite_reverse_z(
            camera.field_of_view.clamp(1.0, 120.0).to_radians(),
            aspect,
            near,
        )
    };
    let rotation = camera.rotation.normalize();
    let view = glam::Mat4::from_rotation_translation(rotation, camera.position).inverse();
    Some(GuiSceneView {
        instance_id: id,
        pixels,
        signature: 0,
        render_mode: if scene.render_mode == SCENE_RENDER_MANUAL {
            scene.render_mode
        } else {
            SCENE_RENDER_ALWAYS
        },
        redraw_request: scene.redraw_request,
        eye: camera.position.to_array(),
        view_proj: (projection * view).to_cols_array_2d(),
        ambient: scene.ambient,
        light_color: scene.light_color,
        light_direction: scene
            .light_direction
            .normalize_or(glam::Vec3::NEG_Y)
            .to_array(),
        brightness: scene.brightness.max(0.0),
        environment: scene.environment,
        parts: Vec::new(),
        world: Some(camera.culling_mask),
    })
}

fn scene_part_alpha(material: u8, transparency: f32, reflectance: f32) -> f32 {
    let reflected = reflectance.clamp(0.0, 1.0) * 0.8;
    let effective = if material == 0 {
        transparency * (1.0 - reflected)
    } else {
        transparency
    };
    1.0 - effective
}

pub(super) fn button_background_color(
    layout: &GuiLayoutRect,
    hovered: Option<u64>,
    pressed: Option<u64>,
) -> [f32; 3] {
    let color = layout.component.background_color;
    let Some(button) = &layout.component.button else {
        return color;
    };
    if !button.auto_button_color {
        return color;
    }
    if pressed == Some(layout.instance_id) {
        let target = if hovered == Some(layout.instance_id) {
            1.0
        } else {
            0.0
        };
        return color.map(|channel| channel + (target - channel) * 0.3);
    }
    if hovered == Some(layout.instance_id) {
        return color.map(|channel| channel * 0.7);
    }
    color
}

pub struct WorldLayerCamera<'a> {
    pub eye: glam::Vec3,
    pub occluded: &'a dyn Fn(glam::Vec3, u64) -> bool,
    pub viewer: Option<u64>,
}

impl WorldLayerCamera<'_> {
    pub fn unobstructed(eye: glam::Vec3) -> Self {
        Self {
            eye,
            occluded: &|_, _| false,
            viewer: None,
        }
    }
}

#[derive(Clone, Debug, Default)]
pub struct WorldLayerLayouts {
    pub drawn: Vec<GuiLayoutRect>,
    pub interactive: Vec<GuiLayoutRect>,
}

pub fn collect_world_layer_layouts(
    arena: &InstanceArena,
    viewport: (u32, u32),
    view_proj: glam::Mat4,
    camera: &WorldLayerCamera<'_>,
) -> WorldLayerLayouts {
    let mut layouts = WorldLayerLayouts::default();
    let special = arena.gui_special_ids();
    if special.world_layers.is_empty() {
        return layouts;
    }
    for root in special.world_layers.iter().filter_map(|id| arena.get(*id)) {
        let InstanceComponent::GuiLayer(layer) = &root.component else {
            continue;
        };
        if !layer.enabled || (camera.viewer.is_some() && layer.player_to_hide_from == camera.viewer)
        {
            continue;
        }
        let Some(anchor) = layer_anchor(arena, root.id, layer.adornee) else {
            continue;
        };
        let part_size = anchor.size;
        let surface =
            (root.class == ClassId::SurfaceGui).then(|| SurfaceFace::of(&anchor, layer.face));
        if let Some(face) = &surface
            && face.normal.dot(face.center - camera.eye) > 0.0
        {
            continue;
        }
        let position = surface.as_ref().map_or(anchor.position, |face| face.center);
        let world = position
            + glam::Vec3::from_array(layer.view_offset)
            + glam::Vec3::from_array(layer.world_offset)
            + part_size * glam::Vec3::from_array(layer.extents_offset) * 0.5
            + part_size * glam::Vec3::from_array(layer.extents_offset_world_space) * 0.5;
        let distance = (world - camera.eye).length();
        if distance > 1000.0
            || distance < layer.distance_lower_limit
            || (layer.distance_upper_limit > 0.0 && distance > layer.distance_upper_limit)
        {
            continue;
        }
        let Some(screen) = project_world_to_screen(view_proj, world, viewport) else {
            continue;
        };
        let size = match &surface {
            None => {
                let pixels_per_metre = projected_pixels_per_metre(view_proj, world, viewport);
                [
                    (layer.size[0].scale * pixels_per_metre + layer.size[0].offset as f32).max(1.0),
                    (layer.size[1].scale * pixels_per_metre + layer.size[1].offset as f32).max(1.0),
                ]
            }
            Some(face) => {
                let Some(size) = face.projected_size(view_proj, viewport) else {
                    continue;
                };
                size
            }
        };
        if screen[0] + size[0] < 0.0
            || screen[1] + size[1] < 0.0
            || screen[0] - size[0] > viewport.0 as f32
            || screen[1] - size[1] > viewport.1 as f32
        {
            continue;
        }
        if !layer.always_on_top && (camera.occluded)(world, anchor.id) {
            continue;
        }
        let resolved = resolve_gui_layout_in_rect(
            arena,
            root.id,
            GuiClipRect {
                x: screen[0] - size[0] * (0.5 - layer.size_offset[0]),
                y: screen[1] - size[1] * (0.5 + layer.size_offset[1]),
                w: size[0],
                h: size[1],
            },
            layer.enabled,
        );
        if layer.active {
            layouts.interactive.extend(resolved.iter().cloned());
        }
        if surface.is_none() {
            layouts.drawn.extend(resolved);
        }
    }
    layouts
}

pub struct WorldSurfaceLayout {
    pub id: u64,
    pub layouts: Vec<GuiLayoutRect>,
    pub canvas: (f32, f32),
    pub center: glam::Vec3,
    pub normal: glam::Vec3,
    pub half_across: glam::Vec3,
    pub half_down: glam::Vec3,
    pub on_top: bool,
    pub light_influence: f32,
    pub brightness: f32,
}

pub fn collect_world_surfaces(
    arena: &InstanceArena,
    eye: glam::Vec3,
    limit: usize,
) -> Vec<WorldSurfaceLayout> {
    let mut found: Vec<(f32, WorldSurfaceLayout)> = Vec::new();
    let special = arena.gui_special_ids();
    if special.surfaces.is_empty() {
        return Vec::new();
    }
    for root in special.surfaces.iter().filter_map(|id| arena.get(*id)) {
        let InstanceComponent::GuiLayer(layer) = &root.component else {
            continue;
        };
        if !layer.enabled {
            continue;
        }
        let Some(anchor) = layer_anchor(arena, root.id, layer.adornee) else {
            continue;
        };
        let face = SurfaceFace::of(&anchor, layer.face);
        if face.normal.dot(eye - face.center) <= 0.0 && !layer.always_on_top {
            continue;
        }
        let distance = (face.center - eye).length();
        if distance > 1000.0
            || distance < layer.distance_lower_limit
            || (layer.distance_upper_limit > 0.0 && distance > layer.distance_upper_limit)
        {
            continue;
        }
        let [width, height] = layer.surface_canvas([
            face.half_across.length() * 2.0,
            face.half_down.length() * 2.0,
        ]);
        let canvas = (width, height);
        let layouts = resolve_gui_layout_in_rect(
            arena,
            root.id,
            GuiClipRect {
                x: 0.0,
                y: 0.0,
                w: canvas.0,
                h: canvas.1,
            },
            layer.enabled,
        );
        if layouts.is_empty() {
            continue;
        }
        found.push((
            distance,
            WorldSurfaceLayout {
                id: root.id,
                layouts,
                canvas,
                center: face.center,
                normal: face.normal,
                half_across: face.half_across,
                half_down: face.half_down,
                on_top: layer.always_on_top,
                light_influence: layer.light_influence,
                brightness: layer.brightness,
            },
        ));
    }
    found.sort_by(|a, b| a.0.total_cmp(&b.0));
    found.truncate(limit);
    found.into_iter().map(|(_, surface)| surface).collect()
}

pub fn collect_world_billboards(
    arena: &InstanceArena,
    viewport: (u32, u32),
    view_proj: glam::Mat4,
    camera: &WorldLayerCamera<'_>,
    (right, up): (glam::Vec3, glam::Vec3),
) -> Vec<WorldSurfaceLayout> {
    let eye = camera.eye;
    let mut found = Vec::new();
    let gui_ids = arena.component_ids(ComponentClass::Gui);
    for root in gui_ids
        .iter()
        .filter_map(|id| arena.get(*id))
        .filter(|node| node.class == ClassId::BillboardGui)
    {
        let InstanceComponent::GuiLayer(layer) = &root.component else {
            continue;
        };
        if !layer.enabled {
            continue;
        }
        let Some(anchor) = layer_anchor(arena, root.id, layer.adornee) else {
            continue;
        };
        let world = anchor.position
            + glam::Vec3::from_array(layer.view_offset)
            + glam::Vec3::from_array(layer.world_offset)
            + anchor.size * glam::Vec3::from_array(layer.extents_offset) * 0.5
            + anchor.size * glam::Vec3::from_array(layer.extents_offset_world_space) * 0.5;
        let distance = (world - eye).length();
        if distance > 1000.0
            || distance < layer.distance_lower_limit
            || (layer.distance_upper_limit > 0.0 && distance > layer.distance_upper_limit)
            || project_world_to_screen(view_proj, world, viewport).is_none()
        {
            continue;
        }
        if !layer.always_on_top && (camera.occluded)(world, anchor.id) {
            continue;
        }
        let pixels_per_metre = projected_pixels_per_metre(view_proj, world, viewport).max(1e-3);
        let size = [
            (layer.size[0].scale * pixels_per_metre + layer.size[0].offset as f32).max(1.0),
            (layer.size[1].scale * pixels_per_metre + layer.size[1].offset as f32).max(1.0),
        ];
        let layouts = resolve_gui_layout_in_rect(
            arena,
            root.id,
            GuiClipRect {
                x: 0.0,
                y: 0.0,
                w: size[0],
                h: size[1],
            },
            layer.enabled,
        );
        if layouts.is_empty() {
            continue;
        }
        let metres = |pixels: f32| pixels / pixels_per_metre;
        found.push(WorldSurfaceLayout {
            id: root.id,
            layouts,
            canvas: (size[0], size[1]),
            center: world
                + right * metres(size[0] * layer.size_offset[0])
                + up * metres(size[1] * layer.size_offset[1]),
            normal: right.cross(up).normalize_or(glam::Vec3::Z),
            half_across: right * metres(size[0] * 0.5),
            half_down: -up * metres(size[1] * 0.5),
            on_top: true,
            light_influence: layer.light_influence,
            brightness: layer.brightness,
        });
    }
    found
}

struct SurfaceFace {
    center: glam::Vec3,
    normal: glam::Vec3,
    half_across: glam::Vec3,
    half_down: glam::Vec3,
}

impl SurfaceFace {
    fn of(anchor: &LayerAnchor, face: u8) -> Self {
        let half = anchor.size * 0.5;
        let (normal, across, down) = match face {
            0 => (glam::Vec3::X, glam::Vec3::NEG_Z, glam::Vec3::NEG_Y),
            3 => (glam::Vec3::NEG_X, glam::Vec3::Z, glam::Vec3::NEG_Y),
            1 => (glam::Vec3::Y, glam::Vec3::X, glam::Vec3::Z),
            4 => (glam::Vec3::NEG_Y, glam::Vec3::X, glam::Vec3::NEG_Z),
            2 => (glam::Vec3::Z, glam::Vec3::X, glam::Vec3::NEG_Y),
            _ => (glam::Vec3::NEG_Z, glam::Vec3::NEG_X, glam::Vec3::NEG_Y),
        };
        Self {
            center: anchor.position + anchor.rotation * (normal * half),
            normal: anchor.rotation * normal,
            half_across: anchor.rotation * (across * half),
            half_down: anchor.rotation * (down * half),
        }
    }

    fn projected_size(&self, view_proj: glam::Mat4, viewport: (u32, u32)) -> Option<[f32; 2]> {
        let corner = |across: f32, down: f32| {
            project_world_to_screen(
                view_proj,
                self.center + self.half_across * across + self.half_down * down,
                viewport,
            )
            .map(glam::Vec2::from_array)
        };
        let (top_left, top_right, bottom_left, bottom_right) = (
            corner(-1.0, -1.0)?,
            corner(1.0, -1.0)?,
            corner(-1.0, 1.0)?,
            corner(1.0, 1.0)?,
        );
        let width = (top_left.distance(top_right) + bottom_left.distance(bottom_right)) * 0.5;
        let height = (top_left.distance(bottom_left) + top_right.distance(bottom_right)) * 0.5;
        Some([width.max(1.0), height.max(1.0)])
    }
}

fn projected_pixels_per_metre(
    view_proj: glam::Mat4,
    world: glam::Vec3,
    viewport: (u32, u32),
) -> f32 {
    let right = glam::Vec3::new(view_proj.x_axis.x, view_proj.y_axis.x, view_proj.z_axis.x)
        .normalize_or_zero();
    let (Some(here), Some(step)) = (
        project_world_to_screen(view_proj, world, viewport),
        project_world_to_screen(view_proj, world + right, viewport),
    ) else {
        return 1.0;
    };
    ((step[0] - here[0]).powi(2) + (step[1] - here[1]).powi(2))
        .sqrt()
        .max(0.01)
}

struct LayerAnchor {
    id: u64,
    position: glam::Vec3,
    rotation: glam::Quat,
    size: glam::Vec3,
}

fn layer_anchor(arena: &InstanceArena, root_id: u64, adornee: Option<u64>) -> Option<LayerAnchor> {
    let mut current = adornee.or_else(|| arena.get(root_id).and_then(|node| node.parent));
    while let Some(id) = current {
        let node = arena.get(id)?;
        if let InstanceComponent::Object(object) = &node.component {
            if !under_world(arena, id) {
                return None;
            }
            let pose = arena.world_pose(id)?;
            return Some(LayerAnchor {
                id,
                position: pose.position,
                rotation: pose.rotation,
                size: object.size(),
            });
        }
        current = node.parent;
    }
    None
}

fn under_world(arena: &InstanceArena, id: u64) -> bool {
    let mut current = arena.get(id).and_then(|node| node.parent);
    while let Some(parent) = current {
        let Some(node) = arena.get(parent) else {
            return false;
        };
        if node.class == ClassId::World {
            return true;
        }
        current = node.parent;
    }
    false
}

fn project_world_to_screen(
    view_proj: glam::Mat4,
    position: glam::Vec3,
    viewport: (u32, u32),
) -> Option<[f32; 2]> {
    let clip = view_proj * position.extend(1.0);
    if clip.w <= 0.0 {
        return None;
    }
    let ndc = clip.truncate() / clip.w;
    if ndc.z < -1.0 || ndc.z > 1.0 {
        return None;
    }
    Some([
        (ndc.x * 0.5 + 0.5) * viewport.0 as f32,
        (0.5 - ndc.y * 0.5) * viewport.1 as f32,
    ])
}

pub(super) fn gui_color(rgb: [f32; 3], alpha: f32) -> [f32; 4] {
    [
        rgb[0].clamp(0.0, 1.0),
        rgb[1].clamp(0.0, 1.0),
        rgb[2].clamp(0.0, 1.0),
        alpha,
    ]
}
