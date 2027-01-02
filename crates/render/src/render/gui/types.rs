use asterune_runtime::gui::{GuiAffine, GuiClipMask, GuiClipRect, TextXAlignment, TextYAlignment};
use asterune_text::rich_text::RichText;
use asterune_text::{FaceSpec, GuiFontFace, TextStyle};
use bytemuck::{Pod, Zeroable};

use super::super::glyph::WHITE_UV_RECT;
use crate::render::gui::damage::{Area, mix_bytes};
use crate::render::shaders::Wgsl;

pub(super) const GUI_SHADER_SOURCE: Wgsl =
    Wgsl::new(|| wgsl_join!(wgsl!("gui_common"), wgsl!("gui")));
pub(super) const INITIAL_INSTANCE_CAPACITY: usize = 64;

#[repr(C)]
#[derive(Clone, Copy, Debug, Pod, Zeroable)]
pub(super) struct GuiVertex {
    pub(super) position: [f32; 2],
    pub(super) uv: [f32; 2],
}

#[repr(C)]
#[derive(Clone, Copy, Debug, Pod, Zeroable)]
pub(super) struct GuiInstance {
    pub(super) color: [f32; 4],
    pub(super) screen_rect: [f32; 4],
    pub(super) uv_rect: [f32; 4],
    pub(super) rotation: [f32; 4],
    pub(super) radii: [f32; 4],
    pub(super) stroke_color: [f32; 4],
    pub(super) shape: [f32; 4],
    pub(super) effect: [f32; 4],
    pub(super) paint_transform: [f32; 4],
    pub(super) slots: [f32; 4],
    pub(super) transform: [f32; 4],
    pub(super) transform_offset: [f32; 4],
    pub(super) effect_row: [f32; 4],
}

impl GuiInstance {
    pub(super) const UPRIGHT: [[f32; 4]; 2] = [[1.0, 0.0, 0.0, 1.0], [0.0; 4]];

    pub(super) fn moved_by(transform: Option<GuiAffine>) -> [[f32; 4]; 2] {
        match transform {
            Some(GuiAffine { linear, offset }) => [linear, [offset[0], offset[1], 0.0, 0.0]],
            None => Self::UPRIGHT,
        }
    }

    pub(super) fn upright(&self) -> bool {
        (self.rotation[0] - 1.0).abs() < 1e-4
            && self.rotation[1].abs() < 1e-4
            && self.transform == Self::UPRIGHT[0]
            && self.transform_offset == Self::UPRIGHT[1]
    }

    /// The box around the drawn quad, as `gui_vertex` places it.
    pub(super) fn corners(&self) -> ([f32; 2], [f32; 2]) {
        let [x, y, w, h] = self.screen_rect;
        let pad = self.shape[3];
        let (low, high) = ([x - pad, y - pad], [x + w + pad, y + h + pad]);
        if self.upright() {
            return (low, high);
        }
        let [cos, sin, about_x, about_y] = self.rotation;
        let [a, b, c, d] = self.transform;
        let mut around = ([f32::MAX; 2], [f32::MIN; 2]);
        for [x, y] in [low, high, [low[0], high[1]], [high[0], low[1]]] {
            let (dx, dy) = (x - about_x, y - about_y);
            let (x, y) = (dx * cos - dy * sin + about_x, dx * sin + dy * cos + about_y);
            let moved = [
                a * x + b * y + self.transform_offset[0],
                c * x + d * y + self.transform_offset[1],
            ];
            for axis in 0..2 {
                around.0[axis] = around.0[axis].min(moved[axis]);
                around.1[axis] = around.1[axis].max(moved[axis]);
            }
        }
        around
    }
}

#[repr(C)]
#[derive(Clone, Copy, Debug, Default, Pod, Zeroable)]
pub(super) struct GuiPaintEntry {
    pub(super) sweep: [f32; 4],
    pub(super) shape: [f32; 4],
}

#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Pod, Zeroable)]
pub(super) struct GuiClipEntry {
    bounds: [f32; 4],
    radii: [f32; 4],
    rotation: [f32; 4],
    back: [f32; 4],
    back_offset: [f32; 4],
}

