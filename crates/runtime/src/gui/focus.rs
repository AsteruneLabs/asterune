use std::collections::HashMap;

use crate::gui::GuiLayoutRect;
use crate::instance::{ClassId, InstanceArena, InstanceComponent, InstanceId};

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq, Hash)]
pub enum FocusScope {
    #[default]
    None,
    Group,
    Trap,
    Region,
}

impl FocusScope {
    pub const fn wire_value(self) -> u8 {
        match self {
            Self::None => 0,
            Self::Group => 1,
            Self::Trap => 2,
            Self::Region => 3,
        }
    }

    pub const fn from_wire(value: u8) -> Self {
        match value {
            1 => Self::Group,
            2 => Self::Trap,
            3 => Self::Region,
            _ => Self::None,
        }
    }
}

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq, Hash)]
pub enum ArrowKeys {
    #[default]
    None,
    Horizontal,
    Vertical,
    Both,
}

impl ArrowKeys {
    pub const fn wire_value(self) -> u8 {
        match self {
            Self::None => 0,
            Self::Horizontal => 1,
            Self::Vertical => 2,
            Self::Both => 3,
        }
    }

    pub const fn from_wire(value: u8) -> Self {
        match value {
            1 => Self::Horizontal,
            2 => Self::Vertical,
            3 => Self::Both,
            _ => Self::None,
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct GuiFocus {
    pub focusable: bool,
    pub order: i32,
    pub next: Option<Box<[Option<InstanceId>; 4]>>,
    pub ring: Option<InstanceId>,
    pub show_ring: bool,
    pub scope: FocusScope,
    pub arrow_keys: ArrowKeys,
    pub active_descendant: Option<InstanceId>,
    pub access: Option<Box<crate::gui::access::GuiAccess>>,
    pub keys: Box<[KeyChord]>,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub struct KeyChord {
    pub key: u32,
    pub modifiers: u8,
}

impl KeyChord {
    pub const CTRL: u8 = 1;
    pub const SHIFT: u8 = 2;
    pub const ALT: u8 = 4;

    pub const fn key(key: u32) -> Self {
        Self { key, modifiers: 0 }
    }

    pub const fn ctrl(self) -> Self {
        Self {
            modifiers: self.modifiers | Self::CTRL,
            ..self
        }
    }

    pub const fn shift(self) -> Self {
        Self {
            modifiers: self.modifiers | Self::SHIFT,
            ..self
        }
    }

    pub const fn alt(self) -> Self {
        Self {
            modifiers: self.modifiers | Self::ALT,
            ..self
        }
    }

    pub fn modifiers_of(ctrl: bool, shift: bool, alt: bool) -> u8 {
        (if ctrl { Self::CTRL } else { 0 })
            | (if shift { Self::SHIFT } else { 0 })
            | (if alt { Self::ALT } else { 0 })
    }
}

impl From<crate::world_api::KeyCode> for KeyChord {
    fn from(key: crate::world_api::KeyCode) -> Self {
        Self::key(key.0)
    }
}

impl GuiFocus {
    pub fn chosen(&self) -> bool {
        self.access.as_deref().is_some_and(|access| {
            access.selected || access.checked == crate::gui::access::Checked::On
        })
    }

    pub fn neighbours(&self) -> [Option<InstanceId>; 4] {
        self.next.as_deref().copied().unwrap_or_default()
    }

    pub fn neighbour(&self, way: usize) -> Option<InstanceId> {
        self.next.as_deref().and_then(|next| next[way])
    }

    pub fn neighbour_mut(&mut self, way: usize) -> &mut Option<InstanceId> {
        &mut self.next.get_or_insert_with(Default::default)[way]
    }

    pub fn boxed_neighbours(next: [Option<InstanceId>; 4]) -> Option<Box<[Option<InstanceId>; 4]>> {
        next.iter().any(Option::is_some).then(|| Box::new(next))
    }

    pub fn for_class(takes_focus: bool) -> Self {
        Self {
            focusable: takes_focus,
            order: 0,
            next: None,
            ring: None,
            show_ring: true,
            scope: FocusScope::None,
            arrow_keys: ArrowKeys::None,
            active_descendant: None,
            access: None,
            keys: Box::default(),
        }
    }
}

impl Default for GuiFocus {
    fn default() -> Self {
        Self::for_class(false)
    }
}

pub fn focusable_by_default(class: ClassId) -> bool {
    matches!(
        class,
        ClassId::TextButton | ClassId::ImageButton | ClassId::TextBox
    )
}

pub fn press_focuses(class: ClassId) -> bool {
    !matches!(class, ClassId::TextButton | ClassId::ImageButton)
}

fn tab_rank(order: i32) -> i32 {
    if order > 0 { order } else { i32::MAX }
}

pub fn first_in_tree(arena: &InstanceArena, within: InstanceId) -> Option<InstanceId> {
    let shown = |id: InstanceId| {
        let mut cursor = Some(id);
        while let Some(at) = cursor {
            let Some(node) = arena.get(at) else {
                return false;
            };
            match &node.component {
                InstanceComponent::GuiObject(gui) if !gui.visible => return false,
                InstanceComponent::GuiLayer(layer) if !layer.enabled => return false,
                _ => {}
            }
            cursor = node.parent;
        }
        true
    };
    let stops = |root: InstanceId| {
        std::iter::once(root)
            .chain(arena.descendants(root))
            .filter_map(|id| match &arena.get(id)?.component {
                InstanceComponent::GuiObject(gui)
                    if gui.focus.focusable && gui.interactable && gui.focus.order >= 0 =>
                {
                    Some((id, tab_rank(gui.focus.order), gui.focus.chosen()))
                }
                _ => None,
            })
            .filter(|(id, ..)| shown(*id))
            .enumerate()
    };
    let (_, (first, ..)) = stops(within).min_by_key(|(index, (_, rank, _))| (*rank, *index))?;
    let group = std::iter::successors(Some(first), |id| arena.get(*id)?.parent)
        .take_while(|id| *id == within || arena.is_descendant_of(*id, within))
        .find(|id| {
            arena.get(*id).is_some_and(|node| match &node.component {
                InstanceComponent::GuiObject(gui) => gui.focus.scope == FocusScope::Group,
                _ => false,
            })
        });
    let chosen = group.and_then(|group| {
        stops(group)
            .filter(|(_, (_, _, chosen))| *chosen)
            .min_by_key(|(index, (_, rank, _))| (*rank, *index))
            .map(|(_, (id, ..))| id)
    });
    Some(chosen.unwrap_or(first))
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, Hash)]
pub enum Direction {
    Left,
    Right,
    Up,
    Down,
}

impl Direction {
    pub const ALL: [Self; 4] = [Self::Left, Self::Right, Self::Up, Self::Down];

    pub const fn index(self) -> usize {
        match self {
            Self::Left => 0,
            Self::Right => 1,
            Self::Up => 2,
            Self::Down => 3,
        }
    }

    const fn horizontal(self) -> bool {
        matches!(self, Self::Left | Self::Right)
    }

    const fn forward(self) -> bool {
        matches!(self, Self::Right | Self::Down)
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum GroupKey {
    Arrow(Direction),
    First,
    Last,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum GroupMove {
    To(InstanceId),
    Stayed,
    NotInGroup,
}

#[derive(Clone, Debug)]
pub struct FocusStop {
    pub id: InstanceId,
    pub class: ClassId,
    pub rect: [f32; 4],
    pub order: i32,
    pub reading: usize,
    pub next: [Option<InstanceId>; 4],
    pub scopes: Vec<usize>,
    pub chosen: bool,
}

#[derive(Clone, Debug)]
pub struct ScopeInfo {
    pub id: InstanceId,
    pub kind: FocusScope,
    pub arrow_keys: ArrowKeys,
    pub rect: [f32; 4],
    pub reading: usize,
    pub scopes: Vec<usize>,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct FocusTrail {
    pub reading: usize,
    pub scopes: Vec<InstanceId>,
}

#[derive(Clone, Debug, Default)]
pub struct FocusMap {
    stops: Vec<FocusStop>,
    scopes: Vec<ScopeInfo>,
    by_id: HashMap<InstanceId, usize>,
    scope_by_id: HashMap<InstanceId, usize>,
    trap: Option<usize>,
}

fn center(rect: [f32; 4]) -> (f32, f32) {
    (rect[0] + rect[2] * 0.5, rect[1] + rect[3] * 0.5)
}

impl FocusMap {
    pub fn build(arena: &InstanceArena, layers: &[&[GuiLayoutRect]]) -> Self {
        let mut map = Self::default();
        let layouts = || layers.iter().flat_map(|layer| layer.iter());
        for (reading, layout) in layouts().enumerate() {
            let focus = &layout.component.focus;
            if focus.scope != FocusScope::None && layout.shown() {
                map.scope_by_id.insert(layout.instance_id, map.scopes.len());
                map.scopes.push(ScopeInfo {
                    id: layout.instance_id,
                    kind: focus.scope,
                    arrow_keys: focus.arrow_keys,
                    rect: [layout.x, layout.y, layout.w, layout.h],
                    reading,
                    scopes: Vec::new(),
                });
            }
        }
        let chain = |map: &Self, from: InstanceId| {
            let mut scopes = Vec::new();
            let mut cursor = Some(from);
            while let Some(id) = cursor {
                if let Some(&scope) = map.scope_by_id.get(&id) {
                    scopes.push(scope);
                }
                cursor = arena.get(id).and_then(|node| node.parent);
            }
            scopes
        };
        for index in 0..map.scopes.len() {
            map.scopes[index].scopes = chain(&map, map.scopes[index].id);
        }
        for (reading, layout) in layouts().enumerate() {
            let component = &layout.component;
            if !component.focus.focusable || !component.interactable || !layout.shown() {
                continue;
            }
            if map.by_id.contains_key(&layout.instance_id) {
                continue;
            }
            let scopes = chain(&map, layout.instance_id);
            map.by_id.insert(layout.instance_id, map.stops.len());
            map.stops.push(FocusStop {
                chosen: component.focus.chosen(),
                id: layout.instance_id,
                class: layout.class,
                rect: [layout.x, layout.y, layout.w, layout.h],
                order: component.focus.order,
                reading,
                next: component.focus.neighbours(),
                scopes,
            });
        }
        map.trap = map
            .scopes
            .iter()
            .enumerate()
            .rfind(|(_, scope)| scope.kind == FocusScope::Trap)
            .map(|(index, _)| index);
        map
    }

    pub fn stops(&self) -> &[FocusStop] {
        &self.stops
    }

    pub fn scope_at(&self, index: usize) -> &ScopeInfo {
        &self.scopes[index]
    }

    pub fn stop(&self, id: InstanceId) -> Option<&FocusStop> {
        self.by_id.get(&id).map(|&index| &self.stops[index])
    }

    pub fn contains(&self, id: InstanceId) -> bool {
        self.by_id.contains_key(&id)
    }

    pub fn is_empty(&self) -> bool {
        self.stops.is_empty()
    }

    pub fn scope(&self, id: InstanceId) -> Option<&ScopeInfo> {
        self.scope_by_id.get(&id).map(|&index| &self.scopes[index])
    }

    pub fn traps(&self) -> Vec<InstanceId> {
        self.scopes
            .iter()
            .filter(|scope| scope.kind == FocusScope::Trap)
            .map(|scope| scope.id)
            .collect()
    }

    pub fn top_trap(&self) -> Option<InstanceId> {
        self.trap.map(|index| self.scopes[index].id)
    }

    fn in_domain(&self, stop: &FocusStop) -> bool {
        self.trap.is_none_or(|trap| stop.scopes.contains(&trap))
    }

    pub fn may_focus(&self, id: InstanceId) -> bool {
        self.stop(id).is_some_and(|stop| self.in_domain(stop))
    }

    fn innermost(&self, stop: &FocusStop, kind: FocusScope) -> Option<usize> {
        stop.scopes.iter().copied().find(|&scope| {
            self.scopes[scope].kind == kind
                && (kind != FocusScope::Group || self.scopes[scope].id != stop.id)
        })
    }

    pub fn trail(&self, id: InstanceId) -> Option<FocusTrail> {
        let stop = self.stop(id)?;
        Some(FocusTrail {
            reading: stop.reading,
            scopes: stop
                .scopes
                .iter()
                .map(|&scope| self.scopes[scope].id)
                .collect(),
        })
    }

    fn tab_key(stop: &FocusStop) -> (i32, usize) {
        (tab_rank(stop.order), stop.reading)
    }

    pub fn tab_sequence(
        &self,
        within: Option<InstanceId>,
        remembered: &dyn Fn(InstanceId) -> Option<InstanceId>,
    ) -> Vec<InstanceId> {
        let within = within.and_then(|id| self.scope_by_id.get(&id).copied());
        let candidates: Vec<&FocusStop> = self
            .stops
            .iter()
            .filter(|stop| self.in_domain(stop))
            .filter(|stop| within.is_none_or(|scope| stop.scopes.contains(&scope)))
            .filter(|stop| stop.order >= 0)
            .collect();
        let mut chosen: HashMap<usize, InstanceId> = HashMap::new();
        let mut first: HashMap<usize, &FocusStop> = HashMap::new();
        for stop in &candidates {
            if let Some(group) = self.innermost(stop, FocusScope::Group) {
                let held = first.entry(group).or_insert(stop);
                if Self::tab_key(stop) < Self::tab_key(held) {
                    *held = stop;
                }
            }
        }
        for (&group, stop) in &first {
            let members = || {
                candidates.iter().filter(move |candidate| {
                    self.innermost(candidate, FocusScope::Group) == Some(group)
                })
            };
            let member = members()
                .filter(|candidate| candidate.chosen)
                .min_by_key(|candidate| Self::tab_key(candidate))
                .map(|candidate| candidate.id)
                .or_else(|| {
                    remembered(self.scopes[group].id)
                        .filter(|member| members().any(|candidate| candidate.id == *member))
                })
                .unwrap_or(stop.id);
            chosen.insert(group, member);
        }
        let mut sequence: Vec<&FocusStop> = candidates
            .into_iter()
            .filter(|stop| match self.innermost(stop, FocusScope::Group) {
                Some(group) => chosen.get(&group) == Some(&stop.id),
                None => true,
            })
            .collect();
        sequence.sort_by_key(|stop| Self::tab_key(stop));
        sequence.into_iter().map(|stop| stop.id).collect()
    }

    pub fn next_tab(
        &self,
        current: Option<InstanceId>,
        backward: bool,
        remembered: &dyn Fn(InstanceId) -> Option<InstanceId>,
    ) -> Option<InstanceId> {
        let sequence = self.tab_sequence(None, remembered);
        if sequence.is_empty() {
            return None;
        }
        let at = current.and_then(|current| {
            sequence.iter().position(|id| *id == current).or_else(|| {
                let stop = self.stop(current)?;
                let group = self.innermost(stop, FocusScope::Group)?;
                sequence.iter().position(|id| {
                    self.stop(*id).is_some_and(|other| {
                        self.innermost(other, FocusScope::Group) == Some(group)
                    })
                })
            })
        });
        let len = sequence.len();
        Some(match (at, backward) {
            (None, false) => sequence[0],
            (None, true) => sequence[len - 1],
            (Some(at), false) => sequence[(at + 1) % len],
            (Some(at), true) => sequence[(at + len - 1) % len],
        })
    }

    pub fn first_under(
        &self,
        arena: &InstanceArena,
        ancestor: InstanceId,
        remembered: &dyn Fn(InstanceId) -> Option<InstanceId>,
    ) -> Option<InstanceId> {
        self.tab_sequence(None, remembered)
            .into_iter()
            .find(|id| *id == ancestor || arena.is_descendant_of(*id, ancestor))
    }

    pub fn group_move(&self, current: InstanceId, key: GroupKey) -> GroupMove {
        let Some(stop) = self.stop(current) else {
            return GroupMove::NotInGroup;
        };
        let Some(group) = stop.scopes.iter().copied().find(|&scope| {
            let info = &self.scopes[scope];
            info.kind == FocusScope::Group
                && info.id != stop.id
                && info.arrow_keys != ArrowKeys::None
        }) else {
            return GroupMove::NotInGroup;
        };
        let arrows = self.scopes[group].arrow_keys;
        let members: Vec<&FocusStop> = self
            .stops
            .iter()
            .filter(|other| self.in_domain(other))
            .filter(|other| self.innermost(other, FocusScope::Group) == Some(group))
            .collect();
        let Some(at) = members.iter().position(|other| other.id == current) else {
            return GroupMove::NotInGroup;
        };
        let len = members.len();
        match key {
            GroupKey::First => GroupMove::To(members[0].id),
            GroupKey::Last => GroupMove::To(members[len - 1].id),
            GroupKey::Arrow(direction) => match arrows {
                ArrowKeys::None => GroupMove::NotInGroup,
                ArrowKeys::Horizontal | ArrowKeys::Vertical => {
                    if direction.horizontal() != (arrows == ArrowKeys::Horizontal) {
                        return GroupMove::NotInGroup;
                    }
                    let to = if direction.forward() {
                        (at + 1) % len
                    } else {
                        (at + len - 1) % len
                    };
                    GroupMove::To(members[to].id)
                }
                ArrowKeys::Both => match nearest(stop, direction, members.iter().copied()) {
                    Some(id) => GroupMove::To(id),
                    None => GroupMove::Stayed,
                },
            },
        }
    }

    pub fn spatial(
        &self,
        current: InstanceId,
        direction: Direction,
        remembered: &dyn Fn(InstanceId) -> Option<InstanceId>,
    ) -> Option<InstanceId> {
        let stop = self.stop(current)?;
        if let Some(next) = stop.next[direction.index()]
            && self.may_focus(next)
        {
            return Some(next);
        }
        let own_group = self.innermost(stop, FocusScope::Group);
        let sequence = self.tab_sequence(None, remembered);
        let candidates = sequence
            .iter()
            .filter_map(|id| self.stop(*id))
            .filter(|other| other.id != current)
            .filter(|other| {
                own_group.is_none() || self.innermost(other, FocusScope::Group) != own_group
            });
        nearest(stop, direction, candidates)
    }

    pub fn next_region(
        &self,
        current: Option<InstanceId>,
        backward: bool,
        remembered: &dyn Fn(InstanceId) -> Option<InstanceId>,
    ) -> Option<InstanceId> {
        let regions: Vec<&ScopeInfo> = self
            .scopes
            .iter()
            .filter(|scope| scope.kind == FocusScope::Region)
            .filter(|scope| self.trap.is_none_or(|trap| scope.scopes.contains(&trap)))
            .collect();
        if regions.is_empty() {
            return None;
        }
        let here = current
            .and_then(|current| self.stop(current))
            .and_then(|stop| self.innermost(stop, FocusScope::Region))
            .map(|scope| self.scopes[scope].id);
        let at = here.and_then(|here| regions.iter().position(|scope| scope.id == here));
        let len = regions.len();
        for step in 1..=len {
            let index = match (at, backward) {
                (None, false) => step - 1,
                (None, true) => len - step,
                (Some(at), false) => (at + step) % len,
                (Some(at), true) => (at + len * 2 - step) % len,
            };
            let region = regions[index];
            if Some(region.id) == here && len > 1 {
                continue;
            }
            let scope = self.scope_by_id[&region.id];
            let inside = |id: InstanceId| {
                self.stop(id)
                    .is_some_and(|stop| stop.scopes.contains(&scope) && self.in_domain(stop))
            };
            if let Some(held) = remembered(region.id).filter(|id| inside(*id)) {
                return Some(held);
            }
            if let Some(first) = self
                .tab_sequence(Some(region.id), remembered)
                .into_iter()
                .find(|id| *id != region.id)
            {
                return Some(first);
            }
            if self.may_focus(region.id) {
                return Some(region.id);
            }
        }
        None
    }

    pub fn repair(
        &self,
        trail: &FocusTrail,
        remembered: &dyn Fn(InstanceId) -> Option<InstanceId>,
    ) -> Option<InstanceId> {
        let scopes = trail
            .scopes
            .iter()
            .filter(|scope| self.scope_by_id.contains_key(scope))
            .map(|scope| Some(*scope))
            .chain([None]);
        for scope in scopes {
            let mut in_reading: Vec<&FocusStop> = self
                .tab_sequence(scope, remembered)
                .iter()
                .filter_map(|id| self.stop(*id))
                .collect();
            in_reading.sort_by_key(|stop| stop.reading);
            if let Some(stop) = in_reading
                .iter()
                .find(|stop| stop.reading >= trail.reading)
                .or_else(|| in_reading.last())
            {
                return Some(stop.id);
            }
        }
        None
    }

    pub fn scroll_chain(
        arena: &InstanceArena,
        layers: &[&[GuiLayoutRect]],
        id: InstanceId,
    ) -> Vec<(InstanceId, [f32; 4])> {
        let mut chain = Vec::new();
        let mut cursor = arena.get(id).and_then(|node| node.parent);
        while let Some(at) = cursor {
            let Some(node) = arena.get(at) else { break };
            if node.class == ClassId::ScrollingFrame
                && let Some(layout) = layers
                    .iter()
                    .flat_map(|layer| layer.iter())
                    .find(|layout| layout.instance_id == at)
            {
                chain.push((at, [layout.x, layout.y, layout.w, layout.h]));
            }
            cursor = node.parent;
        }
        chain
    }
}

fn nearest<'a>(
    from: &FocusStop,
    direction: Direction,
    candidates: impl Iterator<Item = &'a FocusStop>,
) -> Option<InstanceId> {
    let (cx, cy) = center(from.rect);
    let mut best: Option<(f32, InstanceId)> = None;
    for candidate in candidates {
        if candidate.id == from.id {
            continue;
        }
        let (x, y) = center(candidate.rect);
        let (along, across, overlap) = match direction {
            Direction::Left => (
                cx - x,
                (y - cy).abs(),
                spans_overlap(from.rect, candidate.rect, 1),
            ),
            Direction::Right => (
                x - cx,
                (y - cy).abs(),
                spans_overlap(from.rect, candidate.rect, 1),
            ),
            Direction::Up => (
                cy - y,
                (x - cx).abs(),
                spans_overlap(from.rect, candidate.rect, 0),
            ),
            Direction::Down => (
                y - cy,
                (x - cx).abs(),
                spans_overlap(from.rect, candidate.rect, 0),
            ),
        };
        if along <= 0.5 {
            continue;
        }
        let score = along
            + if overlap {
                across * 0.25
            } else {
                across * 2.0 + 10_000.0
            };
        if best.is_none_or(|(held, _)| score < held) {
            best = Some((score, candidate.id));
        }
    }
    best.map(|(_, id)| id)
}

fn spans_overlap(a: [f32; 4], b: [f32; 4], axis: usize) -> bool {
    let (a0, a1) = (a[axis], a[axis] + a[axis + 2]);
    let (b0, b1) = (b[axis], b[axis] + b[axis + 2]);
    a0 < b1 && b0 < a1
}

pub fn scroll_into_view(
    rect: [f32; 4],
    frames: &[(InstanceId, [f32; 4])],
) -> Vec<(InstanceId, [f32; 2])> {
    let mut rect = rect;
    let mut moves = Vec::new();
    for &(frame, view) in frames {
        let mut delta = [0.0f32; 2];
        for axis in 0..2 {
            let (start, size) = (rect[axis], rect[axis + 2]);
            let (view_start, view_size) = (view[axis], view[axis + 2]);
            if size >= view_size || start < view_start {
                delta[axis] = start - view_start;
            } else if start + size > view_start + view_size {
                delta[axis] = start + size - (view_start + view_size);
            }
        }
        if delta != [0.0, 0.0] {
            moves.push((frame, delta));
            rect[0] -= delta[0];
            rect[1] -= delta[1];
        }
    }
    moves
}

#[cfg(test)]
mod tests;
