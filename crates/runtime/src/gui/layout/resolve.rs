use rustc_hash::FxHashMap;

use super::super::{GuiLayoutKind, GuiObjectComponent, GuiObjectKind, ScrollingProperties};
use crate::gui::layout::cache;
use crate::gui::layout::settings::{
    apply_size_constraints, resolve_rect, resolve_rect_with_box, resolve_udim, resolve_udim2,
};
use crate::gui::{
    Align, BackdropBlur, Flow, GradientPaint, GuiDecor, GuiLayoutComponent, Justify, ShadowCast,
    StrokeAlign, stats,
};
use crate::instance::{ClassId, ComponentClass, InstanceArena, InstanceComponent, InstanceId};
use crate::reflection::UDimValue;
use crate::text_metrics;

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct GuiClipRect {
    pub x: f32,
    pub y: f32,
    pub w: f32,
    pub h: f32,
}

impl GuiClipRect {
    pub fn intersect(self, other: Self) -> Self {
        let left = self.x.max(other.x);
        let top = self.y.max(other.y);
        let right = (self.x + self.w).min(other.x + other.w);
        let bottom = (self.y + self.h).min(other.y + other.h);
        Self {
            x: left,
            y: top,
            w: (right - left).max(0.0),
            h: (bottom - top).max(0.0),
        }
    }
}

pub type GuiRotation = (f32, [f32; 2]);

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct GuiAffine {
    pub linear: [f32; 4],
    pub offset: [f32; 2],
}

impl GuiAffine {
    pub const IDENTITY: Self = Self {
        linear: [1.0, 0.0, 0.0, 1.0],
        offset: [0.0; 2],
    };

    pub fn skew(skew: [f32; 2], degrees: f32, origin: [f32; 2]) -> Self {
        let (sin, cos) = degrees.to_radians().sin_cos();
        let turn = [cos, -sin, sin, cos];
        let back = [cos, sin, -sin, cos];
        let shear = [1.0, -skew[0], skew[1], 1.0];
        let linear = mul2(turn, mul2(shear, back));
        let moved = apply2(linear, origin);
        Self {
            linear,
            offset: [origin[0] - moved[0], origin[1] - moved[1]],
        }
    }

    pub fn apply(&self, point: [f32; 2]) -> [f32; 2] {
        let [x, y] = apply2(self.linear, point);
        [x + self.offset[0], y + self.offset[1]]
    }

    pub fn then_after(&self, inner: &Self) -> Self {
        Self {
            linear: mul2(self.linear, inner.linear),
            offset: self.apply(inner.offset),
        }
    }

    pub fn scaled(&self, by: f32) -> Self {
        Self {
            linear: self.linear,
            offset: self.offset.map(|value| value * by),
        }
    }

    pub fn moved(&self, by: [f32; 2]) -> Self {
        let [x, y] = apply2(self.linear, by);
        Self {
            linear: self.linear,
            offset: [self.offset[0] + by[0] - x, self.offset[1] + by[1] - y],
        }
    }

    pub fn inverse(&self) -> Option<Self> {
        let [a, b, c, d] = self.linear;
        let det = a * d - b * c;
        if det.abs() < 1e-8 {
            return None;
        }
        let linear = [d / det, -b / det, -c / det, a / det];
        let [x, y] = apply2(linear, self.offset);
        Some(Self {
            linear,
            offset: [-x, -y],
        })
    }

    pub fn bounds(&self, rect: GuiClipRect) -> GuiClipRect {
        let corners = [
            [rect.x, rect.y],
            [rect.x + rect.w, rect.y],
            [rect.x, rect.y + rect.h],
            [rect.x + rect.w, rect.y + rect.h],
        ]
        .map(|corner| self.apply(corner));
        let (mut low, mut high) = (corners[0], corners[0]);
        for [x, y] in corners {
            low = [low[0].min(x), low[1].min(y)];
            high = [high[0].max(x), high[1].max(y)];
        }
        GuiClipRect {
            x: low[0],
            y: low[1],
            w: high[0] - low[0],
            h: high[1] - low[1],
        }
    }
}

fn mul2(a: [f32; 4], b: [f32; 4]) -> [f32; 4] {
    [
        a[0] * b[0] + a[1] * b[2],
        a[0] * b[1] + a[1] * b[3],
        a[2] * b[0] + a[3] * b[2],
        a[2] * b[1] + a[3] * b[3],
    ]
}

