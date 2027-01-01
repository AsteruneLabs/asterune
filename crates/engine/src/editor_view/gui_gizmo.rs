use asterune_game_core::gui::{Flow, GuiBoxModel, GuiClipRect};
use asterune_game_core::instance::InstanceId;
use asterune_game_core::reflection::UDimValue;

pub const HANDLE_REACH: f32 = 6.0;
pub const SNAP_REACH: f32 = 6.0;

pub fn turned(vector: [f32; 2], degrees: f32) -> [f32; 2] {
    if degrees == 0.0 {
        return vector;
    }
    let (sin, cos) = degrees.to_radians().sin_cos();
    [
        vector[0] * cos - vector[1] * sin,
        vector[0] * sin + vector[1] * cos,
    ]
}

pub fn centre(rect: GuiClipRect) -> [f32; 2] {
    [rect.x + rect.w * 0.5, rect.y + rect.h * 0.5]
}

pub fn drawn_point(rect: GuiClipRect, degrees: f32, point: [f32; 2]) -> [f32; 2] {
    let at = centre(rect);
    let turned = turned([point[0] - at[0], point[1] - at[1]], degrees);
    [at[0] + turned[0], at[1] + turned[1]]
}

pub fn own_point(rect: GuiClipRect, degrees: f32, point: [f32; 2]) -> [f32; 2] {
    drawn_point(rect, -degrees, point)
}

pub fn bounds(rect: GuiClipRect, degrees: f32) -> GuiClipRect {
    if degrees == 0.0 {
        return rect;
    }
    let corners = [
        [rect.x, rect.y],
        [rect.x + rect.w, rect.y],
        [rect.x, rect.y + rect.h],
        [rect.x + rect.w, rect.y + rect.h],
    ]
    .map(|corner| drawn_point(rect, degrees, corner));
    let (mut low, mut high) = ([f32::INFINITY; 2], [f32::NEG_INFINITY; 2]);
    for corner in corners {
        for axis in 0..2 {
            low[axis] = low[axis].min(corner[axis]);
            high[axis] = high[axis].max(corner[axis]);
        }
    }
    GuiClipRect {
        x: low[0],
        y: low[1],
        w: high[0] - low[0],
        h: high[1] - low[1],
    }
}

#[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
pub enum GuiHandle {
    Move,
    Top,
    Bottom,
    Left,
    Right,
    TopLeft,
    TopRight,
    BottomLeft,
    BottomRight,
    PadLeft,
    PadTop,
    PadRight,
    PadBottom,
    Gap,
    RowGap,
}

impl GuiHandle {
    pub const RESIZE: [GuiHandle; 8] = [
        GuiHandle::TopLeft,
        GuiHandle::Top,
        GuiHandle::TopRight,
        GuiHandle::Right,
        GuiHandle::BottomRight,
        GuiHandle::Bottom,
        GuiHandle::BottomLeft,
        GuiHandle::Left,
    ];
    pub const PADDING: [GuiHandle; 4] = [
        GuiHandle::PadLeft,
        GuiHandle::PadTop,
        GuiHandle::PadRight,
        GuiHandle::PadBottom,
    ];