impl GuiClipEntry {
    pub(super) fn from_mask(mask: &GuiClipMask) -> Self {
        let rect = mask.rect;
        let (sin, cos, origin) = match mask.rotation {
            Some((degrees, origin)) => {
                let (sin, cos) = degrees.to_radians().sin_cos();
                (sin, cos, origin)
            }
            None => (0.0, 1.0, [0.0; 2]),
        };
        let back = GuiInstance::moved_by(mask.transform.and_then(|moved| moved.inverse()));
        Self {
            bounds: [
                rect.x + rect.w * 0.5,
                rect.y + rect.h * 0.5,
                rect.w * 0.5,
                rect.h * 0.5,
            ],
            radii: mask.radii,
            rotation: [cos, sin, origin[0], origin[1]],
            back: back[0],
            back_offset: back[1],
        }
    }

    /// The pixels this clip leaves untouched.
    pub(super) fn inside(&self) -> Area {
        let still = self.rotation[..2] == [1.0, 0.0]
            && self.back == GuiInstance::UPRIGHT[0]
            && self.back_offset == GuiInstance::UPRIGHT[1];
        if !still {
            return Area::default();
        }
        let [x, y, half_w, half_h] = self.bounds;
        inside_rounded(
            [x - half_w, y - half_h, half_w * 2.0, half_h * 2.0],
            self.radii,
            0.0,
        )
    }
}

/// The largest area of whole pixels at least `inset` inside a rounded box.
pub(super) fn inside_rounded([x, y, w, h]: [f32; 4], radii: [f32; 4], inset: f32) -> Area {
    let radius = radii
        .iter()
        .copied()
        .fold(0.0, f32::max)
        .min(w.min(h) * 0.5);
    let corner = (radius - inset).max(0.0) * (1.0 - std::f32::consts::FRAC_1_SQRT_2);
    let edge = inset + corner + 0.5;
    Area::within([x + edge, y + edge], [x + w - edge, y + h - edge])
}

pub(super) const INITIAL_TABLE_ROWS: usize = 64;