fn apply2(m: [f32; 4], p: [f32; 2]) -> [f32; 2] {
    [m[0] * p[0] + m[1] * p[1], m[2] * p[0] + m[3] * p[1]]
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct GuiClipMask {
    pub rect: GuiClipRect,
    pub radii: [f32; 4],
    pub rotation: Option<GuiRotation>,
    pub transform: Option<GuiAffine>,
}

impl GuiClipMask {
    pub fn rounded(&self) -> bool {
        self.radii.iter().any(|radius| *radius > 0.0)
    }

    pub fn local(&self, point: [f32; 2]) -> [f32; 2] {
        let point = match self.transform.and_then(|transform| transform.inverse()) {
            Some(back) => back.apply(point),
            None => point,
        };
        match self.rotation {
            Some((degrees, origin)) => rotate_point(point, origin, -degrees.to_radians()),
            None => point,
        }
    }

    pub fn contains(&self, point: [f32; 2]) -> bool {
        let [x, y] = self.local(point);
        let rect = self.rect;
        if x < rect.x || y < rect.y || x > rect.x + rect.w || y > rect.y + rect.h {
            return false;
        }
        if !self.rounded() {
            return true;
        }
        let cap = (rect.w * 0.5).min(rect.h * 0.5).max(0.0);
        let [top_left, top_right, bottom_right, bottom_left] =
            self.radii.map(|r| r.max(0.0).min(cap));
        let (dx, dy) = (x - rect.x, y - rect.y);
        let radius = if dy < rect.h * 0.5 {
            if dx < rect.w * 0.5 {
                top_left
            } else {
                top_right
            }
        } else if dx < rect.w * 0.5 {
            bottom_left
        } else {
            bottom_right
        };
        if radius <= 0.0 {
            return true;
        }
        let cx = if dx < rect.w * 0.5 {
            radius
        } else {
            rect.w - radius
        };
        let cy = if dy < rect.h * 0.5 {
            radius
        } else {
            rect.h - radius
        };
        let in_corner =
            (dx < radius || dx > rect.w - radius) && (dy < radius || dy > rect.h - radius);
        !in_corner || (dx - cx).powi(2) + (dy - cy).powi(2) <= radius * radius
    }
}

pub fn rotate_point(point: [f32; 2], origin: [f32; 2], radians: f32) -> [f32; 2] {
    let (sin, cos) = radians.sin_cos();
    let offset = [point[0] - origin[0], point[1] - origin[1]];
    [
        origin[0] + offset[0] * cos - offset[1] * sin,
        origin[1] + offset[0] * sin + offset[1] * cos,
    ]
}

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct GuiClip {
    pub rect: Option<GuiClipRect>,
    pub mask: Option<GuiClipMask>,
}

impl GuiClip {
    pub fn intersect(
        self,
        rect: GuiClipRect,
        radii: [f32; 4],
        rotation: Option<GuiRotation>,
    ) -> Self {
        self.intersect_moved(rect, radii, rotation, None)
    }

    pub fn intersect_moved(
        self,
        rect: GuiClipRect,
        radii: [f32; 4],
        rotation: Option<GuiRotation>,
        transform: Option<GuiAffine>,
    ) -> Self {
        let rounded = radii.iter().any(|radius| *radius > 0.0);
        let turned = rotation.is_some_and(|(degrees, _)| degrees != 0.0);
        let scissor = match (turned, transform, self.rect) {
            (false, None, Some(outer)) => Some(outer.intersect(rect)),
            (false, None, None) => Some(rect),
            (false, Some(transform), outer) => {
                let bounds = transform.bounds(rect);
                Some(outer.map_or(bounds, |outer| outer.intersect(bounds)))
            }
            (true, _, outer) => outer,
        };
        if !turned && transform.is_none() && !rounded {
            return Self {
                rect: scissor,
                mask: self.mask,
            };
        }
        let inner = GuiClipMask {
            rect,
            radii,
            rotation: rotation.filter(|(degrees, _)| *degrees != 0.0),
            transform,
        };
        let mask = match self.mask {
            Some(outer)
                if !outer.rounded()
                    && !inner.rounded()
                    && outer.transform.is_none()
                    && inner.transform.is_none() =>
            {
                match (outer.rotation, inner.rotation) {
                    (Some((a, origin_a)), Some((b, origin_b))) if (a - b).abs() < 1e-4 => {
                        let carried = rotate_point(origin_b, origin_a, -a.to_radians());
                        let shift = [carried[0] - origin_b[0], carried[1] - origin_b[1]];
                        let moved = GuiClipRect {
                            x: rect.x + shift[0],
                            y: rect.y + shift[1],
                            w: rect.w,
                            h: rect.h,
                        };
                        GuiClipMask {
                            rect: outer.rect.intersect(moved),
                            radii: [0.0; 4],
                            rotation: outer.rotation,
                            transform: None,
                        }
                    }
                    _ => inner,
                }
            }
            _ => inner,
        };
        Self {
            rect: scissor,
            mask: Some(mask),
        }
    }

    pub fn contains(&self, point: [f32; 2]) -> bool {
        if let Some(rect) = self.rect
            && (point[0] < rect.x
                || point[1] < rect.y
                || point[0] > rect.x + rect.w
                || point[1] > rect.y + rect.h)
        {
            return false;
        }
        self.mask.is_none_or(|mask| mask.contains(point))
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct GuiLayoutRect {
    pub instance_id: InstanceId,
    pub class: ClassId,
    pub x: f32,
    pub y: f32,
    pub w: f32,
    pub h: f32,
    pub z_index: i32,
    pub rotation_degrees: f32,
    pub clips_descendants: bool,
    pub visible: bool,
    pub clip: GuiClip,
    pub opacity: f32,
    pub component: GuiObjectComponent,
    pub padding: [f32; 4],
    pub transform: Option<GuiAffine>,
}

impl GuiLayoutRect {
    pub fn shown(&self) -> bool {
        self.visible && self.w > 0.0 && self.h > 0.0
    }

    pub const fn rect(&self) -> GuiClipRect {
        GuiClipRect {
            x: self.x,
            y: self.y,
            w: self.w,
            h: self.h,
        }
    }

    pub fn text_rect(&self) -> [f32; 4] {
        let [left, top, right, bottom] = self.padding;
        [
            self.x + left,
            self.y + top,
            (self.w - left - right).max(0.0),
            (self.h - top - bottom).max(0.0),
        ]
    }
}

pub fn own_padding(arena: &InstanceArena, id: InstanceId, rect: GuiClipRect) -> [f32; 4] {
    let settings = collect_geometry_settings(arena, id, rect);
    [
        settings.padding_left,
        settings.padding_top,
        settings.padding_right,
        settings.padding_bottom,
    ]
}

pub fn resolve_gui_layout(
    arena: &InstanceArena,
    root_id: InstanceId,
    viewport: (u32, u32),
    gui_inset: (f32, f32, f32, f32),
) -> Vec<GuiLayoutRect> {
    match screen_canvas(arena, root_id, viewport, gui_inset) {
        Some((canvas, enabled)) => resolve_gui_layout_in_rect(arena, root_id, canvas, enabled),
        None => Vec::new(),
    }
}

pub fn resolve_gui_layout_screen(
    arena: &InstanceArena,
    root_id: InstanceId,
    viewport: (u32, u32),
    gui_inset: (f32, f32, f32, f32),
) -> std::sync::Arc<Vec<GuiLayoutRect>> {
    match screen_canvas(arena, root_id, viewport, gui_inset) {
        Some((canvas, enabled)) => resolve_gui_layout_shared(arena, root_id, canvas, enabled),
        None => std::sync::Arc::new(Vec::new()),
    }
}

pub fn warm_gui_layouts(
    arena: &InstanceArena,
    viewport: (u32, u32),
    gui_inset: (f32, f32, f32, f32),
) {
    let roots: Vec<InstanceId> = arena
        .component_ids(ComponentClass::Gui)
        .iter()
        .copied()
        .filter(|id| {
            arena
                .get(*id)
                .is_some_and(|node| node.class == ClassId::ScreenGui)
        })
        .collect();
    for root_id in roots {
        let Some((canvas, enabled)) = screen_canvas(arena, root_id, viewport, gui_inset) else {
            continue;
        };
        let (memo, revision) = arena.gui_layout_memo();
        cache::warm(memo, revision, root_id, canvas, enabled, || {
            resolve_gui_layout_uncached(arena, root_id, canvas, enabled)
        });
    }
}

pub fn screen_canvas(
    arena: &InstanceArena,
    root_id: InstanceId,
    viewport: (u32, u32),
    gui_inset: (f32, f32, f32, f32),
) -> Option<(GuiClipRect, bool)> {
    let root = arena.get(root_id)?;
    if root.class != ClassId::ScreenGui {
        return None;
    }
    let InstanceComponent::GuiLayer(layer) = &root.component else {
        return None;
    };
    let (left, top, right, bottom) = if layer.ignore_gui_inset {
        (0.0, 0.0, 0.0, 0.0)
    } else {
        gui_inset
    };
    Some((
        GuiClipRect {
            x: left,
            y: top,
            w: (viewport.0 as f32 - left - right).max(0.0),
            h: (viewport.1 as f32 - top - bottom).max(0.0),
        },
        layer.enabled,
    ))
}

pub fn resolve_gui_layout_in_rect(
    arena: &InstanceArena,
    root_id: InstanceId,
    canvas: GuiClipRect,
    enabled: bool,
) -> Vec<GuiLayoutRect> {
    resolve_gui_layout_shared(arena, root_id, canvas, enabled)
        .as_ref()
        .clone()
}

pub fn resolve_gui_layout_shared(
    arena: &InstanceArena,
    root_id: InstanceId,
    canvas: GuiClipRect,
    enabled: bool,
) -> std::sync::Arc<Vec<GuiLayoutRect>> {
    stats::note_request();
    let (memo, revision) = arena.gui_layout_memo();
    cache::cached(memo, revision, root_id, canvas, enabled, || {
        resolve_gui_layout_uncached(arena, root_id, canvas, enabled)
    })
}

pub fn resolve_gui_layout_rect(
    arena: &InstanceArena,
    root_id: InstanceId,
    canvas: GuiClipRect,
    enabled: bool,
    id: InstanceId,
) -> Option<GuiLayoutRect> {
    stats::note_request();
    let (memo, revision) = arena.gui_layout_memo();
    cache::cached_rect(memo, revision, root_id, canvas, enabled, id, || {
        resolve_gui_layout_uncached(arena, root_id, canvas, enabled)
    })
}

fn resolve_gui_layout_uncached(
    arena: &InstanceArena,
    root_id: InstanceId,
    canvas: GuiClipRect,
    enabled: bool,
) -> (Vec<GuiLayoutRect>, bool) {
    let result = resolve_gui_layout_with_guesses(arena, root_id, canvas, enabled, true);
    if result.1 {
        result
    } else {
        // Preserve the original bounded solve for cyclic layouts: guesses
        // must never make their result grow on every edit or scroll.
        resolve_gui_layout_with_guesses(arena, root_id, canvas, enabled, false)
    }
}

fn resolve_gui_layout_with_guesses(
    arena: &InstanceArena,
    root_id: InstanceId,
    canvas: GuiClipRect,
    enabled: bool,
    use_guesses: bool,
) -> (Vec<GuiLayoutRect>, bool) {
    let started = asterune_platform::time::Instant::now();
    let result =
        resolve_gui_layout_with_guesses_inner(arena, root_id, canvas, enabled, use_guesses);
    stats::note_time(started.elapsed());
    result
}

#[derive(Clone, Copy)]
struct LayoutBox {
    instance_id: InstanceId,
    parent: InstanceId,
    x: f32,
    y: f32,
    w: f32,
    h: f32,
    scale: f32,
    visible: bool,
    in_flow: bool,
    automatic_size: u8,
    grow: f32,
    position: [UDimValue; 2],
    rotation_degrees: f32,
    anchor_point: [f32; 2],
}

impl LayoutBox {
    fn rect(self) -> GuiClipRect {
        GuiClipRect {
            x: self.x,
            y: self.y,
            w: self.w,
            h: self.h,
        }
    }
}

fn measure_box_text(
    arena: &InstanceArena,
    item: LayoutBox,
    padding_left: f32,
    padding_right: f32,
) -> Option<[f32; 2]> {
    let InstanceComponent::GuiObject(component) = &arena.get(item.instance_id)?.component else {
        return None;
    };
    let text = component.text.as_ref()?;
    if text.text.is_empty() {
        return None;
    }
    let wrap_width = if text.text_wrapped {
        (item.w - padding_left - padding_right).max(0.0)
    } else {
        0.0
    };
    if item.scale == 1.0 {
        Some(text_metrics::measure_properties(text, wrap_width))
    } else {
        let mut scaled = text.clone();
        scaled.text_size *= item.scale;
        scaled.stroke_thickness *= item.scale;
        Some(text_metrics::measure_properties(&scaled, wrap_width))
    }
}

fn has_auto_sized(arena: &InstanceArena, parent_id: InstanceId) -> bool {
    for &child_id in arena.child_ids(parent_id) {
        let Some(child) = arena.get(child_id) else {
            continue;
        };
        match &child.component {
            InstanceComponent::GuiObject(component) => {
                if component.automatic_size != 0 || has_auto_sized(arena, child_id) {
                    return true;
                }
            }
            InstanceComponent::GuiLayer(_) => {}
            _ => {
                if has_auto_sized(arena, child_id) {
                    return true;
                }
            }
        }
    }
    false
}

fn resolve_gui_layout_with_guesses_inner(
    arena: &InstanceArena,
    root_id: InstanceId,
    canvas: GuiClipRect,
    enabled: bool,
    use_guesses: bool,
) -> (Vec<GuiLayoutRect>, bool) {
    if !matches!(
        arena.get(root_id).map(|node| &node.component),
        Some(InstanceComponent::GuiLayer(_))
    ) {
        return (Vec::new(), true);
    }
    let (memo, revision) = arena.gui_layout_memo();
    let previous = if use_guesses {
        cache::automatic_sizes(memo, revision, root_id, canvas, enabled)
    } else {
        None
    };
    if let Some((sizes, true)) = &previous {
        let (output, parents) = resolve_layout_pass(arena, root_id, canvas, enabled, sizes);
        return (order_layout(arena, root_id, &parents, output), true);
    }
    let mut overrides: FxHashMap<InstanceId, [f32; 2]> = FxHashMap::default();
    if !has_auto_sized(arena, root_id) {
        let (output, parents) = resolve_layout_pass(arena, root_id, canvas, enabled, &overrides);
        return (order_layout(arena, root_id, &parents, output), true);
    }
    let mut boxes = Vec::new();
    resolve_geometry_pass(arena, root_id, canvas, &overrides, &mut boxes);

    let mut base_sizes: FxHashMap<InstanceId, [f32; 2]> = FxHashMap::default();
    for item in &boxes {
        if item.automatic_size != 0 {
            base_sizes.insert(item.instance_id, [item.w, item.h]);
        }
    }

    if use_guesses {
        if let Some((previous, _)) = previous {
            let mut missing = false;
            for item in &boxes {
                if item.automatic_size != 0 {
                    if let Some(size) = previous.get(&item.instance_id) {
                        overrides.insert(item.instance_id, *size);
                    } else {
                        missing = true;
                    }
                }
            }
            if missing {
                let mut guesses = automatic_size_guesses(arena, &boxes);
                for (id, size) in overrides {
                    guesses.insert(id, size);
                }
                overrides = guesses;
            }
        } else {
            overrides = automatic_size_guesses(arena, &boxes);
        }
        resolve_geometry_pass(arena, root_id, canvas, &overrides, &mut boxes);
    }
    let mut settled = false;
    let mut children: FxHashMap<InstanceId, Vec<LayoutBox>> = FxHashMap::default();
    let mut next: FxHashMap<InstanceId, [f32; 2]> = FxHashMap::default();
    let mut text_cache: FxHashMap<(InstanceId, u32, u32), Option<[f32; 2]>> = FxHashMap::default();
    for _ in 0..32 {
        for list in children.values_mut() {
            list.clear();
        }
        for &child in boxes.iter().filter(|child| child.visible && child.in_flow) {
            children.entry(child.parent).or_default().push(child);
        }
        next.clear();
        for &item in boxes.iter().filter(|item| item.automatic_size != 0) {
            let settings = collect_geometry_settings(arena, item.instance_id, item.rect());
            let own = own_scale(&settings);
            let mut content = children
                .get(&item.instance_id)
                .map_or([0.0; 2], |inside| {
                    content_extent(arena, item, &settings, inside, &overrides)
                })
                .map(|extent| extent / own);
            let wrap_width = (item.w - settings.padding_left - settings.padding_right).max(0.0);
            let measured = *text_cache
                .entry((item.instance_id, wrap_width.to_bits(), item.scale.to_bits()))
                .or_insert_with(|| {
                    measure_box_text(arena, item, settings.padding_left, settings.padding_right)
                });
            if let Some(measured) = measured {
                content[0] = content[0]
                    .max(measured[0] + (settings.padding_left + settings.padding_right) / own);
                content[1] = content[1]
                    .max(measured[1] + (settings.padding_top + settings.padding_bottom) / own);
            }
            let base = base_sizes
                .get(&item.instance_id)
                .copied()
                .unwrap_or([item.w, item.h])
                .map(|drawn| drawn / own);
            let size = [
                if item.automatic_size & 1 != 0 {
                    base[0].max(content[0])
                } else {
                    base[0]
                },
                if item.automatic_size & 2 != 0 {
                    base[1].max(content[1])
                } else {
                    base[1]
                },
            ];
            next.insert(item.instance_id, size);
        }
        let stable = next.len() == overrides.len()
            && next.iter().all(|(id, size)| {
                overrides.get(id).is_some_and(|previous: &[f32; 2]| {
                    (previous[0] - size[0]).abs() < 0.01 && (previous[1] - size[1]).abs() < 0.01
                })
            });
        std::mem::swap(&mut overrides, &mut next);
        if stable {
            settled = true;
            break;
        }
        resolve_geometry_pass(arena, root_id, canvas, &overrides, &mut boxes);
    }

    let (output, parents) = resolve_layout_pass(arena, root_id, canvas, enabled, &overrides);
    (order_layout(arena, root_id, &parents, output), settled)
}

fn own_scale(settings: &GeometrySettings) -> f32 {
    if settings.scale > 1e-4 {
        settings.scale
    } else {
        1.0
    }
}

fn content_extent(
    arena: &InstanceArena,
    item: LayoutBox,
    settings: &GeometrySettings,
    children: &[LayoutBox],
    overrides: &FxHashMap<InstanceId, [f32; 2]>,
) -> [f32; 2] {
    let padding = [
        settings.padding_left + settings.padding_right,
        settings.padding_top + settings.padding_bottom,
    ];
    let placed = settings.grid.is_some()
        || settings.page.is_some()
        || settings.stack.is_some_and(|stack| stack.wrap);
    if placed {
        let mut extent = [0.0_f32; 2];
        for child in children {
            extent[0] = extent[0].max(child.x + child.w - item.x + settings.padding_right);
            extent[1] = extent[1].max(child.y + child.h - item.y + settings.padding_bottom);
        }
        return extent;
    }
    let inside = [0, 1].map(|axis| {
        if item.automatic_size & (1 << axis) != 0 {
            0.0
        } else {
            ([item.w, item.h][axis] - padding[axis]).max(0.0)
        }
    });
    let mut content = [0.0_f32; 2];
    if let Some(stack) = settings.stack {
        let main = usize::from(!stack.flow.is_horizontal());
        for (index, child) in children.iter().enumerate() {
            let size = own_size(arena, *child, inside, overrides);
            content[main] += size[main] + if index > 0 { stack.gap } else { 0.0 };
            content[1 - main] = content[1 - main].max(size[1 - main]);
        }
    } else {
        for child in children {
            let size = own_size(arena, *child, inside, overrides);
            for axis in 0..2 {
                content[axis] = content[axis].max(span_needed(
                    child.position[axis],
                    child.anchor_point[axis],
                    size[axis],
                ));
            }
        }
    }
    [content[0] + padding[0], content[1] + padding[1]]
}

fn span_needed(position: UDimValue, anchor: f32, length: f32) -> f32 {
    let (fraction, offset) = (position.scale, position.offset as f32);
    let mut needed = 0.0_f32;
    let after = offset + (1.0 - anchor) * length;
    if fraction < 1.0 {
        needed = needed.max(after / (1.0 - fraction));
    }
    if fraction > 0.0 {
        needed = needed.max((anchor * length - offset) / fraction);
    }
    needed.max(0.0)
}

fn own_size(
    arena: &InstanceArena,
    child: LayoutBox,
    inside: [f32; 2],
    overrides: &FxHashMap<InstanceId, [f32; 2]>,
) -> [f32; 2] {
    let drawn = [child.w, child.h];
    let Some(InstanceComponent::GuiObject(component)) =
        arena.get(child.instance_id).map(|node| &node.component)
    else {
        return drawn;
    };
    let settings = collect_geometry_settings(arena, child.instance_id, child.rect());
    let own = own_scale(&settings);
    let automatic = overrides.get(&child.instance_id);
    let mut size = [0.0_f32; 2];
    for axis in 0..2 {
        if component.automatic_size & (1 << axis) != 0 {
            size[axis] = automatic.map_or(drawn[axis], |given| {
                given[axis]
                    .max(settings.min_size[axis])
                    .min(settings.max_size[axis])
                    * own
            });
        } else {
            let mut length = (component.size[axis].offset as f32 * child.scale).round();
            if settings.aspect_ratio.is_some() {
                length += component.size[axis].scale * inside[axis];
            }
            size[axis] = length
                .max(settings.min_size[axis])
                .min(settings.max_size[axis])
                * own;
        }
    }
    if settings.aspect_ratio.is_some() {
        let mut rect = GuiClipRect {
            x: 0.0,
            y: 0.0,
            w: size[0] / own,
            h: size[1] / own,
        };
        let parent = GuiClipRect {
            x: 0.0,
            y: 0.0,
            w: inside[0],
            h: inside[1],
        };
        apply_aspect_ratio(settings.aspect_ratio, &mut rect, &parent);
        size = [rect.w * own, rect.h * own];
    }
    size
}

fn automatic_size_guesses(
    arena: &InstanceArena,
    output: &[LayoutBox],
) -> FxHashMap<InstanceId, [f32; 2]> {
    let mut children: FxHashMap<InstanceId, Vec<LayoutBox>> = FxHashMap::default();
    for &rect in output {
        if rect.visible && rect.in_flow {
            children.entry(rect.parent).or_default().push(rect);
        }
    }
    let mut sizes: FxHashMap<InstanceId, [f32; 2]> = FxHashMap::default();
    for &rect in output.iter().rev().filter(|rect| rect.automatic_size != 0) {
        let settings = collect_geometry_settings(arena, rect.instance_id, rect.rect());
        let mut size = [rect.w, rect.h];
        let measured_text =
            measure_box_text(arena, rect, settings.padding_left, settings.padding_right);
        for axis in 0..2 {
            if rect.automatic_size & (1 << axis) == 0 {
                continue;
            }
            let (start, end) = if axis == 0 {
                (settings.padding_left, settings.padding_right)
            } else {
                (settings.padding_top, settings.padding_bottom)
            };
            let children = children
                .get(&rect.instance_id)
                .map(Vec::as_slice)
                .unwrap_or(&[]);
            let mut extent: f32 = 0.0;
            if let Some(stack) = settings.stack.filter(|stack| !stack.wrap) {
                let main = usize::from(!stack.flow.is_horizontal());
                let can_sum = axis == main && children.iter().all(|child| child.grow == 0.0);
                for child in children {
                    let measured = sizes
                        .get(&child.instance_id)
                        .copied()
                        .unwrap_or([child.w, child.h])[axis];
                    if can_sum {
                        extent += measured
                    } else {
                        extent = extent.max(measured)
                    }
                }
                if can_sum {
                    extent += stack.gap * children.len().saturating_sub(1) as f32
                }
                extent += start + end;
            } else if settings.grid.is_none() && settings.page.is_none() {
                for child in children {
                    let simple = child.position[axis].scale == 0.0
                        && child.anchor_point[axis] == 0.0
                        && child.rotation_degrees == 0.0;
                    let measured = sizes
                        .get(&child.instance_id)
                        .copied()
                        .unwrap_or([child.w, child.h])[axis];
                    let edge = if simple {
                        start + child.position[axis].offset as f32 + measured
                    } else if axis == 0 {
                        child.x + child.w - rect.x
                    } else {
                        child.y + child.h - rect.y
                    };
                    extent = extent.max(edge + end);
                }
            }
            if let Some(measured) = measured_text {
                extent = extent.max(measured[axis] + start + end);
            }
            size[axis] = size[axis].max(extent);
        }
        sizes.insert(rect.instance_id, size);
    }
    sizes
}

fn order_layout(
    arena: &InstanceArena,
    root_id: InstanceId,
    parents: &[InstanceId],
    output: Vec<GuiLayoutRect>,
) -> Vec<GuiLayoutRect> {
    let ordered = order_within_parents(parents, output);
    let global = matches!(
        arena.get(root_id).map(|node| &node.component),
        Some(InstanceComponent::GuiLayer(layer)) if layer.z_index_behavior == 0
    );
    if global {
        let mut ordered = ordered;
        ordered.sort_by_key(|rect| (rect.z_index, text_queue(rect)));
        return ordered;
    }
    ordered
}

fn text_queue(rect: &GuiLayoutRect) -> u8 {
    u8::from(matches!(
        rect.component.kind,
        GuiObjectKind::TextLabel | GuiObjectKind::TextBox
    ))
}

fn order_within_parents(parents: &[InstanceId], output: Vec<GuiLayoutRect>) -> Vec<GuiLayoutRect> {
    let mut index_of: FxHashMap<InstanceId, usize> =
        FxHashMap::with_capacity_and_hasher(output.len(), Default::default());
    for (index, rect) in output.iter().enumerate() {
        index_of.insert(rect.instance_id, index);
    }
    let mut roots: Vec<usize> = Vec::new();
    let mut children: Vec<Vec<usize>> = vec![Vec::new(); output.len()];
    for (index, parent_id) in parents.iter().enumerate() {
        match index_of.get(parent_id) {
            Some(&parent) => children[parent].push(index),
            None => roots.push(index),
        }
    }
    let key = |index: &usize| {
        let rect = &output[*index];
        (rect.z_index, text_queue(rect), *index)
    };
    roots.sort_by_key(key);
    for bucket in &mut children {
        if bucket.len() > 1 {
            bucket.sort_by_key(key);
        }
    }

    let mut slots: Vec<Option<GuiLayoutRect>> = output.into_iter().map(Some).collect();
    let mut ordered = Vec::with_capacity(slots.len());
    let mut stack: Vec<usize> = roots.into_iter().rev().collect();
    while let Some(index) = stack.pop() {
        if let Some(rect) = slots[index].take() {
            ordered.push(rect);
        }
        for &child in children[index].iter().rev() {
            stack.push(child);
        }
    }
    ordered
}

fn resolve_geometry_pass(
    arena: &InstanceArena,
    root_id: InstanceId,
    canvas: GuiClipRect,
    overrides: &FxHashMap<InstanceId, [f32; 2]>,
    output: &mut Vec<LayoutBox>,
) {
    output.clear();
    walk_children_geometry(
        arena, root_id, root_id, canvas, None, 1.0, overrides, output,
    );
    stats::note_pass(output.len());
}

fn resolve_layout_pass(
    arena: &InstanceArena,
    root_id: InstanceId,
    canvas: GuiClipRect,
    enabled: bool,
    overrides: &FxHashMap<InstanceId, [f32; 2]>,
) -> (Vec<GuiLayoutRect>, Vec<InstanceId>) {
    let mut output = Vec::new();
    let mut parents = Vec::new();
    walk_children(
        arena,
        root_id,
        root_id,
        canvas,
        enabled,
        GuiClip::default(),
        None,
        None,
        1.0,
        1.0,
        overrides,
        &mut output,
        &mut parents,
    );
    stats::note_pass(output.len());
    (output, parents)
}

struct StackItem {
    child_idx: usize,
    main: f32,
    cross: f32,
    grow: f32,
    auto_cross: bool,
}

fn arrange_stack(
    arena: &InstanceArena,
    children: &[InstanceId],
    padded_parent: GuiClipRect,
    stack: StackLayout,
    overrides: &FxHashMap<InstanceId, [f32; 2]>,
) -> Vec<Option<GuiClipRect>> {
    let horizontal = stack.flow.is_horizontal();
    let (available_main, available_cross) = if horizontal {
        (padded_parent.w, padded_parent.h)
    } else {
        (padded_parent.h, padded_parent.w)
    };

    let mut items = Vec::with_capacity(children.len());
    for (child_idx, &child_id) in children.iter().enumerate() {
        let Some(node) = arena.get(child_id) else {
            continue;
        };
        let InstanceComponent::GuiObject(component) = &node.component else {
            continue;
        };
        if !component.visible || !component.layout.is_in_flow() {
            continue;
        }
        let mut rect = resolve_rect(
            padded_parent,
            component,
            None,
            overrides.get(&child_id).copied(),
        );
        let own = collect_geometry_settings(arena, child_id, rect);
        apply_size_constraints(&mut rect, own.min_size, own.max_size);
        apply_aspect_ratio(own.aspect_ratio, &mut rect, &padded_parent);
        items.push(StackItem {
            child_idx,
            main: if horizontal { rect.w } else { rect.h },
            cross: if horizontal { rect.h } else { rect.w },
            grow: component.grow.max(0.0),
            auto_cross: component.automatic_size & if horizontal { 2 } else { 1 } != 0,
        });
    }
    let mut placements = vec![None; children.len()];
    if items.is_empty() {
        return placements;
    }

    let place_line = |line: &[StackItem],
                      line_cross: f32,
                      cross_cursor: f32,
                      placements: &mut [Option<GuiClipRect>]| {
        let content: f32 = line.iter().map(|item| item.main).sum();
        let gaps = stack.gap * (line.len().saturating_sub(1)) as f32;
        let mut free = (available_main - content - gaps).max(0.0);

        let total_grow: f32 = line.iter().map(|item| item.grow).sum();
        let grow_scale = if total_grow > 0.0 && free > 0.0 {
            let scale = free / total_grow;
            free = 0.0;
            scale
        } else {
            0.0
        };

        let count = line.len() as f32;
        let (mut cursor, spacing) = match stack.justify {
            Justify::Start => (0.0, stack.gap),
            Justify::Center => (free * 0.5, stack.gap),
            Justify::End => (free, stack.gap),
            Justify::SpaceBetween if count > 1.0 => (0.0, stack.gap + free / (count - 1.0)),
            Justify::SpaceBetween => (0.0, stack.gap),
            Justify::SpaceAround => {
                let share = free / count;
                (share * 0.5, stack.gap + share)
            }
            Justify::SpaceEvenly => {
                let share = free / (count + 1.0);
                (share, stack.gap + share)
            }
        };

        let reversed = stack.flow.is_reversed();
        for step in 0..line.len() {
            let slot = if reversed {
                line.len() - 1 - step
            } else {
                step
            };
            let item = &line[slot];
            let main = item.main + item.grow * grow_scale;
            let cross = match stack.align {
                Align::Stretch if item.auto_cross => line_cross.max(item.cross),
                Align::Stretch => line_cross,
                _ => item.cross,
            };
            let cross_offset = cross_cursor
                + match stack.align {
                    Align::Start | Align::Stretch => 0.0,
                    Align::Center => (line_cross - cross) * 0.5,
                    Align::End => line_cross - cross,
                };
            let rect = if horizontal {
                GuiClipRect {
                    x: padded_parent.x + cursor,
                    y: padded_parent.y + cross_offset,
                    w: main,
                    h: cross,
                }
            } else {
                GuiClipRect {
                    x: padded_parent.x + cross_offset,
                    y: padded_parent.y + cursor,
                    w: cross,
                    h: main,
                }
            };
            placements[item.child_idx] = Some(rect);
            cursor += main + spacing;
        }
    };

    if !stack.wrap {
        place_line(&items, available_cross, 0.0, &mut placements);
        return placements;
    }

    let mut lines: Vec<Vec<StackItem>> = Vec::new();
    let mut line: Vec<StackItem> = Vec::new();
    let mut used = 0.0_f32;
    for item in items {
        let extra = if line.is_empty() {
            item.main
        } else {
            stack.gap + item.main
        };
        if !line.is_empty() && used + extra > available_main {
            lines.push(std::mem::take(&mut line));
            used = item.main;
        } else {
            used += extra;
        }
        line.push(item);
    }
    if !line.is_empty() {
        lines.push(line);
    }

    let single_line = lines.len() == 1;
    let mut cross_cursor = 0.0_f32;
    for line in &lines {
        let line_cross = if single_line {
            available_cross
        } else {
            line.iter()
                .fold(0.0_f32, |widest, item| widest.max(item.cross))
        };
        place_line(line, line_cross, cross_cursor, &mut placements);
        cross_cursor += line_cross + stack.line_gap;
    }
    placements
}

fn snap_to_pixels(rect: &mut GuiClipRect, enabled: bool) {
    if !enabled {
        return;
    }
    let right = (rect.x + rect.w).round();
    let bottom = (rect.y + rect.h).round();
    rect.x = rect.x.round();
    rect.y = rect.y.round();
    rect.w = (right - rect.x).max(0.0);
    rect.h = (bottom - rect.y).max(0.0);
}

pub fn scroll_canvas(rect: GuiClipRect, scrolling: &ScrollingProperties) -> GuiClipRect {
    let [canvas_w, canvas_h] = scrolling.canvas_extent([rect.w, rect.h]);
    let offset_x = scrolling.canvas_position[0].clamp(0.0, (canvas_w - rect.w).max(0.0));
    let offset_y = scrolling.canvas_position[1].clamp(0.0, (canvas_h - rect.h).max(0.0));
    GuiClipRect {
        x: rect.x - offset_x,
        y: rect.y - offset_y,
        w: canvas_w,
        h: canvas_h,
    }
}

fn layout_order_of(arena: &InstanceArena, id: InstanceId) -> i32 {
    arena.get(id).map_or(0, |node| match &node.component {
        InstanceComponent::GuiObject(gui) => gui.layout_order,
        _ => 0,
    })
}

fn ordered_children(
    arena: &InstanceArena,
    parent_id: InstanceId,
    reorder: bool,
) -> Option<Vec<InstanceId>> {
    if !reorder {
        return None;
    }
    let raw = arena.child_ids(parent_id);
    if raw.len() <= 1 {
        return None;
    }
    let mut prev = layout_order_of(arena, raw[0]);
    let mut sorted = true;
    for &id in &raw[1..] {
        let next = layout_order_of(arena, id);
        if next < prev {
            sorted = false;
            break;
        }
        prev = next;
    }
    if sorted {
        return None;
    }
    let mut ordered = raw.to_vec();
    ordered.sort_by_key(|&id| layout_order_of(arena, id));
    Some(ordered)
}

#[allow(clippy::too_many_arguments)]
fn walk_children_geometry(
    arena: &InstanceArena,
    parent_id: InstanceId,
    parent_gui_id: InstanceId,
    parent_rect: GuiClipRect,
    parent_rotation: Option<GuiRotation>,
    inherited_scale: f32,
    overrides: &FxHashMap<InstanceId, [f32; 2]>,
    output: &mut Vec<LayoutBox>,
) {
    let settings = collect_geometry_settings(arena, parent_id, parent_rect);
    let scale = inherited_scale * settings.scale;
    let padded_parent = GuiClipRect {
        x: parent_rect.x + settings.padding_left,
        y: parent_rect.y + settings.padding_top,
        w: (parent_rect.w - settings.padding_left - settings.padding_right).max(0.0),
        h: (parent_rect.h - settings.padding_top - settings.padding_bottom).max(0.0),
    };
    let reordered = ordered_children(
        arena,
        parent_id,
        settings.stack.is_some() || settings.grid.is_some() || settings.page.is_some(),
    );
    let children: &[InstanceId] = reordered
        .as_deref()
        .unwrap_or_else(|| arena.child_ids(parent_id));
    let stack_placements = settings
        .stack
        .map(|stack| arrange_stack(arena, children, padded_parent, stack, overrides));
    let mut direct_gui_index = 0usize;
    for (child_idx, &child_id) in children.iter().enumerate() {
        let Some(child) = arena.get(child_id) else {
            continue;
        };

        match &child.component {
            InstanceComponent::GuiObject(component) => {
                let mut position = component.position;
                let mut size = component.size;
                if scale != 1.0 {
                    for udim in size.iter_mut().chain(position.iter_mut()) {
                        udim.offset = (udim.offset as f32 * scale).round() as i32;
                    }
                }
                let in_flow = component.layout.is_in_flow();
                if component.visible && in_flow {
                    apply_direct_layout_parts(
                        &mut position,
                        &mut size,
                        direct_gui_index,
                        padded_parent,
                        settings.grid,
                        settings.page,
                    );
                    direct_gui_index += 1;
                }
                let mut rect = match stack_placements
                    .as_ref()
                    .filter(|_| component.visible)
                    .and_then(|placements| placements[child_idx])
                {
                    Some(placed) => match parent_rotation {
                        Some((degrees, origin)) => {
                            let centre = rotate_point(
                                [placed.x + placed.w * 0.5, placed.y + placed.h * 0.5],
                                origin,
                                degrees.to_radians(),
                            );
                            GuiClipRect {
                                x: centre[0] - placed.w * 0.5,
                                y: centre[1] - placed.h * 0.5,
                                ..placed
                            }
                        }
                        None => placed,
                    },
                    None => resolve_rect_with_box(
                        padded_parent,
                        component,
                        position,
                        size,
                        scale,
                        parent_rotation,
                        overrides.get(&child_id).copied(),
                    ),
                };
                let own = collect_geometry_settings(arena, child_id, rect);
                let given = rect;
                apply_size_constraints(&mut rect, own.min_size, own.max_size);
                apply_aspect_ratio(own.aspect_ratio, &mut rect, &padded_parent);
                keep_anchor(&mut rect, given, component.anchor_point);
                if own.scale != 1.0 {
                    let [anchor_x, anchor_y] = component.anchor_point;
                    let (w, h) = (rect.w * own.scale, rect.h * own.scale);
                    rect.x += (rect.w - w) * anchor_x;
                    rect.y += (rect.h - h) * anchor_y;
                    rect.w = w;
                    rect.h = h;
                }
                snap_to_pixels(
                    &mut rect,
                    parent_rotation.is_none() && component.rotation_degrees == 0.0,
                );
                let rotation_degrees =
                    parent_rotation.map_or(0.0, |rotation| rotation.0) + component.rotation_degrees;
                let child_rotation = (rotation_degrees != 0.0).then_some((
                    rotation_degrees,
                    [rect.x + rect.w * 0.5, rect.y + rect.h * 0.5],
                ));
                let child_canvas = match &component.scrolling {
                    Some(scrolling) => scroll_canvas(rect, scrolling),
                    None => rect,
                };
                output.push(LayoutBox {
                    instance_id: child_id,
                    parent: parent_gui_id,
                    x: rect.x,
                    y: rect.y,
                    w: rect.w,
                    h: rect.h,
                    scale,
                    visible: component.visible,
                    in_flow,
                    automatic_size: component.automatic_size,
                    grow: component.grow,
                    position,
                    rotation_degrees: component.rotation_degrees,
                    anchor_point: component.anchor_point,
                });
                walk_children_geometry(
                    arena,
                    child_id,
                    child_id,
                    child_canvas,
                    child_rotation,
                    scale,
                    overrides,
                    output,
                );
            }
            InstanceComponent::GuiLayer(_) => {}
            _ => {
                walk_children_geometry(
                    arena,
                    child_id,
                    parent_gui_id,
                    parent_rect,
                    parent_rotation,
                    scale,
                    overrides,
                    output,
                );
            }
        }
    }
}

#[allow(clippy::too_many_arguments)]
fn walk_children(
    arena: &InstanceArena,
    parent_id: InstanceId,
    parent_gui_id: InstanceId,
    parent_rect: GuiClipRect,
    parent_visible: bool,
    inherited_clip: GuiClip,
    parent_rotation: Option<GuiRotation>,
    parent_transform: Option<GuiAffine>,
    inherited_opacity: f32,
    inherited_scale: f32,
    overrides: &FxHashMap<InstanceId, [f32; 2]>,
    output: &mut Vec<GuiLayoutRect>,
    parents: &mut Vec<InstanceId>,
) {
    let settings = collect_geometry_settings(arena, parent_id, parent_rect);
    let scale = inherited_scale * settings.scale;
    let padded_parent = GuiClipRect {
        x: parent_rect.x + settings.padding_left,
        y: parent_rect.y + settings.padding_top,
        w: (parent_rect.w - settings.padding_left - settings.padding_right).max(0.0),
        h: (parent_rect.h - settings.padding_top - settings.padding_bottom).max(0.0),
    };
    let reordered = ordered_children(
        arena,
        parent_id,
        settings.stack.is_some() || settings.grid.is_some() || settings.page.is_some(),
    );
    let children: &[InstanceId] = reordered
        .as_deref()
        .unwrap_or_else(|| arena.child_ids(parent_id));
    let stack_placements = settings
        .stack
        .map(|stack| arrange_stack(arena, children, padded_parent, stack, overrides));
    let mut direct_gui_index = 0usize;
    for (child_idx, &child_id) in children.iter().enumerate() {
        let Some(child) = arena.get(child_id) else {
            continue;
        };

        match &child.component {
            InstanceComponent::GuiObject(component) => {
                let mut component = component.clone();
                if scale != 1.0 {
                    scale_offsets(&mut component, scale);
                }
                if component.visible && component.layout.is_in_flow() {
                    apply_direct_layout_parts(
                        &mut component.position,
                        &mut component.size,
                        direct_gui_index,
                        padded_parent,
                        settings.grid,
                        settings.page,
                    );
                    direct_gui_index += 1;
                }
                let mut rect = match stack_placements
                    .as_ref()
                    .filter(|_| component.visible)
                    .and_then(|placements| placements[child_idx])
                {
                    Some(placed) => match parent_rotation {
                        Some((degrees, origin)) => {
                            let centre = rotate_point(
                                [placed.x + placed.w * 0.5, placed.y + placed.h * 0.5],
                                origin,
                                degrees.to_radians(),
                            );
                            GuiClipRect {
                                x: centre[0] - placed.w * 0.5,
                                y: centre[1] - placed.h * 0.5,
                                ..placed
                            }
                        }
                        None => placed,
                    },
                    None => resolve_rect(
                        padded_parent,
                        &component,
                        parent_rotation,
                        overrides.get(&child_id).copied(),
                    ),
                };
                apply_self_components(arena, child_id, &mut rect, &padded_parent, &mut component);
                snap_to_pixels(
                    &mut rect,
                    parent_rotation.is_none() && component.rotation_degrees == 0.0,
                );
                let visible = parent_visible && component.visible;
                let opacity = inherited_opacity * component.opacity.clamp(0.0, 1.0);
                let rotation_degrees =
                    parent_rotation.map_or(0.0, |rotation| rotation.0) + component.rotation_degrees;

                let centre = [rect.x + rect.w * 0.5, rect.y + rect.h * 0.5];
                let child_rotation =
                    (rotation_degrees != 0.0).then_some((rotation_degrees, centre));
                let transform = match component.skew {
                    [0.0, 0.0] => parent_transform,
                    skew => {
                        let own = GuiAffine::skew(skew, rotation_degrees, centre);
                        Some(parent_transform.map_or(own, |outer| outer.then_after(&own)))
                    }
                };
                let clips = component.clips_descendants || component.scrolling.is_some();
                let child_clip = if clips {
                    inherited_clip.intersect_moved(
                        rect,
                        component.radii(),
                        child_rotation,
                        transform,
                    )
                } else {
                    inherited_clip
                };
                let child_canvas = match &component.scrolling {
                    Some(scrolling) => scroll_canvas(rect, scrolling),
                    None => rect,
                };
                parents.push(parent_gui_id);
                let padding = if component.text.is_some() {
                    own_padding(arena, child_id, rect)
                } else {
                    [0.0; 4]
                };
                output.push(GuiLayoutRect {
                    instance_id: child_id,
                    class: child.class,
                    x: rect.x,
                    y: rect.y,
                    w: rect.w,
                    h: rect.h,
                    z_index: component.z_index,
                    rotation_degrees,
                    clips_descendants: component.clips_descendants,
                    visible,
                    clip: inherited_clip,
                    opacity,
                    component,
                    padding,
                    transform,
                });
                walk_children(
                    arena,
                    child_id,
                    child_id,
                    child_canvas,
                    visible,
                    child_clip,
                    child_rotation,
                    transform,
                    opacity,
                    scale,
                    overrides,
                    output,
                    parents,
                );
            }
            InstanceComponent::GuiLayer(_) => {}
            _ => {
                walk_children(
                    arena,
                    child_id,
                    parent_gui_id,
                    parent_rect,
                    parent_visible,
                    inherited_clip,
                    parent_rotation,
                    parent_transform,
                    inherited_opacity,
                    scale,
                    overrides,
                    output,
                    parents,
                );
            }
        }
    }
}

#[derive(Clone, Copy, Debug)]
struct GeometrySettings {
    padding_left: f32,
    padding_right: f32,
    padding_top: f32,
    padding_bottom: f32,
    scale: f32,
    min_size: [f32; 2],
    max_size: [f32; 2],
    stack: Option<StackLayout>,
    grid: Option<GridLayout>,
    page: Option<i32>,
    aspect_ratio: Option<AspectRatioConstraint>,
}

impl Default for GeometrySettings {
    fn default() -> Self {
        Self {
            padding_left: 0.0,
            padding_right: 0.0,
            padding_top: 0.0,
            padding_bottom: 0.0,
            scale: 1.0,
            min_size: [0.0; 2],
            max_size: [f32::MAX; 2],
            stack: None,
            grid: None,
            page: None,
            aspect_ratio: None,
        }
    }
}

fn collect_geometry_settings(
    arena: &InstanceArena,
    parent_id: InstanceId,
    parent_rect: GuiClipRect,
) -> GeometrySettings {
    let mut settings = GeometrySettings::default();
    let Some(components) = arena.gui_components(parent_id) else {
        return settings;
    };
    for layout in components.iter() {
        match layout.kind {
            GuiLayoutKind::Layout if !layout.enabled => {}
            GuiLayoutKind::Layout if layout.flow == Flow::Grid => {
                settings.grid = Some(GridLayout {
                    cell_size: resolve_udim2(parent_rect, &layout.cell_size),
                    cell_padding: resolve_udim2(parent_rect, &layout.cell_padding),
                });
            }
            GuiLayoutKind::Layout if layout.flow == Flow::Pages => {
                settings.page = Some(layout.page.max(0));
            }
            GuiLayoutKind::Padding => {
                settings.padding_left = resolve_udim(parent_rect.w, layout.padding_left);
                settings.padding_right = resolve_udim(parent_rect.w, layout.padding_right);
                settings.padding_top = resolve_udim(parent_rect.h, layout.padding_top);
                settings.padding_bottom = resolve_udim(parent_rect.h, layout.padding_bottom);
            }
            GuiLayoutKind::Scale => settings.scale *= layout.scale.max(0.0),
            GuiLayoutKind::SizeConstraint => {
                settings.min_size = layout.min_size;
                settings.max_size = layout.max_size;
            }
            GuiLayoutKind::AspectRatioConstraint => {
                settings.aspect_ratio = Some(AspectRatioConstraint {
                    ratio: layout.aspect_ratio.max(0.001),
                    aspect_type: layout.aspect_type,
                    dominant_axis: layout.dominant_axis,
                });
            }
            GuiLayoutKind::Layout => {
                let along = if layout.flow.is_horizontal() {
                    parent_rect.w
                } else {
                    parent_rect.h
                };
                let across = if layout.flow.is_horizontal() {
                    parent_rect.h
                } else {
                    parent_rect.w
                };
                settings.stack = Some(StackLayout {
                    flow: layout.flow,
                    gap: resolve_udim(along, layout.gap).max(0.0),
                    line_gap: resolve_udim(across, layout.line_gap).max(0.0),
                    align: layout.align,
                    justify: layout.justify,
                    wrap: layout.wrap,
                });
            }
            _ => {}
        }
    }
    settings
}

#[derive(Clone, Debug)]
struct SelfLayoutSettings {
    scale: f32,
    min_size: [f32; 2],
    max_size: [f32; 2],
    aspect_ratio: Option<AspectRatioConstraint>,
    corner_radius: Option<f32>,
    stroke: Option<Stroke>,
    stroke_align: Option<StrokeAlign>,
    fill_gradient: Option<GradientPaint>,
    stroke_gradient: Option<GradientPaint>,
    shadows: Vec<ShadowCast>,
    backdrop: Option<BackdropBlur>,
    line: Option<std::sync::Arc<crate::gui::GuiLinePaint>>,
    effect: Option<crate::gui::GuiEffect>,
    text_size_range: Option<[u8; 2]>,
}

impl Default for SelfLayoutSettings {
    fn default() -> Self {
        Self {
            scale: 1.0,
            min_size: [0.0; 2],
            max_size: [f32::MAX; 2],
            aspect_ratio: None,
            corner_radius: None,
            stroke: None,
            stroke_align: None,
            fill_gradient: None,
            stroke_gradient: None,
            shadows: Vec::new(),
            backdrop: None,
            line: None,
            effect: None,
            text_size_range: None,
        }
    }
}

#[derive(Clone, Copy, Debug)]
struct StackLayout {
    flow: Flow,
    gap: f32,
    line_gap: f32,
    align: Align,
    justify: Justify,
    wrap: bool,
}

#[derive(Clone, Copy, Debug)]
struct AspectRatioConstraint {
    ratio: f32,
    aspect_type: u8,
    dominant_axis: u8,
}

#[derive(Clone, Copy, Debug)]
struct Stroke {
    thickness: f32,
    color: [f32; 3],
    transparency: f32,
    apply_mode: u8,
    dash: [f32; 2],
}

#[derive(Clone, Copy, Debug)]
struct GridLayout {
    cell_size: [f32; 2],
    cell_padding: [f32; 2],
}

fn gradient_paint(layout: &GuiLayoutComponent, parent_rect: GuiClipRect) -> GradientPaint {
    GradientPaint {
        style: layout.gradient_style,
        angle_degrees: layout.gradient_angle,
        center: layout.gradient_center,
        radius: layout.gradient_radius.max(1e-4),
        aspect: if layout.gradient_circular && parent_rect.h > 0.0 {
            parent_rect.w / parent_rect.h
        } else {
            1.0
        },
        stops: layout.gradient_stops.clone(),
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct GuiBoxModel {
    pub padding: [f32; 4],
    pub flow: Option<Flow>,
    pub gap: [f32; 2],
    pub line_gap: f32,
    pub wrap: bool,
}

impl GuiBoxModel {
    pub fn content(&self, rect: GuiClipRect) -> GuiClipRect {
        let [left, top, right, bottom] = self.padding;
        GuiClipRect {
            x: rect.x + left,
            y: rect.y + top,
            w: (rect.w - left - right).max(0.0),
            h: (rect.h - top - bottom).max(0.0),
        }
    }
}

pub fn gui_box_model(arena: &InstanceArena, id: InstanceId, rect: GuiClipRect) -> GuiBoxModel {
    let settings = collect_geometry_settings(arena, id, rect);
    let (flow, gap, line_gap, wrap) = match (settings.stack, settings.grid, settings.page) {
        (_, Some(grid), _) => (Some(Flow::Grid), grid.cell_padding, 0.0, true),
        (_, _, Some(_)) => (Some(Flow::Pages), [0.0; 2], 0.0, false),
        (Some(stack), _, _) => (Some(stack.flow), [stack.gap; 2], stack.line_gap, stack.wrap),
        _ => (None, [0.0; 2], 0.0, false),
    };
    GuiBoxModel {
        padding: [
            settings.padding_left,
            settings.padding_top,
            settings.padding_right,
            settings.padding_bottom,
        ],
        flow,
        gap,
        line_gap,
        wrap,
    }
}

fn collect_layout_settings(
    arena: &InstanceArena,
    parent_id: InstanceId,
    parent_rect: GuiClipRect,
) -> SelfLayoutSettings {
    let mut settings = SelfLayoutSettings::default();
    let Some(components) = arena.gui_components(parent_id) else {
        return settings;
    };
    for layout in components.iter() {
        match layout.kind {
            GuiLayoutKind::Scale => settings.scale *= layout.scale.max(0.0),
            GuiLayoutKind::SizeConstraint => {
                settings.min_size = layout.min_size;
                settings.max_size = layout.max_size;
            }
            GuiLayoutKind::TextSizeConstraint => {
                let min = layout.min_text_size.clamp(1, 100) as u8;
                let max = (layout.max_text_size.clamp(1, 100) as u8).max(min);
                settings.text_size_range = Some([min, max]);
            }
            GuiLayoutKind::AspectRatioConstraint => {
                settings.aspect_ratio = Some(AspectRatioConstraint {
                    ratio: layout.aspect_ratio.max(0.001),
                    aspect_type: layout.aspect_type,
                    dominant_axis: layout.dominant_axis,
                });
            }
            GuiLayoutKind::Corner => {
                let smaller = parent_rect.w.min(parent_rect.h).max(0.0);
                let radius = resolve_udim(smaller, layout.corner_radius);
                settings.corner_radius = Some(radius.clamp(0.0, smaller * 0.5));
            }
            GuiLayoutKind::Stroke if layout.enabled => {
                settings.stroke = Some(Stroke {
                    thickness: layout.stroke_thickness.max(0.0),
                    color: layout.stroke_color,
                    transparency: layout.stroke_transparency.clamp(0.0, 1.0),
                    apply_mode: layout.apply_stroke_mode,
                    dash: layout.stroke_dash,
                });
                settings.stroke_align = Some(layout.stroke_align);
                if !layout.gradient_stops.is_empty() {
                    settings.stroke_gradient = Some(gradient_paint(layout, parent_rect));
                }
            }
            GuiLayoutKind::Stroke => {}
            GuiLayoutKind::Outline if layout.enabled && layout.stroke_thickness > 0.0 => {
                settings.shadows.push(crate::gui::ShadowCast {
                    color: layout.stroke_color,
                    opacity: 1.0 - layout.stroke_transparency.clamp(0.0, 1.0),
                    blur: 0.0,
                    spread: layout.stroke_thickness,
                    offset: [0.0, 0.0],
                    inset: false,
                });
            }
            GuiLayoutKind::Outline => {}
            GuiLayoutKind::Gradient if layout.enabled && !layout.gradient_stops.is_empty() => {
                let paint = gradient_paint(layout, parent_rect);
                if layout.gradient_target.paints_fill() {
                    settings.fill_gradient = Some(paint.clone());
                }
                if layout.gradient_target.paints_stroke() {
                    settings.stroke_gradient = Some(paint);
                }
            }
            GuiLayoutKind::Gradient => {}
            GuiLayoutKind::Shadow | GuiLayoutKind::InnerShadow
                if layout.enabled && layout.shadow.opacity > 0.0 =>
            {
                let mut cast = layout.shadow;
                cast.inset = layout.kind == GuiLayoutKind::InnerShadow;
                settings.shadows.push(cast);
            }
            GuiLayoutKind::Shadow | GuiLayoutKind::InnerShadow => {}
            GuiLayoutKind::Backdrop if layout.enabled && layout.backdrop.blur > 0.0 => {
                settings.backdrop = Some(layout.backdrop);
            }
            GuiLayoutKind::Line if layout.enabled && layout.line_points.len() >= 2 => {
                settings.line = Some(std::sync::Arc::new(line_paint(layout)));
            }
            GuiLayoutKind::Effect if layout.enabled && layout.effect.shader.is_some() => {
                settings.effect = Some(layout.effect);
            }
            GuiLayoutKind::Backdrop
            | GuiLayoutKind::Layout
            | GuiLayoutKind::Padding
            | GuiLayoutKind::Line
            | GuiLayoutKind::Effect => {}
        }
    }
    settings
}

fn apply_aspect_ratio(
    aspect: Option<AspectRatioConstraint>,
    rect: &mut GuiClipRect,
    parent: &GuiClipRect,
) {
    let Some(aspect) = aspect else {
        return;
    };
    let (width, height) = if aspect.aspect_type == 1 {
        if aspect.dominant_axis == 0 {
            (parent.w, parent.w / aspect.ratio)
        } else {
            (parent.h * aspect.ratio, parent.h)
        }
    } else {
        let width = rect.w.min(rect.h * aspect.ratio);
        (width, width / aspect.ratio)
    };
    rect.w = width.max(0.0);
    rect.h = height.max(0.0);
}

fn keep_anchor(rect: &mut GuiClipRect, given: GuiClipRect, anchor: [f32; 2]) {
    rect.x += (given.w - rect.w) * anchor[0];
    rect.y += (given.h - rect.h) * anchor[1];
}

fn apply_self_components(
    arena: &InstanceArena,
    id: InstanceId,
    rect: &mut GuiClipRect,
    parent: &GuiClipRect,
    component: &mut GuiObjectComponent,
) {
    let own = collect_layout_settings(arena, id, *rect);
    let given = *rect;
    apply_size_constraints(rect, own.min_size, own.max_size);
    apply_aspect_ratio(own.aspect_ratio, rect, parent);
    keep_anchor(rect, given, component.anchor_point);
    if own.scale != 1.0 {
        let [anchor_x, anchor_y] = component.anchor_point;
        let (w, h) = (rect.w * own.scale, rect.h * own.scale);
        rect.x += (rect.w - w) * anchor_x;
        rect.y += (rect.h - h) * anchor_y;
        rect.w = w;
        rect.h = h;
    }
    if let Some(radius) = own.corner_radius {
        component.corner_radius = radius;
    }
    if let Some(range) = own.text_size_range
        && let Some(text) = component.text.as_mut()
    {
        text.scaled_size_range = range;
    }
    let text_stroke = own
        .stroke
        .filter(|stroke| stroke.apply_mode == 0 && component.text.is_some());
    if let (Some(stroke), Some(text)) = (text_stroke, component.text.as_mut()) {
        text.text_stroke_color = stroke.color;
        text.text_stroke_transparency = stroke.transparency;
        text.stroke_thickness = stroke.thickness.max(0.0);
    } else if let Some(stroke) = own.stroke {
        component.border_size_pixel = stroke.thickness.round() as i32;
        component.border_color = stroke.color;
        component.border_mode = if stroke.apply_mode == 1 { 2 } else { 0 };
        if stroke.transparency >= 1.0 {
            component.border_size_pixel = 0;
        }
    }
    if own.fill_gradient.is_some()
        || (own.stroke_gradient.is_some() && text_stroke.is_none())
        || (own.stroke.is_some() && text_stroke.is_none())
        || (own.stroke_align.is_some() && text_stroke.is_none())
        || !own.shadows.is_empty()
        || own.backdrop.is_some()
        || own.line.is_some()
        || own.effect.is_some()
    {
        component.decor = Some(Box::new(GuiDecor {
            fill_gradient: own.fill_gradient,
            stroke_gradient: own.stroke_gradient.filter(|_| text_stroke.is_none()),
            stroke_align: own.stroke_align.unwrap_or_default(),
            stroke_opacity: own
                .stroke
                .map_or(1.0, |stroke| (1.0 - stroke.transparency).clamp(0.0, 1.0)),
            stroke_dash: own
                .stroke
                .filter(|stroke| stroke.dash[0] > 0.0)
                .map_or([0.0; 2], |stroke| [stroke.dash[0], stroke.dash[1].max(0.0)]),
            shadows: own.shadows,
            backdrop: own.backdrop,
            line: own.line,
            effect: own.effect,
        }));
    }
}

fn line_paint(layout: &GuiLayoutComponent) -> crate::gui::GuiLinePaint {
    let opacity = |transparency: f32| (1.0 - transparency).clamp(0.0, 1.0);
    crate::gui::GuiLinePaint {
        points: layout.line_points.clone(),
        curved: layout.line_curved,
        closed: layout.line_closed,
        thickness: layout.stroke_thickness.max(0.0),
        color: layout.stroke_color,
        opacity: opacity(layout.stroke_transparency),
        stops: layout.gradient_stops.clone(),
        dash: if layout.stroke_dash[0] > 0.0 {
            [layout.stroke_dash[0], layout.stroke_dash[1].max(0.0)]
        } else {
            [0.0; 2]
        },
        glow: layout.glow.max(0.0),
        glow_opacity: opacity(layout.glow_transparency),
        fill: layout.fill_color,
        fill_opacity: if layout.line_closed {
            opacity(layout.fill_transparency)
        } else {
            0.0
        },
    }
}

fn apply_direct_layout_parts(
    position: &mut [UDimValue; 2],
    size: &mut [UDimValue; 2],
    index: usize,
    parent_rect: GuiClipRect,
    grid: Option<GridLayout>,
    page: Option<i32>,
) {
    let zero = UDimValue {
        scale: 0.0,
        offset: 0,
    };
    if let Some(grid) = grid {
        let cell_w = grid.cell_size[0].max(1.0);
        let cell_h = grid.cell_size[1].max(1.0);
        let step_w = (cell_w + grid.cell_padding[0]).max(1.0);
        let columns = ((parent_rect.w + grid.cell_padding[0]) / step_w)
            .floor()
            .max(1.0) as usize;
        let col = index % columns;
        let row = index / columns;
        *position = [
            UDimValue {
                scale: 0.0,
                offset: (col as f32 * step_w).round() as i32,
            },
            UDimValue {
                scale: 0.0,
                offset: (row as f32 * (cell_h + grid.cell_padding[1])).round() as i32,
            },
        ];
        *size = [
            UDimValue {
                scale: 0.0,
                offset: cell_w.round() as i32,
            },
            UDimValue {
                scale: 0.0,
                offset: cell_h.round() as i32,
            },
        ];
    } else if let Some(page) = page {
        *position = [
            UDimValue {
                scale: index as f32 - page as f32,
                offset: 0,
            },
            zero,
        ];
        *size = [
            UDimValue {
                scale: 1.0,
                offset: 0,
            },
            UDimValue {
                scale: 1.0,
                offset: 0,
            },
        ];
    }
}

fn scale_offsets(component: &mut GuiObjectComponent, scale: f32) {
    for udim in component
        .size
        .iter_mut()
        .chain(component.position.iter_mut())
    {
        udim.offset = (udim.offset as f32 * scale).round() as i32;
    }
    if let Some(text) = component.text.as_mut() {
        text.text_size *= scale;
        text.stroke_thickness *= scale;
    }
}