    pub fn name(self) -> &'static str {
        match self {
            Self::Move => "Move",
            Self::Top => "Top",
            Self::Bottom => "Bottom",
            Self::Left => "Left",
            Self::Right => "Right",
            Self::TopLeft => "TopLeft",
            Self::TopRight => "TopRight",
            Self::BottomLeft => "BottomLeft",
            Self::BottomRight => "BottomRight",
            Self::PadLeft => "PadLeft",
            Self::PadTop => "PadTop",
            Self::PadRight => "PadRight",
            Self::PadBottom => "PadBottom",
            Self::Gap => "Gap",
            Self::RowGap => "RowGap",
        }
    }

    pub fn parse(name: &str) -> Option<Self> {
        [
            Self::Move,
            Self::Top,
            Self::Bottom,
            Self::Left,
            Self::Right,
            Self::TopLeft,
            Self::TopRight,
            Self::BottomLeft,
            Self::BottomRight,
            Self::PadLeft,
            Self::PadTop,
            Self::PadRight,
            Self::PadBottom,
            Self::Gap,
            Self::RowGap,
        ]
        .into_iter()
        .find(|handle| handle.name() == name)
    }

    fn edges(self) -> [i8; 2] {
        match self {
            Self::Top => [0, -1],
            Self::Bottom => [0, 1],
            Self::Left => [-1, 0],
            Self::Right => [1, 0],
            Self::TopLeft => [-1, -1],
            Self::TopRight => [1, -1],
            Self::BottomLeft => [-1, 1],
            Self::BottomRight => [1, 1],
            _ => [0, 0],
        }
    }

    fn is_resize(self) -> bool {
        self.edges() != [0, 0]
    }

    fn is_corner(self) -> bool {
        let [x, y] = self.edges();
        x != 0 && y != 0
    }

    pub fn resize_point(self, rect: GuiClipRect) -> [f32; 2] {
        let [x, y] = self.edges();
        let along = |side: i8, start: f32, length: f32| match side {
            -1 => start,
            1 => start + length,
            _ => start + length * 0.5,
        };
        [along(x, rect.x, rect.w), along(y, rect.y, rect.h)]
    }

    pub fn cursor_turned(self, degrees: f32) -> &'static str {
        let base = match self.cursor() {
            "EwResize" => 0.0,
            "NwseResize" => 45.0,
            "NsResize" => 90.0,
            "NeswResize" => 135.0,
            other => return other,
        };
        let step = ((base + degrees).rem_euclid(180.0) / 45.0).round() as i32 % 4;
        ["EwResize", "NwseResize", "NsResize", "NeswResize"][step as usize]
    }

    pub fn cursor(self) -> &'static str {
        match self {
            Self::Move => "Move",
            Self::Left | Self::Right | Self::PadLeft | Self::PadRight | Self::Gap => "EwResize",
            Self::Top | Self::Bottom | Self::PadTop | Self::PadBottom | Self::RowGap => "NsResize",
            Self::TopLeft | Self::BottomRight => "NwseResize",
            Self::TopRight | Self::BottomLeft => "NeswResize",
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct GuiElement {
    pub id: InstanceId,
    pub rect: GuiClipRect,
    pub position: [UDimValue; 2],
    pub size: [UDimValue; 2],
    pub anchor: [f32; 2],
    pub parent: GuiClipRect,
    pub placed: bool,
    pub layout_order: i32,
    pub scale: f32,
    pub own_scale: f32,
    pub rotation: f32,
    pub parent_rotation: f32,
}

impl GuiElement {
    pub fn bounds(&self) -> GuiClipRect {
        bounds(self.rect, self.rotation)
    }

    pub fn drawn(&self, point: [f32; 2]) -> [f32; 2] {
        drawn_point(self.rect, self.rotation, point)
    }

    fn pixels(&self, value: UDimValue, extent: f32) -> f32 {
        value.scale * extent + value.offset as f32 * self.scale
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct GuiBox {
    pub id: InstanceId,
    pub rect: GuiClipRect,
    pub model: GuiBoxModel,
    pub padding: Option<[UDimValue; 4]>,
    pub gap: Option<UDimValue>,
    pub cell_padding: Option<[UDimValue; 2]>,
    pub children: Vec<(InstanceId, GuiClipRect, i32)>,
    pub rotation: f32,
    pub pivot: [f32; 2],
}

impl GuiBox {
    pub fn content(&self) -> GuiClipRect {
        self.model.content(self.rect)
    }

    pub fn drawn(&self, point: [f32; 2]) -> [f32; 2] {
        let turned = turned(
            [point[0] - self.pivot[0], point[1] - self.pivot[1]],
            self.rotation,
        );
        [self.pivot[0] + turned[0], self.pivot[1] + turned[1]]
    }

    pub fn own(&self, point: [f32; 2]) -> [f32; 2] {
        let turned = turned(
            [point[0] - self.pivot[0], point[1] - self.pivot[1]],
            -self.rotation,
        );
        [self.pivot[0] + turned[0], self.pivot[1] + turned[1]]
    }

    fn drawn_line(&self, line: GuideLine) -> GuideLine {
        let from = self.drawn([line[0], line[1]]);
        let to = self.drawn([line[2], line[3]]);
        [from[0], from[1], to[0], to[1]]
    }

    pub fn gaps(&self) -> Vec<(GuiHandle, GuiClipRect)> {
        let Some(flow) = self.model.flow else {
            return Vec::new();
        };
        let horizontal = matches!(flow, Flow::Row | Flow::RowReverse | Flow::Grid);
        let mut gaps = Vec::new();
        for pair in self.children.windows(2) {
            let (a, b) = (pair[0].1, pair[1].1);
            if horizontal {
                let (first, second) = if a.x <= b.x { (a, b) } else { (b, a) };
                let from = first.x + first.w;
                let to = second.x;
                let same_line = (a.y - b.y).abs() < 0.5 * a.h.max(b.h).max(1.0);
                if to > from && same_line {
                    let top = first.y.min(second.y);
                    let bottom = (first.y + first.h).max(second.y + second.h);
                    gaps.push((
                        GuiHandle::Gap,
                        GuiClipRect {
                            x: from,
                            y: top,
                            w: to - from,
                            h: bottom - top,
                        },
                    ));
                } else if flow == Flow::Grid && b.y > a.y + a.h - 0.5 {
                    let content = self.content();
                    let from = a.y + a.h;
                    if b.y > from {
                        gaps.push((
                            GuiHandle::RowGap,
                            GuiClipRect {
                                x: content.x,
                                y: from,
                                w: content.w,
                                h: b.y - from,
                            },
                        ));
                    }
                }
            } else {
                let (first, second) = if a.y <= b.y { (a, b) } else { (b, a) };
                let from = first.y + first.h;
                let to = second.y;
                if to > from {
                    let left = first.x.min(second.x);
                    let right = (first.x + first.w).max(second.x + second.w);
                    gaps.push((
                        GuiHandle::Gap,
                        GuiClipRect {
                            x: left,
                            y: from,
                            w: right - left,
                            h: to - from,
                        },
                    ));
                }
            }
        }
        let mut seen_rows: Vec<f32> = Vec::new();
        gaps.retain(|(handle, rect)| {
            if *handle != GuiHandle::RowGap {
                return true;
            }
            if seen_rows.iter().any(|y| (y - rect.y).abs() < 0.5) {
                return false;
            }
            seen_rows.push(rect.y);
            true
        });
        gaps
    }

    pub fn insertion(
        &self,
        pointer: [f32; 2],
        moving: Option<InstanceId>,
    ) -> Option<(usize, GuideLine)> {
        let flow = self.model.flow?;
        let pointer = self.own(pointer);
        let others: Vec<&(InstanceId, GuiClipRect, i32)> = self
            .children
            .iter()
            .filter(|(id, _, _)| Some(*id) != moving)
            .collect();
        let horizontal = matches!(flow, Flow::Row | Flow::RowReverse);
        let reversed = matches!(flow, Flow::RowReverse | Flow::ColumnReverse);
        let before = |rect: &GuiClipRect| -> bool {
            let centre = [rect.x + rect.w * 0.5, rect.y + rect.h * 0.5];
            match flow {
                Flow::Grid => {
                    let row_above = pointer[1] > rect.y + rect.h;
                    let same_row = pointer[1] >= rect.y && pointer[1] <= rect.y + rect.h;
                    row_above || (same_row && pointer[0] > centre[0])
                }
                _ if horizontal => (pointer[0] > centre[0]) != reversed,
                _ => (pointer[1] > centre[1]) != reversed,
            }
        };
        let index = others.iter().filter(|(_, rect, _)| before(rect)).count();
        let content = self.content();
        let line = |rect: &GuiClipRect, after: bool| -> GuideLine {
            if horizontal || flow == Flow::Grid {
                let x = if after != reversed {
                    rect.x + rect.w + 2.0
                } else {
                    rect.x - 2.0
                };
                [x, rect.y, x, rect.y + rect.h]
            } else {
                let y = if after != reversed {
                    rect.y + rect.h + 2.0
                } else {
                    rect.y - 2.0
                };
                [rect.x, y, rect.x + rect.w, y]
            }
        };
        let at = match (others.get(index), others.last()) {
            (Some((_, rect, _)), _) => line(rect, false),
            (None, Some((_, rect, _))) => line(rect, true),
            (None, None) => [content.x, content.y, content.x + content.w, content.y],
        };
        Some((index, self.drawn_line(at)))
    }

    pub fn orders_with_new_at(&self, index: usize) -> (Vec<(InstanceId, i32)>, i32) {
        let mut changed = Vec::new();
        for (place, (id, _, order)) in self.children.iter().enumerate() {
            let wanted = if place < index { place } else { place + 1 } as i32 + 1;
            if *order != wanted {
                changed.push((*id, wanted));
            }
        }
        (changed, index.min(self.children.len()) as i32 + 1)
    }

    pub fn padding_point(&self, handle: GuiHandle) -> Option<[f32; 2]> {
        let content = self.content();
        Some(match handle {
            GuiHandle::PadLeft => [content.x, content.y + content.h * 0.5],
            GuiHandle::PadRight => [content.x + content.w, content.y + content.h * 0.5],
            GuiHandle::PadTop => [content.x + content.w * 0.5, content.y],
            GuiHandle::PadBottom => [content.x + content.w * 0.5, content.y + content.h],
            _ => return None,
        })
    }
}

#[derive(Clone, Debug, PartialEq)]
pub enum GuiWrite {
    UDim2(&'static str, [UDimValue; 2]),
    UDim(&'static str, UDimValue),
    Int(&'static str, i32),
}

#[derive(Clone, Debug, PartialEq)]
pub struct GuiEdit {
    pub id: InstanceId,
    pub write: GuiWrite,
}

pub type GuideLine = [f32; 4];

#[derive(Clone, Debug, Default, PartialEq)]
pub struct GuiDragOutcome {
    pub edits: Vec<GuiEdit>,
    pub guides: Vec<GuideLine>,
    pub insert: Option<GuideLine>,
    pub readout: Option<GuiReadout>,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum GuiReadout {
    Position(f32, f32),
    Size(f32, f32),
    Padding(Option<usize>, f32),
    Gap(f32),
    Order(usize, usize),
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct SnapLines {
    pub x: Vec<(f32, f32, f32)>,
    pub y: Vec<(f32, f32, f32)>,
    pub grid: Option<(f32, [f32; 2])>,
}

impl SnapLines {
    pub fn add_box(&mut self, rect: GuiClipRect) {
        let (top, bottom) = (rect.y, rect.y + rect.h);
        let (left, right) = (rect.x, rect.x + rect.w);
        for x in [left, rect.x + rect.w * 0.5, right] {
            self.x.push((x, top, bottom));
        }
        for y in [top, rect.y + rect.h * 0.5, bottom] {
            self.y.push((y, left, right));
        }
    }
}

#[derive(Clone, Debug)]
pub struct GuiDrag {
    pub handle: GuiHandle,
    pub items: Vec<GuiElement>,
    pub owner: Option<GuiBox>,
    pub start: [f32; 2],
    pub snaps: SnapLines,
}

impl GuiDrag {
    pub fn cursor(&self) -> &'static str {
        let rotation = match self.handle {
            handle if handle.is_resize() => self.items.first().map_or(0.0, |item| item.rotation),
            GuiHandle::Move => 0.0,
            _ => self.owner.as_ref().map_or(0.0, |owner| owner.rotation),
        };
        self.handle.cursor_turned(rotation)
    }
}

fn pixels(value: f32) -> i32 {
    value.round().clamp(i32::MIN as f32, i32::MAX as f32) as i32
}

fn shifted_scaled(value: UDimValue, delta: f32, extent: f32, scale: f32) -> UDimValue {
    let delta = if value.offset == 0 && value.scale != 0.0 && extent > 0.0 {
        delta
    } else {
        delta / if scale > 1e-4 { scale } else { 1.0 }
    };
    shifted(value, delta, extent)
}

fn shifted(value: UDimValue, delta: f32, extent: f32) -> UDimValue {
    if value.offset == 0 && value.scale != 0.0 && extent > 0.0 {
        let scale = value.scale + delta / extent;
        UDimValue {
            scale: (scale * 10_000.0).round() / 10_000.0,
            offset: 0,
        }
    } else {
        UDimValue {
            scale: value.scale,
            offset: value.offset.saturating_add(pixels(delta)),
        }
    }
}

fn resolved(value: UDimValue, extent: f32) -> f32 {
    value.scale * extent + value.offset as f32
}

fn set_to(value: UDimValue, target: f32, extent: f32) -> UDimValue {
    shifted(value, target - resolved(value, extent), extent)
}

impl GuiDrag {
    pub fn at(&self, pointer: [f32; 2], snap: bool, even: bool, reach: f32) -> GuiDragOutcome {
        let delta = [pointer[0] - self.start[0], pointer[1] - self.start[1]];
        match self.handle {
            GuiHandle::Move => match self.items.first() {
                Some(first) if first.placed => self.reorder(pointer),
                Some(_) => self.moved(delta, snap, reach),
                None => GuiDragOutcome::default(),
            },
            handle if handle.is_resize() => self.resized(delta, snap, even, reach),
            GuiHandle::PadLeft | GuiHandle::PadTop | GuiHandle::PadRight | GuiHandle::PadBottom => {
                self.padded(delta, even)
            }
            GuiHandle::Gap | GuiHandle::RowGap => self.gapped(delta),
            _ => GuiDragOutcome::default(),
        }
    }

    fn snap_axis(
        &self,
        edges: &[f32],
        span: (f32, f32),
        reach: f32,
        vertical_line: bool,
    ) -> (f32, Option<GuideLine>) {
        let (lines, axis) = if vertical_line {
            (&self.snaps.x, 0)
        } else {
            (&self.snaps.y, 1)
        };
        let mut best: Option<(f32, (f32, f32, f32))> = None;
        for &edge in edges {
            for &line in lines {
                let shift = line.0 - edge;
                if shift.abs() <= reach && best.is_none_or(|(held, _)| shift.abs() < held.abs()) {
                    best = Some((shift, line));
                }
            }
        }
        match best {
            Some((shift, (at, from, to))) => {
                let low = from.min(span.0);
                let high = to.max(span.1);
                let guide = if vertical_line {
                    [at, low, at, high]
                } else {
                    [low, at, high, at]
                };
                (shift, Some(guide))
            }
            None => match (self.snaps.grid, edges.first()) {
                (Some((step, origin)), Some(edge)) if step >= 1.0 => {
                    let from = origin[axis];
                    (from + ((edge - from) / step).round() * step - edge, None)
                }
                _ => (0.0, None),
            },
        }
    }

    fn moved(&self, delta: [f32; 2], snap: bool, reach: f32) -> GuiDragOutcome {
        let Some(first) = self.items.first() else {
            return GuiDragOutcome::default();
        };
        let mut delta = [delta[0].round(), delta[1].round()];
        let mut guides = Vec::new();
        if snap {
            let rect = first.bounds();
            let moved = GuiClipRect {
                x: rect.x + delta[0],
                y: rect.y + delta[1],
                ..rect
            };
            let (shift, guide) = self.snap_axis(
                &[moved.x, moved.x + moved.w * 0.5, moved.x + moved.w],
                (moved.y, moved.y + moved.h),
                reach,
                true,
            );
            delta[0] += shift;
            guides.extend(guide);
            let (shift, guide) = self.snap_axis(
                &[moved.y, moved.y + moved.h * 0.5, moved.y + moved.h],
                (moved.x, moved.x + moved.w),
                reach,
                false,
            );
            delta[1] += shift;
            guides.extend(guide);
        }
        let mut edits = Vec::new();
        let mut readout = None;
        for item in self.items.iter().filter(|item| !item.placed) {
            let along = turned(delta, -item.parent_rotation);
            let position = [
                shifted_scaled(item.position[0], along[0], item.parent.w, item.scale),
                shifted_scaled(item.position[1], along[1], item.parent.h, item.scale),
            ];
            if item.id == first.id {
                readout = Some(GuiReadout::Position(
                    (item.pixels(position[0], item.parent.w) - item.rect.w * item.anchor[0])
                        .round(),
                    (item.pixels(position[1], item.parent.h) - item.rect.h * item.anchor[1])
                        .round(),
                ));
            }
            edits.push(GuiEdit {
                id: item.id,
                write: GuiWrite::UDim2("Position", position),
            });
        }
        GuiDragOutcome {
            edits,
            guides,
            insert: None,
            readout,
        }
    }

    fn resized(&self, delta: [f32; 2], snap: bool, even: bool, reach: f32) -> GuiDragOutcome {
        let Some(first) = self.items.first() else {
            return GuiDragOutcome::default();
        };
        let [sx, sy] = self.handle.edges();
        let along = turned(delta, -first.rotation);
        let mut delta = [along[0].round(), along[1].round()];
        let rect = first.rect;
        let mut guides = Vec::new();
        if snap && first.rotation == 0.0 {
            let edge = |side: i8, start: f32, length: f32, moved: f32| match side {
                -1 => Some(start + moved),
                1 => Some(start + length + moved),
                _ => None,
            };
            if let Some(x) = edge(sx, rect.x, rect.w, delta[0]) {
                let (shift, guide) = self.snap_axis(&[x], (rect.y, rect.y + rect.h), reach, true);
                delta[0] += shift;
                guides.extend(guide);
            }
            if let Some(y) = edge(sy, rect.y, rect.h, delta[1]) {
                let (shift, guide) = self.snap_axis(&[y], (rect.x, rect.x + rect.w), reach, false);
                delta[1] += shift;
                guides.extend(guide);
            }
        }
        let mut grow = [delta[0] * sx as f32, delta[1] * sy as f32];
        grow[0] = grow[0].max(1.0 - rect.w);
        grow[1] = grow[1].max(1.0 - rect.h);
        if even && self.handle.is_corner() && rect.w > 0.0 && rect.h > 0.0 {
            let ratio = rect.w / rect.h;
            if (grow[0] / rect.w).abs() >= (grow[1] / rect.h).abs() {
                grow[1] = ((rect.w + grow[0]) / ratio - rect.h).round();
            } else {
                grow[0] = ((rect.h + grow[1]) * ratio - rect.w).round();
            }
            guides.clear();
        }
        let mut edits = Vec::new();
        for item in &self.items {
            let grow = [
                grow[0].max(1.0 - item.rect.w),
                grow[1].max(1.0 - item.rect.h),
            ];
            let own = if item.own_scale > 1e-4 {
                item.own_scale
            } else {
                1.0
            };
            let size = [
                shifted_scaled(item.size[0], grow[0] / own, item.parent.w, item.scale),
                shifted_scaled(item.size[1], grow[1] / own, item.parent.h, item.scale),
            ];
            edits.push(GuiEdit {
                id: item.id,
                write: GuiWrite::UDim2("Size", size),
            });
            if item.placed {
                continue;
            }
            let centre = turned(
                [sx as f32 * grow[0] * 0.5, sy as f32 * grow[1] * 0.5],
                item.rotation,
            );
            let anchored = [
                centre[0] + grow[0] * item.anchor[0],
                centre[1] + grow[1] * item.anchor[1],
            ];
            let unturned = turned(anchored, -item.parent_rotation);
            let shift = [unturned[0] - grow[0] * 0.5, unturned[1] - grow[1] * 0.5];
            let position = [
                shifted_scaled(item.position[0], shift[0], item.parent.w, item.scale),
                shifted_scaled(item.position[1], shift[1], item.parent.h, item.scale),
            ];
            edits.push(GuiEdit {
                id: item.id,
                write: GuiWrite::UDim2("Position", position),
            });
        }
        GuiDragOutcome {
            edits,
            guides,
            insert: None,
            readout: Some(GuiReadout::Size(
                (rect.w + grow[0]).round(),
                (rect.h + grow[1]).round(),
            )),
        }
    }

    fn padded(&self, delta: [f32; 2], even: bool) -> GuiDragOutcome {
        let Some(owner) = &self.owner else {
            return GuiDragOutcome::default();
        };
        let Some(padding) = owner.padding else {
            return GuiDragOutcome::default();
        };
        let [left, top, right, bottom] = owner.model.padding;
        let rect = owner.rect;
        let delta = turned(delta, -owner.rotation);
        let (side, now, travel) = match self.handle {
            GuiHandle::PadLeft => (0, left, delta[0]),
            GuiHandle::PadTop => (1, top, delta[1]),
            GuiHandle::PadRight => (2, right, -delta[0]),
            GuiHandle::PadBottom => (3, bottom, -delta[1]),
            _ => return GuiDragOutcome::default(),
        };
        let across = if side % 2 == 0 {
            rect.w - left - right
        } else {
            rect.h - top - bottom
        };
        let target = (now + travel.round()).clamp(0.0, (now + across).max(0.0));
        const FIELDS: [&str; 4] = [
            "Padding.Left",
            "Padding.Top",
            "Padding.Right",
            "Padding.Bottom",
        ];
        let sides: Vec<usize> = if even { (0..4).collect() } else { vec![side] };
        let mut edits = Vec::new();
        for index in sides {
            let extent = if index % 2 == 0 { rect.w } else { rect.h };
            let value = set_to(padding[index], target, extent);
            edits.push(GuiEdit {
                id: owner.id,
                write: GuiWrite::UDim(FIELDS[index], value),
            });
        }
        GuiDragOutcome {
            edits,
            guides: Vec::new(),
            insert: None,
            readout: Some(GuiReadout::Padding((!even).then_some(side), target.round())),
        }
    }

    fn gapped(&self, delta: [f32; 2]) -> GuiDragOutcome {
        let Some(owner) = &self.owner else {
            return GuiDragOutcome::default();
        };
        let Some(flow) = owner.model.flow else {
            return GuiDragOutcome::default();
        };
        let rect = owner.rect;
        let delta = turned(delta, -owner.rotation);
        let reversed = matches!(flow, Flow::RowReverse | Flow::ColumnReverse);
        let horizontal = matches!(flow, Flow::Row | Flow::RowReverse | Flow::Grid);
        if flow == Flow::Grid {
            let Some(cells) = owner.cell_padding else {
                return GuiDragOutcome::default();
            };
            let (axis, travel, extent) = if self.handle == GuiHandle::RowGap {
                (1, delta[1], rect.h)
            } else {
                (0, delta[0], rect.w)
            };
            let target = (owner.model.gap[axis] + travel.round()).max(0.0);
            let mut value = cells;
            value[axis] = set_to(cells[axis], target, extent);
            return GuiDragOutcome {
                edits: vec![GuiEdit {
                    id: owner.id,
                    write: GuiWrite::UDim2("Layout.CellPadding", value),
                }],
                guides: Vec::new(),
                insert: None,
                readout: Some(GuiReadout::Gap(target.round())),
            };
        }
        let Some(gap) = owner.gap else {
            return GuiDragOutcome::default();
        };
        let travel = if horizontal { delta[0] } else { delta[1] };
        let travel = if reversed { -travel } else { travel };
        let extent = if horizontal { rect.w } else { rect.h };
        let target = (owner.model.gap[0] + travel.round()).max(0.0);
        let value = set_to(gap, target, extent);
        GuiDragOutcome {
            edits: vec![GuiEdit {
                id: owner.id,
                write: GuiWrite::UDim("Layout.Gap", value),
            }],
            guides: Vec::new(),
            insert: None,
            readout: Some(GuiReadout::Gap(target.round())),
        }
    }

    fn reorder(&self, pointer: [f32; 2]) -> GuiDragOutcome {
        let (Some(first), Some(parent)) = (self.items.first(), &self.owner) else {
            return GuiDragOutcome::default();
        };
        let Some((index, insert)) = parent.insertion(pointer, Some(first.id)) else {
            return GuiDragOutcome::default();
        };
        let mut order: Vec<InstanceId> = parent
            .children
            .iter()
            .map(|(id, _, _)| *id)
            .filter(|id| *id != first.id)
            .collect();
        order.insert(index.min(order.len()), first.id);
        let current: Vec<InstanceId> = parent.children.iter().map(|(id, _, _)| *id).collect();
        let edits: Vec<GuiEdit> = if order != current {
            order
                .iter()
                .enumerate()
                .map(|(place, id)| GuiEdit {
                    id: *id,
                    write: GuiWrite::Int("LayoutOrder", place as i32 + 1),
                })
                .collect()
        } else {
            parent
                .children
                .iter()
                .map(|(id, _, held)| GuiEdit {
                    id: *id,
                    write: GuiWrite::Int("LayoutOrder", *held),
                })
                .collect()
        };
        GuiDragOutcome {
            edits,
            guides: Vec::new(),
            insert: Some(insert),
            readout: Some(GuiReadout::Order(index + 1, order.len())),
        }
    }
}

pub fn handle_at(
    first: Option<&GuiElement>,
    owner: Option<(&GuiBox, OwnerFocus)>,
    point: [f32; 2],
    reach: f32,
) -> Option<GuiHandle> {
    match owner {
        Some((owner, OwnerFocus::Padding)) => {
            let point = owner.own(point);
            let near = |at: [f32; 2]| {
                (at[0] - point[0]).abs() <= reach && (at[1] - point[1]).abs() <= reach
            };
            return GuiHandle::PADDING
                .into_iter()
                .find(|handle| owner.padding_point(*handle).is_some_and(near));
        }
        Some((owner, OwnerFocus::Layout)) => {
            let point = owner.own(point);
            return owner
                .gaps()
                .into_iter()
                .find(|(_, rect)| {
                    point[0] >= rect.x - reach * 0.5
                        && point[0] <= rect.x + rect.w + reach * 0.5
                        && point[1] >= rect.y - reach * 0.5
                        && point[1] <= rect.y + rect.h + reach * 0.5
                })
                .map(|(handle, _)| handle);
        }
        None => {}
    }
    let first = first?;
    let point = own_point(first.rect, first.rotation, point);
    let near =
        |at: [f32; 2]| (at[0] - point[0]).abs() <= reach && (at[1] - point[1]).abs() <= reach;
    GuiHandle::RESIZE
        .into_iter()
        .find(|handle| near(handle.resize_point(first.rect)))
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum OwnerFocus {
    Padding,
    Layout,
}

#[cfg(test)]
mod tests {
    use super::*;

    fn rect(x: f32, y: f32, w: f32, h: f32) -> GuiClipRect {
        GuiClipRect { x, y, w, h }
    }

    fn px(offset: i32) -> UDimValue {
        UDimValue { scale: 0.0, offset }
    }

    fn scale(scale: f32) -> UDimValue {
        UDimValue { scale, offset: 0 }
    }

    fn element(id: InstanceId, at: GuiClipRect) -> GuiElement {
        GuiElement {
            id,
            rect: at,
            position: [px(at.x as i32), px(at.y as i32)],
            size: [px(at.w as i32), px(at.h as i32)],
            anchor: [0.0, 0.0],
            parent: rect(0.0, 0.0, 800.0, 600.0),
            placed: false,
            layout_order: 0,
            scale: 1.0,
            own_scale: 1.0,
            rotation: 0.0,
            parent_rotation: 0.0,
        }
    }

    fn drag(handle: GuiHandle, items: Vec<GuiElement>) -> GuiDrag {
        GuiDrag {
            handle,
            items,
            owner: None,
            start: [0.0, 0.0],
            snaps: SnapLines::default(),
        }
    }

    fn write_of(outcome: &GuiDragOutcome, id: InstanceId, name: &str) -> Option<GuiWrite> {
        outcome
            .edits
            .iter()
            .find(|edit| {
                edit.id == id
                    && match &edit.write {
                        GuiWrite::UDim2(field, _)
                        | GuiWrite::UDim(field, _)
                        | GuiWrite::Int(field, _) => *field == name,
                    }
            })
            .map(|edit| edit.write.clone())
    }

    #[test]
    fn reverse_drag_restores_start_position() {
        let item = element(1, rect(10.0, 10.0, 100.0, 50.0));
        let start = item.position;
        let moving = drag(GuiHandle::Move, vec![item]);
        assert_ne!(
            write_of(
                &moving.at([30.0, 0.0], false, false, SNAP_REACH),
                1,
                "Position"
            ),
            Some(GuiWrite::UDim2("Position", start))
        );
        assert_eq!(
            write_of(
                &moving.at([0.0, 0.0], false, false, SNAP_REACH),
                1,
                "Position"
            ),
            Some(GuiWrite::UDim2("Position", start)),
            "the earlier step's write is undone"
        );
    }

    #[test]
    fn move_rounds_offsets_to_pixels() {
        let outcome = drag(
            GuiHandle::Move,
            vec![element(1, rect(100.0, 50.0, 200.0, 80.0))],
        )
        .at([10.4, -5.6], false, false, SNAP_REACH);
        assert_eq!(
            write_of(&outcome, 1, "Position"),
            Some(GuiWrite::UDim2("Position", [px(110), px(44)]))
        );
        assert_eq!(outcome.readout, Some(GuiReadout::Position(110.0, 44.0)));
    }

    #[test]
    fn canvas_scale_reduces_offset_per_pixel() {
        let mut item = element(1, rect(100.0, 100.0, 200.0, 100.0));
        item.scale = 2.0;
        let outcome =
            drag(GuiHandle::Move, vec![item.clone()]).at([40.0, 20.0], false, false, SNAP_REACH);
        assert_eq!(
            write_of(&outcome, 1, "Position"),
            Some(GuiWrite::UDim2("Position", [px(120), px(110)]))
        );
        let grown =
            drag(GuiHandle::BottomRight, vec![item]).at([40.0, 20.0], false, false, SNAP_REACH);
        assert_eq!(
            write_of(&grown, 1, "Size"),
            Some(GuiWrite::UDim2("Size", [px(220), px(110)]))
        );
    }

    #[test]
    fn move_preserves_scale_units() {
        let mut item = element(1, rect(400.0, 300.0, 100.0, 100.0));
        item.position = [scale(0.5), scale(0.5)];
        let outcome = drag(GuiHandle::Move, vec![item]).at([80.0, 60.0], false, false, SNAP_REACH);
        assert_eq!(
            write_of(&outcome, 1, "Position"),
            Some(GuiWrite::UDim2("Position", [scale(0.6), scale(0.6)]))
        );
    }

    #[test]
    fn move_snaps_to_parent_center_with_guide() {
        let item = element(1, rect(100.0, 100.0, 100.0, 50.0));
        let mut moving = drag(GuiHandle::Move, vec![item]);
        moving.snaps.add_box(rect(0.0, 0.0, 800.0, 600.0));
        let outcome = moving.at([248.0, 0.0], true, false, SNAP_REACH);
        assert_eq!(
            write_of(&outcome, 1, "Position"),
            Some(GuiWrite::UDim2("Position", [px(350), px(100)]))
        );
        assert_eq!(outcome.guides, vec![[400.0, 0.0, 400.0, 600.0]]);
        let free = moving.at([248.0, 0.0], false, false, SNAP_REACH);
        assert_eq!(
            write_of(&free, 1, "Position"),
            Some(GuiWrite::UDim2("Position", [px(348), px(100)]))
        );
    }

    #[test]
    fn left_resize_preserves_right_edge_for_any_anchor() {
        let item_position = |anchor: f32| [px((100.0 + anchor * 200.0) as i32), px(100)];
        for anchor in [0.0, 0.5, 1.0] {
            let mut item = element(1, rect(100.0, 100.0, 200.0, 50.0));
            item.anchor = [anchor, 0.0];
            item.position = item_position(anchor);
            let outcome =
                drag(GuiHandle::Left, vec![item]).at([-30.0, 0.0], false, false, SNAP_REACH);
            let Some(GuiWrite::UDim2(_, size)) = write_of(&outcome, 1, "Size") else {
                panic!("no size");
            };
            assert_eq!(size[0], px(230));
            let position = match write_of(&outcome, 1, "Position") {
                Some(GuiWrite::UDim2(_, position)) => position,
                _ => item_position(anchor),
            };
            assert_eq!(
                position[0].offset,
                (70.0 + anchor * 230.0).round() as i32,
                "anchor {anchor}"
            );
        }
    }

    #[test]
    fn bottom_right_resize_preserves_position_and_scale_units() {
        let mut item = element(1, rect(0.0, 0.0, 400.0, 300.0));
        item.size = [scale(0.5), scale(0.5)];
        let start = item.position;
        let outcome =
            drag(GuiHandle::BottomRight, vec![item]).at([80.0, 60.0], false, false, SNAP_REACH);
        assert_eq!(
            write_of(&outcome, 1, "Size"),
            Some(GuiWrite::UDim2("Size", [scale(0.6), scale(0.6)]))
        );
        assert_eq!(
            write_of(&outcome, 1, "Position"),
            Some(GuiWrite::UDim2("Position", start))
        );
        assert_eq!(outcome.readout, Some(GuiReadout::Size(480.0, 360.0)));
    }

    #[test]
    fn selection_resize_enforces_one_pixel_minimum() {
        let primary = element(1, rect(0.0, 0.0, 200.0, 100.0));
        let small = element(2, rect(300.0, 0.0, 20.0, 20.0));
        let outcome =
            drag(GuiHandle::Right, vec![primary, small]).at([-50.0, 0.0], false, false, SNAP_REACH);
        assert_eq!(
            write_of(&outcome, 1, "Size"),
            Some(GuiWrite::UDim2("Size", [px(150), px(100)]))
        );
        assert_eq!(
            write_of(&outcome, 2, "Size"),
            Some(GuiWrite::UDim2("Size", [px(1), px(20)]))
        );
    }

    #[test]
    fn scaled_box_resize_matches_preview() {
        let mut item = element(1, rect(0.0, 0.0, 200.0, 100.0));
        item.size = [px(100), px(50)];
        item.own_scale = 2.0;
        let outcome = drag(GuiHandle::Right, vec![item]).at([20.0, 0.0], false, false, SNAP_REACH);
        assert_eq!(
            write_of(&outcome, 1, "Size"),
            Some(GuiWrite::UDim2("Size", [px(110), px(50)]))
        );
        assert_eq!(outcome.readout, Some(GuiReadout::Size(220.0, 100.0)));
    }

    #[test]
    fn shift_resize_locks_aspect_and_prevents_inversion() {
        let item = element(1, rect(0.0, 0.0, 200.0, 100.0));
        let outcome = drag(GuiHandle::BottomRight, vec![item.clone()]).at(
            [100.0, 5.0],
            false,
            true,
            SNAP_REACH,
        );
        assert_eq!(
            write_of(&outcome, 1, "Size"),
            Some(GuiWrite::UDim2("Size", [px(300), px(150)]))
        );
        let shrunk = drag(GuiHandle::Right, vec![item]).at([-500.0, 0.0], false, false, SNAP_REACH);
        assert_eq!(
            write_of(&shrunk, 1, "Size"),
            Some(GuiWrite::UDim2("Size", [px(1), px(100)]))
        );
    }

    #[test]
    fn resized_edge_snaps_to_sibling() {
        let mut resizing = drag(
            GuiHandle::Right,
            vec![element(1, rect(0.0, 0.0, 100.0, 40.0))],
        );
        resizing.snaps.add_box(rect(200.0, 100.0, 50.0, 40.0));
        for travel in [97.0, 103.0] {
            let outcome = resizing.at([travel, 0.0], true, false, SNAP_REACH);
            assert_eq!(
                write_of(&outcome, 1, "Size"),
                Some(GuiWrite::UDim2("Size", [px(200), px(40)])),
                "travel {travel}"
            );
            assert_eq!(outcome.guides, vec![[200.0, 0.0, 200.0, 140.0]]);
        }
        let far = resizing.at([90.0, 0.0], true, false, SNAP_REACH);
        assert_eq!(
            write_of(&far, 1, "Size"),
            Some(GuiWrite::UDim2("Size", [px(190), px(40)]))
        );
        assert!(far.guides.is_empty());
    }

    fn card(children: Vec<(InstanceId, GuiClipRect, i32)>, flow: Option<Flow>) -> GuiBox {
        GuiBox {
            id: 9,
            rect: rect(0.0, 0.0, 300.0, 100.0),
            model: GuiBoxModel {
                padding: [10.0, 10.0, 10.0, 10.0],
                flow,
                gap: [8.0, 8.0],
                line_gap: 0.0,
                wrap: false,
            },
            padding: Some([px(10); 4]),
            gap: Some(px(8)),
            cell_padding: Some([px(8), px(8)]),
            children,
            rotation: 0.0,
            pivot: [150.0, 50.0],
        }
    }

    #[test]
    fn shift_applies_padding_to_all_sides() {
        let mut padding = drag(GuiHandle::PadLeft, Vec::new());
        padding.owner = Some(card(Vec::new(), None));
        let outcome = padding.at([6.0, 0.0], false, false, SNAP_REACH);
        assert_eq!(
            outcome.edits,
            vec![GuiEdit {
                id: 9,
                write: GuiWrite::UDim("Padding.Left", px(16))
            }]
        );
        assert_eq!(outcome.readout, Some(GuiReadout::Padding(Some(0), 16.0)));
        padding.handle = GuiHandle::PadBottom;
        let outcome = padding.at([0.0, 4.0], false, true, SNAP_REACH);
        assert_eq!(outcome.edits.len(), 4);
        assert!(
            outcome
                .edits
                .iter()
                .all(|edit| matches!(edit.write, GuiWrite::UDim(_, value) if value == px(6)))
        );
        let outcome = padding.at([0.0, 400.0], false, false, SNAP_REACH);
        assert_eq!(
            outcome.edits,
            vec![GuiEdit {
                id: 9,
                write: GuiWrite::UDim("Padding.Bottom", px(0))
            }]
        );
    }

    #[test]
    fn gap_handle_updates_layout_spacing() {
        let row = card(
            vec![
                (1, rect(10.0, 10.0, 50.0, 80.0), 1),
                (2, rect(68.0, 10.0, 50.0, 80.0), 2),
                (3, rect(126.0, 10.0, 50.0, 80.0), 3),
            ],
            Some(Flow::Row),
        );
        let gaps = row.gaps();
        assert_eq!(gaps.len(), 2);
        assert_eq!(gaps[0], (GuiHandle::Gap, rect(60.0, 10.0, 8.0, 80.0)));
        assert_eq!(
            handle_at(
                None,
                Some((&row, OwnerFocus::Layout)),
                [64.0, 50.0],
                HANDLE_REACH
            ),
            Some(GuiHandle::Gap)
        );
        let mut gap = drag(GuiHandle::Gap, Vec::new());
        gap.owner = Some(row);
        let outcome = gap.at([4.0, 0.0], false, false, SNAP_REACH);
        assert_eq!(
            outcome.edits,
            vec![GuiEdit {
                id: 9,
                write: GuiWrite::UDim("Layout.Gap", px(12))
            }]
        );
        assert_eq!(outcome.readout, Some(GuiReadout::Gap(12.0)));
    }

    #[test]
    fn grid_has_column_and_row_gaps() {
        let grid = card(
            vec![
                (1, rect(10.0, 10.0, 40.0, 40.0), 0),
                (2, rect(58.0, 10.0, 40.0, 40.0), 0),
                (3, rect(10.0, 58.0, 40.0, 40.0), 0),
            ],
            Some(Flow::Grid),
        );
        let gaps = grid.gaps();
        assert_eq!(
            gaps.iter()
                .filter(|(handle, _)| *handle == GuiHandle::Gap)
                .count(),
            1
        );
        assert_eq!(
            gaps.iter()
                .filter(|(handle, _)| *handle == GuiHandle::RowGap)
                .count(),
            1
        );
        let mut rows = drag(GuiHandle::RowGap, Vec::new());
        rows.owner = Some(grid);
        let outcome = rows.at([0.0, 4.0], false, false, SNAP_REACH);
        assert_eq!(
            outcome.edits,
            vec![GuiEdit {
                id: 9,
                write: GuiWrite::UDim2("Layout.CellPadding", [px(8), px(12)])
            }]
        );
    }

    #[test]
    fn sibling_drag_reorders_layout() {
        let row = card(
            vec![
                (1, rect(10.0, 10.0, 50.0, 80.0), 0),
                (2, rect(68.0, 10.0, 50.0, 80.0), 0),
                (3, rect(126.0, 10.0, 50.0, 80.0), 0),
            ],
            Some(Flow::Row),
        );
        let mut item = element(1, rect(10.0, 10.0, 50.0, 80.0));
        item.placed = true;
        let mut moving = drag(GuiHandle::Move, vec![item]);
        moving.owner = Some(row);
        moving.start = [35.0, 50.0];
        let outcome = moving.at([100.0, 50.0], false, false, SNAP_REACH);
        assert_eq!(
            write_of(&outcome, 2, "LayoutOrder"),
            Some(GuiWrite::Int("LayoutOrder", 1))
        );
        assert_eq!(
            write_of(&outcome, 1, "LayoutOrder"),
            Some(GuiWrite::Int("LayoutOrder", 2))
        );
        assert_eq!(
            write_of(&outcome, 3, "LayoutOrder"),
            Some(GuiWrite::Int("LayoutOrder", 3))
        );
        assert_eq!(outcome.readout, Some(GuiReadout::Order(2, 3)));
        assert_eq!(outcome.insert, Some([124.0, 10.0, 124.0, 90.0]));
        let still = moving.at([40.0, 50.0], false, false, SNAP_REACH);
        assert!(still.edits.iter().all(|edit| {
            let held = moving
                .owner
                .as_ref()
                .unwrap()
                .children
                .iter()
                .find(|(id, _, _)| *id == edit.id)
                .unwrap()
                .2;
            edit.write == GuiWrite::Int("LayoutOrder", held)
        }));
        assert_eq!(still.readout, Some(GuiReadout::Order(1, 3)));
    }

    #[test]
    fn focused_padding_takes_priority_over_edge_handles() {
        let item = element(1, rect(100.0, 100.0, 200.0, 100.0));
        assert_eq!(
            handle_at(Some(&item), None, [300.0, 200.0], HANDLE_REACH),
            Some(GuiHandle::BottomRight)
        );
        assert_eq!(
            handle_at(Some(&item), None, [200.0, 98.0], HANDLE_REACH),
            Some(GuiHandle::Top)
        );
        assert_eq!(
            handle_at(Some(&item), None, [200.0, 150.0], HANDLE_REACH),
            None
        );
        let mut owner = card(Vec::new(), None);
        owner.rect = item.rect;
        assert_eq!(
            handle_at(
                Some(&item),
                Some((&owner, OwnerFocus::Padding)),
                [110.0, 150.0],
                HANDLE_REACH
            ),
            Some(GuiHandle::PadLeft)
        );
        assert_eq!(
            handle_at(
                Some(&item),
                Some((&owner, OwnerFocus::Padding)),
                [300.0, 200.0],
                HANDLE_REACH
            ),
            None
        );
        for handle in GuiHandle::RESIZE
            .into_iter()
            .chain(GuiHandle::PADDING)
            .chain([GuiHandle::Move, GuiHandle::Gap, GuiHandle::RowGap])
        {
            assert_eq!(GuiHandle::parse(handle.name()), Some(handle));
        }
    }

    fn laid_out_centre(
        item: &GuiElement,
        position: [UDimValue; 2],
        size: [UDimValue; 2],
    ) -> [f32; 2] {
        let w = item.pixels(size[0], item.parent.w);
        let h = item.pixels(size[1], item.parent.h);
        [
            item.parent.x + item.pixels(position[0], item.parent.w) + w * (0.5 - item.anchor[0]),
            item.parent.y + item.pixels(position[1], item.parent.h) + h * (0.5 - item.anchor[1]),
        ]
    }

    #[test]
    fn rotated_resize_preserves_opposite_edge() {
        for anchor in [0.0, 0.5, 1.0] {
            let mut item = element(1, rect(100.0, 100.0, 200.0, 50.0));
            item.rotation = 90.0;
            item.anchor = [anchor, anchor];
            item.position = [
                px((100.0 + 200.0 * anchor) as i32),
                px((100.0 + 50.0 * anchor) as i32),
            ];
            let handle = item.drawn(GuiHandle::Right.resize_point(item.rect));
            assert!((handle[0] - 200.0).abs() < 1e-3 && (handle[1] - 225.0).abs() < 1e-3);
            assert_eq!(
                handle_at(Some(&item), None, handle, HANDLE_REACH),
                Some(GuiHandle::Right)
            );
            let far = item.drawn(GuiHandle::Left.resize_point(item.rect));
            let outcome = drag(GuiHandle::Right, vec![item.clone()]).at(
                [0.0, 30.0],
                false,
                false,
                SNAP_REACH,
            );
            let Some(GuiWrite::UDim2(_, size)) = write_of(&outcome, 1, "Size") else {
                panic!("no size");
            };
            assert_eq!(size, [px(230), px(50)]);
            let position = match write_of(&outcome, 1, "Position") {
                Some(GuiWrite::UDim2(_, position)) => position,
                _ => item.position,
            };
            let centre = laid_out_centre(&item, position, size);
            let left = [centre[0], centre[1] - 115.0];
            assert!(
                (left[0] - far[0]).abs() <= 1.0 && (left[1] - far[1]).abs() <= 1.0,
                "anchor {anchor}: {left:?} vs {far:?}"
            );
        }
    }

    #[test]
    fn child_drag_uses_parent_rotation() {
        let mut item = element(1, rect(100.0, 100.0, 40.0, 20.0));
        item.parent_rotation = 90.0;
        item.rotation = 90.0;
        let outcome = drag(GuiHandle::Move, vec![item]).at([0.0, 10.0], false, false, SNAP_REACH);
        assert_eq!(
            write_of(&outcome, 1, "Position"),
            Some(GuiWrite::UDim2("Position", [px(110), px(100)]))
        );
    }

    #[test]
    fn resize_cursor_tracks_handle_rotation() {
        assert_eq!(GuiHandle::Right.cursor_turned(0.0), "EwResize");
        assert_eq!(GuiHandle::Right.cursor_turned(90.0), "NsResize");
        assert_eq!(GuiHandle::Right.cursor_turned(-45.0), "NeswResize");
        assert_eq!(GuiHandle::TopLeft.cursor_turned(90.0), "NeswResize");
        assert_eq!(GuiHandle::Move.cursor_turned(30.0), "Move");
    }

    #[test]
    fn edge_snaps_to_nearest_grid_or_guide() {
        let mut moving = drag(
            GuiHandle::Move,
            vec![element(1, rect(100.0, 100.0, 50.0, 30.0))],
        );
        moving.snaps.grid = Some((8.0, [0.0, 0.0]));
        let outcome = moving.at([5.0, -3.0], true, false, SNAP_REACH);
        assert_eq!(
            write_of(&outcome, 1, "Position"),
            Some(GuiWrite::UDim2("Position", [px(104), px(96)]))
        );
        assert!(outcome.guides.is_empty());
        moving.snaps.add_box(rect(300.0, 0.0, 10.0, 10.0));
        let outcome = moving.at([148.0, 0.0], true, false, SNAP_REACH);
        assert_eq!(
            write_of(&outcome, 1, "Position"),
            Some(GuiWrite::UDim2("Position", [px(250), px(104)]))
        );
        assert_eq!(outcome.guides.len(), 1);
        let free = moving.at([5.0, -3.0], false, false, SNAP_REACH);
        assert_eq!(
            write_of(&free, 1, "Position"),
            Some(GuiWrite::UDim2("Position", [px(105), px(97)]))
        );
    }

    #[test]
    fn rotated_padding_drag_follows_edge() {
        let mut owner = card(Vec::new(), None);
        owner.rotation = 90.0;
        let at = owner.drawn(owner.padding_point(GuiHandle::PadLeft).unwrap());
        assert_eq!(
            handle_at(None, Some((&owner, OwnerFocus::Padding)), at, HANDLE_REACH),
            Some(GuiHandle::PadLeft)
        );
        let mut padding = drag(GuiHandle::PadLeft, Vec::new());
        padding.owner = Some(owner);
        let outcome = padding.at([0.0, 6.0], false, false, SNAP_REACH);
        assert_eq!(
            outcome.edits,
            vec![GuiEdit {
                id: 9,
                write: GuiWrite::UDim("Padding.Left", px(16))
            }]
        );
    }
}