#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Pod, Zeroable)]
pub(super) struct GuiViewportUniform {
    pub(super) size: [f32; 2],
    pub(super) origin: [f32; 2],
    pub(super) screen: [f32; 2],
    pub(super) pointer: [f32; 2],
    pub(super) clock: [f32; 4],
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum GuiGradientKind {
    Linear {
        direction: [f32; 2],
    },
    Radial {
        center: [f32; 2],
        radius: f32,
        aspect: f32,
    },
    Angular {
        center: [f32; 2],
        start_turns: f32,
    },
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct GuiGradientStop {
    pub at: f32,
    pub color: [f32; 3],
    pub opacity: f32,
}

#[derive(Clone, Debug, PartialEq)]
pub struct GuiGradient {
    pub kind: GuiGradientKind,
    pub stops: Vec<GuiGradientStop>,
}

impl GuiGradient {
    pub(super) fn key(&self) -> u64 {
        let (kind, values) = match self.kind {
            GuiGradientKind::Linear { direction } => (0, [direction[0], direction[1], 0.0, 0.0]),
            GuiGradientKind::Radial {
                center,
                radius,
                aspect,
            } => (1, [center[0], center[1], radius, aspect]),
            GuiGradientKind::Angular {
                center,
                start_turns,
            } => (2, [center[0], center[1], start_turns, 0.0]),
        };
        self.stops
            .iter()
            .fold(mix_bytes(kind, &values), |key, stop| {
                let [r, g, b] = stop.color;
                mix_bytes(key, &[stop.at, r, g, b, stop.opacity])
            })
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct GuiStroke {
    pub thickness: f32,
    pub center: f32,
    pub color: [f32; 4],
    pub gradient: Option<u16>,
    pub dash: [f32; 2],
    pub square: bool,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum GuiSurface {
    Shape {
        stroke: GuiStroke,
    },
    Glyph {
        text_px: f32,
    },
    Vector {
        icon: u16,
    },
    Shadow {
        blur: f32,
        spread: f32,
        offset: [f32; 2],
        inner: bool,
    },
    Scene {
        view: u32,
    },
    Backdrop {
        blur: f32,
        saturation: f32,
    },
    Image {
        image: u32,
        slice: Option<GuiSlice>,
        pixelated: bool,
        fit: GuiImageFit,
    },
    Path {
        path: u32,
    },
}

#[derive(Clone, Debug, PartialEq)]
pub struct GuiPath {
    pub points: Vec<[f32; 2]>,
    pub closed: bool,
    pub thickness: f32,
    pub color: [f32; 4],
    pub gradient: Option<u16>,
    pub dash: [f32; 2],
    pub glow: f32,
    pub glow_opacity: f32,
    pub fill: [f32; 4],
}

impl GuiPath {
    pub(super) fn reach(&self) -> f32 {
        self.thickness * 0.5 + self.glow + 1.5
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub enum GuiImageFit {
    #[default]
    Stretch,
    Fit,
    Crop,
    Tile([f32; 2]),
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct GuiSlice {
    pub center: [f32; 4],
    pub scale: f32,
}

pub(super) const MODE_SHAPE: f32 = 0.0;
pub(super) const MODE_GLYPH: f32 = 1.0;
pub(super) const MODE_INNER_SHADOW: f32 = 3.0;
pub(super) const MODE_SCENE: f32 = 4.0;
pub(super) const MODE_PATH: f32 = 7.0;
pub(super) const MODE_PATH_FILL: f32 = 8.0;

impl GuiSurface {
    pub(super) fn padding(&self) -> f32 {
        match self {
            Self::Shape { stroke } if stroke.thickness > 0.0 => {
                (stroke.center + stroke.thickness * 0.5).max(0.0) + 1.0
            }
            Self::Shape { .. } => 1.0,
            Self::Glyph { .. }
            | Self::Vector { .. }
            | Self::Scene { .. }
            | Self::Image { .. }
            | Self::Path { .. }
            | Self::Backdrop { .. } => 0.0,
            Self::Shadow {
                blur,
                spread,
                offset,
                ..
            } => blur + spread.max(0.0) + offset[0].abs().max(offset[1].abs()) + 1.0,
        }
    }

    pub(super) fn mode(&self) -> f32 {
        match self {
            Self::Shape { .. } => MODE_SHAPE,
            Self::Glyph { .. } | Self::Vector { .. } => MODE_GLYPH,
            Self::Shadow { inner: false, .. } => 2.0,
            Self::Shadow { inner: true, .. } => MODE_INNER_SHADOW,
            Self::Scene { .. } => MODE_SCENE,
            Self::Image { .. } => 5.0,
            Self::Backdrop { .. } => 6.0,
            Self::Path { .. } => MODE_PATH,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct GuiQuad {
    pub rect: [f32; 4],
    pub uv_rect: [f32; 4],
    pub color: [f32; 4],
    pub rotation_degrees: f32,
    pub rotation_origin: [f32; 2],
    pub transform: Option<GuiAffine>,
    pub clip_rect: Option<GuiClipRect>,
    pub corner_radii: [f32; 4],
    pub surface: GuiSurface,
    pub fill_gradient: Option<u16>,
    pub clip_mask: Option<GuiClipMask>,
    pub paint_transform: [f32; 4],
    pub effect: Option<u16>,
}

impl GuiQuad {
    pub fn new(rect: [f32; 4], color: [f32; 4]) -> Self {
        Self {
            rect,
            uv_rect: WHITE_UV_RECT,
            color,
            rotation_degrees: 0.0,
            rotation_origin: [rect[0] + rect[2] * 0.5, rect[1] + rect[3] * 0.5],
            transform: None,
            clip_rect: None,
            corner_radii: [0.0; 4],
            surface: GuiSurface::Glyph { text_px: 0.0 },
            fill_gradient: None,
            clip_mask: None,
            paint_transform: [1.0, 1.0, 0.0, 0.0],
            effect: None,
        }
    }

    pub fn with_radius(mut self, radius: f32) -> Self {
        self.corner_radii = [radius; 4];
        self
    }

    pub fn with_clip(mut self, clip: Option<GuiClipRect>) -> Self {
        self.clip_rect = clip;
        self
    }

    pub fn with_clip_mask(mut self, mask: Option<GuiClipMask>) -> Self {
        self.clip_mask = mask;
        self
    }
}

#[derive(Debug, PartialEq)]
pub(super) struct GuiTextRun {
    pub after_quad: usize,
    pub rect: [f32; 4],
    pub text: String,
    pub style: TextStyle,
    pub color: [f32; 4],
    pub rich: Option<GuiRichRun>,
    pub max_visible: Option<usize>,
    pub wrapped: bool,
    pub x_alignment: TextXAlignment,
    pub y_alignment: TextYAlignment,
    pub rotation_degrees: f32,
    pub rotation_origin: [f32; 2],
    pub clip_rect: Option<GuiClipRect>,
    pub gradient: Option<u16>,
    pub clip_mask: Option<GuiClipMask>,
    pub transform: Option<GuiAffine>,
    pub effect: Option<u16>,
}

impl Clone for GuiTextRun {
    fn clone(&self) -> Self {
        Self {
            after_quad: self.after_quad,
            rect: self.rect,
            text: self.text.clone(),
            style: self.style,
            color: self.color,
            rich: self.rich.clone(),
            max_visible: self.max_visible,
            wrapped: self.wrapped,
            x_alignment: self.x_alignment,
            y_alignment: self.y_alignment,
            rotation_degrees: self.rotation_degrees,
            rotation_origin: self.rotation_origin,
            clip_rect: self.clip_rect,
            gradient: self.gradient,
            clip_mask: self.clip_mask,
            transform: self.transform,
            effect: self.effect,
        }
    }

    fn clone_from(&mut self, source: &Self) {
        self.after_quad = source.after_quad;
        self.rect = source.rect;
        self.text.clone_from(&source.text);
        self.style = source.style;
        self.color = source.color;
        self.rich.clone_from(&source.rich);
        self.max_visible = source.max_visible;
        self.wrapped = source.wrapped;
        self.x_alignment = source.x_alignment;
        self.y_alignment = source.y_alignment;
        self.rotation_degrees = source.rotation_degrees;
        self.rotation_origin = source.rotation_origin;
        self.clip_rect = source.clip_rect;
        self.gradient = source.gradient;
        self.clip_mask = source.clip_mask;
        self.transform = source.transform;
        self.effect = source.effect;
    }
}

#[derive(Clone, Debug, PartialEq)]
pub(super) struct GuiRichRun {
    pub text: std::sync::Arc<RichText>,
    pub spec: FaceSpec,
    pub faces: Vec<(u32, GuiFontFace)>,
    pub fade: f32,
    pub stroke: bool,
    pub images: Vec<GuiInlineImage>,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) enum GuiInlineImage {
    Raster(u32),
    Vector(u16),
    Missing,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct GuiScenePart {
    pub model: [[f32; 4]; 4],
    pub color: [f32; 4],
    pub uv_scale: [f32; 2],
    pub size: [f32; 3],
    pub shape: u8,
    pub material: u8,
    pub material_asset: u32,
    pub reflectance: f32,
    pub surface_types: [u8; 6],
}

#[derive(Clone, Debug, PartialEq)]
pub struct GuiSceneView {
    pub instance_id: u64,
    pub pixels: (u32, u32),
    pub signature: u64,
    pub render_mode: u8,
    pub redraw_request: u32,
    pub eye: [f32; 3],
    pub view_proj: [[f32; 4]; 4],
    pub ambient: [f32; 3],
    pub light_color: [f32; 3],
    pub light_direction: [f32; 3],
    pub brightness: f32,
    pub environment: bool,
    pub parts: Vec<GuiScenePart>,
    pub world: Option<u32>,
}

#[derive(Debug)]
pub struct Shared<T>(std::sync::Arc<Vec<T>>);

impl<T> Default for Shared<T> {
    fn default() -> Self {
        Self(std::sync::Arc::new(Vec::new()))
    }
}

impl<T> Clone for Shared<T> {
    fn clone(&self) -> Self {
        Self(std::sync::Arc::clone(&self.0))
    }
}

impl<T: PartialEq> PartialEq for Shared<T> {
    fn eq(&self, other: &Self) -> bool {
        std::sync::Arc::ptr_eq(&self.0, &other.0) || *self.0 == *other.0
    }
}

impl<T> std::ops::Deref for Shared<T> {
    type Target = Vec<T>;
    fn deref(&self) -> &Vec<T> {
        &self.0
    }
}

impl<T: Clone> std::ops::DerefMut for Shared<T> {
    fn deref_mut(&mut self) -> &mut Vec<T> {
        std::sync::Arc::make_mut(&mut self.0)
    }
}

impl<T> From<Vec<T>> for Shared<T> {
    fn from(list: Vec<T>) -> Self {
        Self(std::sync::Arc::new(list))
    }
}

impl<T> FromIterator<T> for Shared<T> {
    fn from_iter<I: IntoIterator<Item = T>>(items: I) -> Self {
        Self(std::sync::Arc::new(items.into_iter().collect()))
    }
}

impl<'a, T> IntoIterator for &'a Shared<T> {
    type Item = &'a T;
    type IntoIter = std::slice::Iter<'a, T>;
    fn into_iter(self) -> Self::IntoIter {
        self.0.iter()
    }
}

impl<'a, T: Clone> IntoIterator for &'a mut Shared<T> {
    type Item = &'a mut T;
    type IntoIter = std::slice::IterMut<'a, T>;
    fn into_iter(self) -> Self::IntoIter {
        std::sync::Arc::make_mut(&mut self.0).iter_mut()
    }
}

#[derive(Debug, Default)]
pub struct GuiRenderData {
    pub quads: Shared<GuiQuad>,
    pub(super) text_runs: Shared<GuiTextRun>,
    pub gradients: Vec<GuiGradient>,
    pub scene_views: Vec<GuiSceneView>,
    pub images: Vec<String>,
    pub paths: Vec<GuiPath>,
    pub effects: Vec<GuiEffectDraw>,
    pub(super) shaders: std::sync::Arc<[GuiShaderCode]>,
}

impl PartialEq for GuiRenderData {
    fn eq(&self, other: &Self) -> bool {
        self.quads.len() == other.quads.len()
            && self.text_runs.len() == other.text_runs.len()
            && self.text_runs == other.text_runs
            && self.images == other.images
            && self.gradients == other.gradients
            && self.scene_views == other.scene_views
            && self.paths == other.paths
            && self.effects == other.effects
            && std::sync::Arc::ptr_eq(&self.shaders, &other.shaders)
            && self.quads == other.quads
    }
}

impl Clone for GuiRenderData {
    fn clone(&self) -> Self {
        Self {
            quads: self.quads.clone(),
            text_runs: self.text_runs.clone(),
            gradients: self.gradients.clone(),
            scene_views: self.scene_views.clone(),
            images: self.images.clone(),
            paths: self.paths.clone(),
            effects: self.effects.clone(),
            shaders: self.shaders.clone(),
        }
    }

    fn clone_from(&mut self, source: &Self) {
        self.quads.clone_from(&source.quads);
        self.text_runs.clone_from(&source.text_runs);
        self.gradients.clone_from(&source.gradients);
        self.scene_views.clone_from(&source.scene_views);
        self.images.clone_from(&source.images);
        self.paths.clone_from(&source.paths);
        self.effects.clone_from(&source.effects);
        self.shaders.clone_from(&source.shaders);
    }
}

fn scale_rect(rect: GuiClipRect, by: f32) -> GuiClipRect {
    GuiClipRect {
        x: rect.x * by,
        y: rect.y * by,
        w: rect.w * by,
        h: rect.h * by,
    }
}

fn scale_mask(mask: GuiClipMask, by: f32) -> GuiClipMask {
    GuiClipMask {
        rect: scale_rect(mask.rect, by),
        radii: mask.radii.map(|radius| radius * by),
        rotation: mask
            .rotation
            .map(|(degrees, origin)| (degrees, origin.map(|value| value * by))),
        transform: mask.transform.map(|moved| moved.scaled(by)),
    }
}

fn scale4(values: [f32; 4], by: f32) -> [f32; 4] {
    values.map(|value| value * by)
}

impl GuiRenderData {
    pub(crate) fn has_text_runs(&self) -> bool {
        !self.text_runs.is_empty()
    }

    pub(crate) fn scaled(&self, by: f32) -> GuiRenderData {
        let mut data = self.clone();
        for quad in &mut data.quads {
            quad.rect = scale4(quad.rect, by);
            quad.rotation_origin = quad.rotation_origin.map(|value| value * by);
            quad.transform = quad.transform.map(|moved| moved.scaled(by));
            quad.clip_rect = quad.clip_rect.map(|rect| scale_rect(rect, by));
            quad.clip_mask = quad.clip_mask.map(|mask| scale_mask(mask, by));
            quad.corner_radii = scale4(quad.corner_radii, by);
            match &mut quad.surface {
                GuiSurface::Shape { stroke } => {
                    stroke.thickness *= by;
                    stroke.center *= by;
                    stroke.dash = stroke.dash.map(|value| value * by);
                }
                GuiSurface::Backdrop { blur, .. } => *blur *= by,
                GuiSurface::Glyph { text_px } => *text_px *= by,
                GuiSurface::Shadow {
                    blur,
                    spread,
                    offset,
                    ..
                } => {
                    *blur *= by;
                    *spread *= by;
                    *offset = offset.map(|value| value * by);
                }
                GuiSurface::Image {
                    slice: Some(slice), ..
                } => slice.scale *= by,
                GuiSurface::Image {
                    slice: None,
                    fit: GuiImageFit::Tile(size),
                    ..
                } => *size = size.map(|value| value * by),
                GuiSurface::Image { slice: None, .. }
                | GuiSurface::Vector { .. }
                | GuiSurface::Path { .. }
                | GuiSurface::Scene { .. } => {}
            }
        }
        for path in &mut data.paths {
            for point in &mut path.points {
                *point = point.map(|value| value * by);
            }
            path.thickness *= by;
            path.dash = path.dash.map(|value| value * by);
            path.glow *= by;
        }
        for effect in &mut data.effects {
            effect.rect = scale4(effect.rect, by);
            effect.radii = scale4(effect.radii, by);
            effect.settings.overflow *= by;
            effect.settings.behind_blur *= by;
            effect.rotation_origin = effect.rotation_origin.map(|value| value * by);
            effect.transform = effect.transform.map(|moved| moved.scaled(by));
            effect.clip_rect = effect.clip_rect.map(|rect| scale_rect(rect, by));
            effect.clip_mask = effect.clip_mask.map(|mask| scale_mask(mask, by));
        }
        for run in &mut data.text_runs {
            run.rect = scale4(run.rect, by);
            run.rotation_origin = run.rotation_origin.map(|value| value * by);
            run.transform = run.transform.map(|moved| moved.scaled(by));
            run.clip_rect = run.clip_rect.map(|rect| scale_rect(rect, by));
            run.clip_mask = run.clip_mask.map(|mask| scale_mask(mask, by));
            run.style.font_size = ((run.style.font_size as f32) * by)
                .round()
                .clamp(1.0, u16::MAX as f32) as u16;
            run.style.letter_spacing *= by;
        }
        for view in &mut data.scene_views {
            view.pixels = (
                ((view.pixels.0 as f32) * by).round() as u32,
                ((view.pixels.1 as f32) * by).round() as u32,
            );
        }
        data
    }

    pub fn placed(&self, scale: f32, within: [f32; 4]) -> GuiRenderData {
        let mut data = if scale == 1.0 {
            self.clone()
        } else {
            self.scaled(scale)
        };
        let [dx, dy, width, height] = within;
        let bounds = GuiClipRect {
            x: dx,
            y: dy,
            w: width.max(0.0),
            h: height.max(0.0),
        };
        let moved = |rect: GuiClipRect| GuiClipRect {
            x: rect.x + dx,
            y: rect.y + dy,
            ..rect
        };
        let clip = |rect: Option<GuiClipRect>| {
            Some(rect.map_or(bounds, |rect| moved(rect).intersect(bounds)))
        };
        let mask = |mask: Option<GuiClipMask>| {
            mask.map(|mask| GuiClipMask {
                rect: moved(mask.rect),
                rotation: mask
                    .rotation
                    .map(|(degrees, origin)| (degrees, [origin[0] + dx, origin[1] + dy])),
                transform: mask.transform.map(|moved| moved.moved([dx, dy])),
                ..mask
            })
        };
        for quad in &mut data.quads {
            quad.rect[0] += dx;
            quad.rect[1] += dy;
            quad.rotation_origin = [quad.rotation_origin[0] + dx, quad.rotation_origin[1] + dy];
            quad.transform = quad.transform.map(|moved| moved.moved([dx, dy]));
            quad.clip_rect = clip(quad.clip_rect);
            quad.clip_mask = mask(quad.clip_mask);
        }
        for run in &mut data.text_runs {
            run.rect[0] += dx;
            run.rect[1] += dy;
            run.rotation_origin = [run.rotation_origin[0] + dx, run.rotation_origin[1] + dy];
            run.transform = run.transform.map(|moved| moved.moved([dx, dy]));
            run.clip_rect = clip(run.clip_rect);
            run.clip_mask = mask(run.clip_mask);
        }
        data
    }

    pub fn shares_lists(&self, other: &GuiRenderData) -> bool {
        std::sync::Arc::ptr_eq(&self.quads.0, &other.quads.0)
            && std::sync::Arc::ptr_eq(&self.text_runs.0, &other.text_runs.0)
            && self.images == other.images
            && self.gradients == other.gradients
            && self.paths == other.paths
    }

    pub fn under(&self, over: &GuiRenderData) -> GuiRenderData {
        if self.quads.is_empty() && self.text_runs.is_empty() {
            return over.clone();
        }
        let mut data = self.clone();
        let quads = data.quads.len();
        let gradients: Vec<Option<u16>> = over
            .gradients
            .iter()
            .map(|gradient| intern_gradient(&mut data.gradients, gradient.clone()))
            .collect();
        let images: Vec<u32> = over
            .images
            .iter()
            .map(|content| intern_image(&mut data.images, content))
            .collect();
        let views = data.scene_views.len() as u32;
        data.scene_views.extend(over.scene_views.iter().cloned());
        let paths = data.paths.len() as u32;
        data.paths.extend(over.paths.iter().map(|path| {
            GuiPath {
                gradient: path
                    .gradient
                    .and_then(|index| gradients.get(index as usize).copied().flatten()),
                ..path.clone()
            }
        }));
        let gradient = |index: Option<u16>| {
            index.and_then(|index| gradients.get(index as usize).copied().flatten())
        };
        let mut list: Vec<GuiQuad> = Vec::with_capacity(quads + over.quads.len());
        list.extend(data.quads.iter().copied());
        list.extend(over.quads.iter().map(|quad| {
            let mut quad = *quad;
            quad.fill_gradient = gradient(quad.fill_gradient);
            match &mut quad.surface {
                GuiSurface::Shape { stroke } => stroke.gradient = gradient(stroke.gradient),
                GuiSurface::Image { image, .. } => {
                    *image = images.get(*image as usize).copied().unwrap_or(*image)
                }
                GuiSurface::Scene { view } => *view += views,
                GuiSurface::Path { path } => *path += paths,
                _ => {}
            }
            quad
        }));
        data.quads = list.into();
        let mut runs: Vec<GuiTextRun> =
            Vec::with_capacity(data.text_runs.len() + over.text_runs.len());
        runs.extend(data.text_runs.iter().cloned());
        runs.extend(over.text_runs.iter().map(|run| {
            let mut run = run.clone();
            run.after_quad += quads;
            run.gradient = gradient(run.gradient);
            if let Some(rich) = &mut run.rich {
                for inline in &mut rich.images {
                    if let GuiInlineImage::Raster(image) = inline {
                        *image = images.get(*image as usize).copied().unwrap_or(*image);
                    }
                }
            }
            run
        }));
        data.text_runs = runs.into();
        data
    }

    #[cfg(any(test, feature = "test-support"))]
    pub fn run_texts(&self) -> Vec<&str> {
        self.text_runs.iter().map(|run| run.text.as_str()).collect()
    }

    #[cfg(test)]
    pub(super) fn intern_gradient(&mut self, gradient: GuiGradient) -> Option<u16> {
        intern_gradient(&mut self.gradients, gradient)
    }
}

fn intern_image(images: &mut Vec<String>, content: &str) -> u32 {
    if let Some(index) = images.iter().position(|known| known == content) {
        return index as u32;
    }
    images.push(content.to_owned());
    (images.len() - 1) as u32
}

fn intern_gradient(gradients: &mut Vec<GuiGradient>, gradient: GuiGradient) -> Option<u16> {
    if gradient.stops.is_empty() {
        return None;
    }
    if let Some(index) = gradients
        .iter()
        .position(|candidate| candidate.kind == gradient.kind && candidate.stops == gradient.stops)
    {
        return u16::try_from(index).ok();
    }
    let index = u16::try_from(gradients.len()).ok()?;
    gradients.push(gradient);
    Some(index)
}

#[derive(Default)]
pub(super) struct GuiFrameBuilder {
    pub(super) quads: Vec<GuiQuad>,
    pub(super) text_runs: Vec<GuiTextRun>,
    pub(super) gradients: Vec<GuiGradient>,
    pub(super) scene_views: Vec<GuiSceneView>,
    pub(super) images: Vec<String>,
    pub(super) paths: Vec<GuiPath>,
    pub(super) effects: Vec<GuiEffectDraw>,
}

impl GuiFrameBuilder {
    pub(super) fn intern_image(&mut self, content: &str) -> u32 {
        intern_image(&mut self.images, content)
    }

    pub(super) fn intern_gradient(&mut self, gradient: GuiGradient) -> Option<u16> {
        intern_gradient(&mut self.gradients, gradient)
    }

    pub(super) fn finish(self) -> GuiRenderData {
        GuiRenderData {
            quads: self.quads.into(),
            text_runs: self.text_runs.into(),
            gradients: self.gradients,
            scene_views: self.scene_views,
            images: self.images,
            paths: self.paths,
            effects: self.effects,
            shaders: Default::default(),
        }
    }
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct GuiInteraction {
    pub hovered: Option<u64>,
    pub pressed: Option<u64>,
    pub focused: Option<u64>,
    pub focus_ring: Option<GuiFocusRing>,
    pub caret_visible: bool,
    pub composition: Option<GuiComposition>,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct GuiFocusRing {
    pub target: u64,
    pub color: [f32; 3],
    pub thickness: f32,
}

impl GuiFocusRing {
    pub fn of(world: &asterune_runtime::world::World) -> Option<Self> {
        let target = world.gui_focus().filter(|_| world.gui_focus_visible())?;
        let (color, thickness) = world.focus_ring_style();
        Some(Self {
            target,
            color,
            thickness,
        })
    }
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct GuiComposition {
    pub text: String,
    pub caret: usize,
}

#[derive(Clone, Debug)]
pub struct GuiShaderCode {
    pub hash: u64,
    pub source: std::sync::Arc<str>,
}

impl PartialEq for GuiShaderCode {
    fn eq(&self, other: &Self) -> bool {
        self.hash == other.hash
    }
}

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub struct GuiLayerSpan {
    pub start: (u32, u32),
    pub end: (u32, u32),
}

#[derive(Clone, Debug, PartialEq)]
pub struct GuiEffectDraw {
    pub element: u64,
    pub shader: GuiShaderCode,
    pub settings: asterune_runtime::gui::GuiEffect,
    pub rect: [f32; 4],
    pub radii: [f32; 4],
    pub color: [f32; 4],
    pub state: u32,
    pub rotation_degrees: f32,
    pub rotation_origin: [f32; 2],
    pub transform: Option<GuiAffine>,
    pub clip_rect: Option<GuiClipRect>,
    pub clip_mask: Option<GuiClipMask>,
    pub layer: Option<GuiLayerSpan>,
}
