use std::collections::{HashMap, HashSet};
use std::sync::Arc;

use asterune_game_core::gui::{
    self, Flow, GuiClipRect, GuiLayoutKind, GuiLayoutRect, GuiObjectKind, gui_box_model,
    scroll_canvas,
};
use asterune_game_core::instance::object::ComponentKind;
use asterune_game_core::instance::{ClassId, InstanceArena, InstanceComponent, InstanceId};
use asterune_game_core::reflection::UDimValue;
use serde_json::{Value, json};

use super::EditorScene;
use crate::editor_view::gui_gizmo::{
    self, GuiBox, GuiDrag, GuiDragOutcome, GuiElement, GuiHandle, HANDLE_REACH, OwnerFocus,
    SNAP_REACH, SnapLines,
};
use crate::editor_view::gui_overlay::{
    InstanceRef, OverlayBox, OverlayFocus, OverlayGrid, OverlayHandle, OverlayHandleKind,
    OverlayHover, OverlayItem, OverlayLayout, OverlayModel, OverlayReadout, OverlayTurn,
};
use crate::render::{GuiInteraction, GuiRenderData, gui_input};

#[derive(Clone, Debug, PartialEq)]
pub struct GuiDrop {
    pub parent: InstanceId,
    pub at: [f32; 2],
    pub extent: [f32; 2],
    pub scale: f32,
    pub rotation: f32,
    pub order: Option<(Vec<(InstanceId, i32)>, i32)>,
}

impl GuiDrop {
    pub fn to_json(&self) -> Value {
        json!({
            "parent": self.parent,
            "at": self.at,
            "extent": self.extent,
            "scale": self.scale,
            "rotation": self.rotation,
            "order": self.order.as_ref().map(|(changed, new)| json!({
                "children": changed.iter().map(|(id, order)| json!([id, order])).collect::<Vec<_>>(),
                "new": new,
            })),
        })
    }

    pub fn from_json(value: &Value) -> Option<Self> {
        let pair = |name: &str| -> Option<[f32; 2]> {
            let items = value.get(name)?.as_array()?;
            Some([
                items.first()?.as_f64()? as f32,
                items.get(1)?.as_f64()? as f32,
            ])
        };
        let number = |name: &str, or: f32| {
            value
                .get(name)
                .and_then(Value::as_f64)
                .map_or(or, |n| n as f32)
        };
        let order = value
            .get("order")
            .filter(|order| !order.is_null())
            .and_then(|order| {
                let children = order
                    .get("children")?
                    .as_array()?
                    .iter()
                    .filter_map(|entry| {
                        let entry = entry.as_array()?;
                        Some((entry.first()?.as_u64()?, entry.get(1)?.as_i64()? as i32))
                    })
                    .collect();
                Some((children, order.get("new")?.as_i64()? as i32))
            });
        Some(Self {
            parent: value.get("parent")?.as_u64()?,
            at: pair("at")?,
            extent: pair("extent").unwrap_or_default(),
            scale: number("scale", 1.0),
            rotation: number("rotation", 0.0),
            order,
        })
    }

    pub fn position(&self, size: [UDimValue; 2], anchor: [f32; 2]) -> [UDimValue; 2] {
        let scale = if self.scale > 1e-4 { self.scale } else { 1.0 };
        let pixels = [
            size[0].scale * self.extent[0] + size[0].offset as f32 * scale,
            size[1].scale * self.extent[1] + size[1].offset as f32 * scale,
        ];
        let anchored = gui_gizmo::turned(
            [pixels[0] * anchor[0], pixels[1] * anchor[1]],
            -self.rotation,
        );
        let at = [
            self.at[0] + anchored[0] - pixels[0] * 0.5,
            self.at[1] + anchored[1] - pixels[1] * 0.5,
        ];
        at.map(|value| UDimValue {
            scale: 0.0,
            offset: (value / scale).round() as i32,
        })
    }
}

pub(crate) struct GuiCanvas {
    layers: Vec<Arc<Vec<GuiLayoutRect>>>,
    index: HashMap<InstanceId, (usize, usize)>,
    screens: HashMap<InstanceId, GuiClipRect>,
}

impl GuiCanvas {
    fn rect(&self, id: InstanceId) -> Option<&GuiLayoutRect> {
        let (layer, at) = *self.index.get(&id)?;
        self.layers.get(layer)?.get(at)
    }

    fn layers(&self) -> Vec<&[GuiLayoutRect]> {
        self.layers.iter().map(|layer| layer.as_slice()).collect()
    }
}

pub(super) type CanvasKey = (u64, u64, (u32, u32), u32);

#[derive(Default)]
pub(super) struct ScreenGuiCache {
    canvas: Option<(CanvasKey, Arc<GuiCanvas>)>,
    frame: Option<(CanvasKey, GuiRenderData)>,
}

fn rect_of(rect: GuiClipRect, by: f32) -> [f32; 4] {
    [rect.x / by, rect.y / by, rect.w / by, rect.h / by]
}

fn turned(rect: GuiClipRect, rotation: f32, by: f32) -> [f32; 5] {
    [rect.x / by, rect.y / by, rect.w / by, rect.h / by, rotation]
}

fn turn_of(owner: &GuiBox, by: f32) -> OverlayTurn {
    OverlayTurn {
        pivot: [owner.pivot[0] / by, owner.pivot[1] / by],
        rotation: owner.rotation,
    }
}

fn layout_box(rect: &GuiLayoutRect) -> GuiClipRect {
    match &rect.component.scrolling {
        Some(scrolling) => scroll_canvas(rect.rect(), scrolling),
        None => rect.rect(),
    }
}

fn line_of(line: [f32; 4], by: f32) -> [f32; 4] {
    line.map(|value| value / by)
}

fn instance(id: InstanceId) -> InstanceRef {
    InstanceRef(id)
}

fn flow_name(flow: Flow) -> &'static str {
    match flow {
        Flow::Row => "Row",
        Flow::Column => "Column",
        Flow::RowReverse => "RowReverse",
        Flow::ColumnReverse => "ColumnReverse",
        Flow::Grid => "Grid",
        Flow::Pages => "Pages",
    }
}

fn drawn(arena: &InstanceArena, rect: &GuiLayoutRect) -> bool {
    let component = &rect.component;
    if rect.opacity <= 0.001 {
        return false;
    }
    if component.background_transparency < 0.999 {
        return true;
    }
    if !matches!(
        component.kind,
        GuiObjectKind::Frame | GuiObjectKind::ScrollingFrame
    ) {
        return true;
    }
    arena
        .gui_components(rect.instance_id)
        .is_some_and(|components| {
            components.iter().any(|layer| {
                matches!(
                    layer.kind,
                    GuiLayoutKind::Stroke
                        | GuiLayoutKind::Shadow
                        | GuiLayoutKind::Backdrop
                        | GuiLayoutKind::Effect
                ) && layer.enabled
            })
        })
}

fn inherited_scale(arena: &InstanceArena, id: InstanceId) -> f32 {
    let mut scale = 1.0;
    let mut cursor = arena.get(id).and_then(|node| node.parent);
    while let Some(parent) = cursor {
        if let Some(layer) = arena
            .gui_components(parent)
            .and_then(|components| components.get(GuiLayoutKind::Scale))
        {
            scale *= layer.scale.max(0.0);
        }
        cursor = arena.get(parent).and_then(|node| node.parent);
    }
    scale
}

fn gui_parent(canvas: &GuiCanvas, arena: &InstanceArena, id: InstanceId) -> Option<InstanceId> {
    let mut cursor = arena.get(id)?.parent;
    while let Some(parent) = cursor {
        if canvas.screens.contains_key(&parent) || canvas.rect(parent).is_some() {
            return Some(parent);
        }
        cursor = arena.get(parent)?.parent;
    }
    None
}

impl EditorScene {
    pub fn set_gui_zoom(&mut self, zoom: f32) {
        let zoom = if zoom.is_finite() {
            zoom.clamp(0.25, 8.0)
        } else {
            1.0
        };
        if zoom != self.gui_zoom {
            self.gui_zoom = zoom;
        }
    }

    fn canvas_key(&self) -> Option<CanvasKey> {
        let world = self.world.as_ref()?;
        let (width, height) = self.camera.size();
        let zoom = self.gui_zoom;
        Some((
            self.revision,
            world.instances().global_mutation_revision(),
            (
                ((width as f32) * zoom).round().max(1.0) as u32,
                ((height as f32) * zoom).round().max(1.0) as u32,
            ),
            zoom.to_bits(),
        ))
    }

    pub fn document_revision(&self) -> (u64, u64) {
        (
            self.revision,
            self.world
                .as_ref()
                .map_or(0, |world| world.instances().global_mutation_revision()),
        )
    }

    pub(crate) fn gui_canvas(&self) -> Option<Arc<GuiCanvas>> {
        if !self.guis {
            return None;
        }
        let key = self.canvas_key()?;
        let mut cache = self.screen_guis.borrow_mut();
        if let Some((kept, canvas)) = &cache.canvas
            && *kept == key
        {
            return Some(canvas.clone());
        }
        let world = self.world.as_ref()?;
        let arena = world.instances();
        let inset = world
            .data_model
            .get_service(ClassId::UI)
            .and_then(|id| arena.get(id))
            .and_then(|node| match &node.component {
                InstanceComponent::UI(service) => Some((
                    service.gui_inset[0],
                    service.gui_inset[1],
                    service.gui_inset[2],
                    service.gui_inset[3],
                )),
                _ => None,
            })
            .unwrap_or_default();
        let world_root = world.world_root_id();
        let mut roots: Vec<InstanceId> = arena
            .component_ids(asterune_game_core::instance::ComponentClass::Gui)
            .iter()
            .copied()
            .filter(|id| {
                arena
                    .get(*id)
                    .is_some_and(|node| node.class == ClassId::ScreenGui)
            })
            .filter(|id| arena.is_descendant_of(*id, world_root))
            .collect();
        roots.sort_by_key(|id| {
            (
                arena
                    .get(*id)
                    .and_then(|node| node.gui_layer())
                    .map_or(0, |layer| layer.display_order),
                *id,
            )
        });
        let layers: Vec<Arc<Vec<GuiLayoutRect>>> = roots
            .iter()
            .map(|root| gui::resolve_gui_layout_screen(arena, *root, key.2, inset))
            .filter(|layer| !layer.is_empty())
            .collect();
        let mut index = HashMap::new();
        for (layer, rects) in layers.iter().enumerate() {
            for (at, rect) in rects.iter().enumerate() {
                index.insert(rect.instance_id, (layer, at));
            }
        }
        let screens = roots
            .iter()
            .filter_map(|id| Some((*id, gui::screen_canvas(arena, *id, key.2, inset)?.0)))
            .collect();
        let canvas = Arc::new(GuiCanvas {
            layers,
            index,
            screens,
        });
        cache.canvas = Some((key, canvas.clone()));
        Some(canvas)
    }

    pub fn screen_gui_frame(&self) -> Option<(GuiRenderData, f32)> {
        let canvas = self.gui_canvas()?;
        if canvas.layers.is_empty() {
            return None;
        }
        let key = self.canvas_key()?;
        {
            let cache = self.screen_guis.borrow();
            if let Some((kept, frame)) = &cache.frame
                && *kept == key
            {
                return Some((frame.clone(), self.gui_zoom));
            }
        }
        let world = self.world.as_ref()?;
        let frame = GuiRenderData::from_screen_layers_and_world_layouts(
            world.instances(),
            &canvas.layers(),
            &[],
            GuiInteraction::default(),
        );
        self.screen_guis.borrow_mut().frame = Some((key, frame.clone()));
        Some((frame, self.gui_zoom))
    }

    pub fn gui_element_at(&self, x: f32, y: f32) -> Option<InstanceId> {
        if self.player_view {
            return None;
        }
        let canvas = self.gui_canvas()?;
        let world = self.world.as_ref()?;
        let arena = world.instances();
        let point = (x * self.gui_zoom, y * self.gui_zoom);
        gui_input::element_at(&canvas.layers(), point, |rect| {
            self.selected.contains(&rect.instance_id) || drawn(arena, rect)
        })
        .map(|rect| rect.instance_id)
    }

    pub fn gui_drop(&self, x: f32, y: f32) -> Option<GuiDrop> {
        let canvas = self.gui_canvas()?;
        let world = self.world.as_ref()?;
        let arena = world.instances();
        let point = [x * self.gui_zoom, y * self.gui_zoom];
        let parent = match gui_input::element_at(&canvas.layers(), (point[0], point[1]), |_| true) {
            Some(rect) => rect.instance_id,
            None => *canvas
                .screens
                .keys()
                .filter(|id| {
                    arena
                        .get(**id)
                        .and_then(|node| node.gui_layer())
                        .is_some_and(|layer| layer.enabled)
                })
                .max_by_key(|id| {
                    let order = arena
                        .get(**id)
                        .and_then(|node| node.gui_layer())
                        .map_or(0, |layer| layer.display_order);
                    (order, std::cmp::Reverse(**id))
                })?,
        };
        let (content, placed, rotation) = self.parent_box(&canvas, arena, parent, true)?;
        let pivot = canvas
            .rect(parent)
            .map_or(point, |rect| gui_gizmo::centre(rect.rect()));
        let own = gui_gizmo::turned([point[0] - pivot[0], point[1] - pivot[1]], -rotation);
        let scale = inherited_scale(arena, parent)
            * arena
                .gui_components(parent)
                .and_then(|components| components.get(GuiLayoutKind::Scale))
                .map_or(1.0, |layer| layer.scale.max(0.0));
        let order = placed
            .then(|| {
                let owner = self.gui_box(&canvas, parent)?;
                let (index, _) = owner.insertion(point, None)?;
                Some(owner.orders_with_new_at(index))
            })
            .flatten();
        Some(GuiDrop {
            parent,
            at: [pivot[0] + own[0] - content.x, pivot[1] + own[1] - content.y],
            extent: [content.w, content.h],
            scale,
            rotation,
            order,
        })
    }

    pub fn gui_in_screen_rect(&self, rect: [f32; 4]) -> Vec<InstanceId> {
        if self.player_view {
            return Vec::new();
        }
        let (Some(canvas), Some(world)) = (self.gui_canvas(), self.world.as_ref()) else {
            return Vec::new();
        };
        let arena = world.instances();
        let by = self.gui_zoom;
        let (left, top) = (
            rect[0].min(rect[0] + rect[2]) * by,
            rect[1].min(rect[1] + rect[3]) * by,
        );
        let (right, bottom) = (
            rect[0].max(rect[0] + rect[2]) * by,
            rect[1].max(rect[1] + rect[3]) * by,
        );
        if right - left < 1.0 || bottom - top < 1.0 {
            return Vec::new();
        }
        let caught: Vec<InstanceId> = canvas
            .layers
            .iter()
            .flat_map(|layer| layer.iter())
            .filter(|laid| laid.visible && laid.w > 0.0 && laid.h > 0.0 && drawn(arena, laid))
            .filter(|laid| {
                let shown = gui_gizmo::bounds(laid.rect(), laid.rotation_degrees);
                shown.x >= left
                    && shown.y >= top
                    && shown.x + shown.w <= right
                    && shown.y + shown.h <= bottom
            })
            .map(|laid| laid.instance_id)
            .collect();
        caught
            .iter()
            .copied()
            .filter(|id| {
                !caught
                    .iter()
                    .any(|other| other != id && arena.is_descendant_of(*id, *other))
            })
            .collect()
    }

    fn gui_elements(&self, canvas: &GuiCanvas, ids: &[InstanceId]) -> Vec<GuiElement> {
        let Some(world) = self.world.as_ref() else {
            return Vec::new();
        };
        let arena = world.instances();
        ids.iter()
            .filter_map(|id| {
                let rect = canvas.rect(*id)?;
                let node = arena.get(*id)?;
                let InstanceComponent::GuiObject(component) = &node.component else {
                    return None;
                };
                let (parent, placed, parent_rotation) = self.parent_box(
                    canvas,
                    arena,
                    gui_parent(canvas, arena, *id)?,
                    component.layout.is_in_flow(),
                )?;
                Some(GuiElement {
                    id: *id,
                    rect: rect.rect(),
                    position: component.position,
                    size: component.size,
                    anchor: component.anchor_point,
                    parent,
                    placed,
                    layout_order: component.layout_order,
                    scale: inherited_scale(arena, *id),
                    own_scale: arena
                        .gui_components(*id)
                        .and_then(|components| components.get(GuiLayoutKind::Scale))
                        .map_or(1.0, |layer| layer.scale.max(0.0)),
                    rotation: rect.rotation_degrees,
                    parent_rotation,
                })
            })
            .collect()
    }

    fn parent_box(
        &self,
        canvas: &GuiCanvas,
        arena: &InstanceArena,
        parent: InstanceId,
        in_flow: bool,
    ) -> Option<(GuiClipRect, bool, f32)> {
        if let Some(screen) = canvas.screens.get(&parent) {
            return Some((*screen, false, 0.0));
        }
        let rect = canvas.rect(parent)?;
        let laid = layout_box(rect);
        let model = gui_box_model(arena, parent, laid);
        Some((
            model.content(laid),
            in_flow && model.flow.is_some_and(|flow| flow != Flow::Pages),
            rect.rotation_degrees,
        ))
    }

    fn gui_box(&self, canvas: &GuiCanvas, id: InstanceId) -> Option<GuiBox> {
        let world = self.world.as_ref()?;
        let arena = world.instances();
        let laid = canvas.rect(id)?;
        let rotation = laid.rotation_degrees;
        let pivot = gui_gizmo::centre(laid.rect());
        let rect = layout_box(laid);
        let model = gui_box_model(arena, id, rect);
        let components = arena.gui_components(id);
        let padding = components
            .and_then(|components| components.get(GuiLayoutKind::Padding))
            .map(|padding| {
                [
                    padding.padding_left,
                    padding.padding_top,
                    padding.padding_right,
                    padding.padding_bottom,
                ]
            });
        let layout = components.and_then(|components| components.get(GuiLayoutKind::Layout));
        let mut children: Vec<(InstanceId, GuiClipRect, i32)> = arena
            .child_ids(id)
            .iter()
            .filter_map(|child| {
                let node = arena.get(*child)?;
                let InstanceComponent::GuiObject(component) = &node.component else {
                    return None;
                };
                if !component.visible || !component.layout.is_in_flow() {
                    return None;
                }
                let drawn = canvas.rect(*child)?.rect();
                let at = gui_gizmo::centre(drawn);
                let turned = gui_gizmo::turned([at[0] - pivot[0], at[1] - pivot[1]], -rotation);
                let own = GuiClipRect {
                    x: pivot[0] + turned[0] - drawn.w * 0.5,
                    y: pivot[1] + turned[1] - drawn.h * 0.5,
                    ..drawn
                };
                Some((*child, own, component.layout_order))
            })
            .collect();
        children.sort_by_key(|(_, _, order)| *order);
        Some(GuiBox {
            id,
            rect,
            model,
            padding,
            gap: layout.map(|layout| layout.gap),
            cell_padding: layout.map(|layout| layout.cell_padding),
            children: if model.flow.is_some() {
                children
            } else {
                Vec::new()
            },
            rotation,
            pivot,
        })
    }

    fn gui_focus(&self, id: InstanceId) -> Option<OwnerFocus> {
        self.component_focus.iter().find_map(|(owner, kind)| {
            (*owner == id)
                .then_some(match kind {
                    ComponentKind::Padding => Some(OwnerFocus::Padding),
                    ComponentKind::Layout => Some(OwnerFocus::Layout),
                    _ => None,
                })
                .flatten()
        })
    }

    fn gui_primary(&self, canvas: &GuiCanvas) -> Option<(GuiElement, GuiBox, Option<OwnerFocus>)> {
        let first = self
            .gui_elements(canvas, &self.selected)
            .into_iter()
            .next()?;
        let owner = self.gui_box(canvas, first.id)?;
        let focus = self.gui_focus(first.id);
        Some((first, owner, focus))
    }

    pub fn gui_handle_at(&self, x: f32, y: f32) -> Option<GuiHandle> {
        if self.player_view {
            return None;
        }
        let canvas = self.gui_canvas()?;
        let (first, owner, focus) = self.gui_primary(&canvas)?;
        let point = [x * self.gui_zoom, y * self.gui_zoom];
        let reach = HANDLE_REACH * self.gui_zoom;
        crate::editor_view::gui_gizmo::handle_at(
            Some(&first),
            focus.map(|focus| (&owner, focus)),
            point,
            reach,
        )
    }

    pub fn gui_begin(
        &self,
        handle: GuiHandle,
        hit: Option<InstanceId>,
        x: f32,
        y: f32,
    ) -> Option<GuiDrag> {
        let canvas = self.gui_canvas()?;
        let world = self.world.as_ref()?;
        let arena = world.instances();
        let mut items = self.gui_elements(&canvas, &self.selected);
        if handle == GuiHandle::Move {
            let hit = hit.filter(|hit| items.iter().any(|item| item.id == *hit))?;
            let chosen: HashSet<InstanceId> = items.iter().map(|item| item.id).collect();
            let outermost = |id: InstanceId| {
                let mut found = id;
                let mut cursor = arena.get(id).and_then(|node| node.parent);
                while let Some(at) = cursor {
                    if chosen.contains(&at) {
                        found = at;
                    }
                    cursor = arena.get(at).and_then(|node| node.parent);
                }
                found
            };
            items.retain(|item| outermost(item.id) == item.id);
            let hit = outermost(hit);
            if let Some(at) = items.iter().position(|item| item.id == hit) {
                items.swap(0, at);
            }
        }
        let first = items.first()?.clone();
        let owner = match handle {
            GuiHandle::Move if first.placed => {
                let parent = gui_parent(&canvas, arena, first.id)?;
                Some(self.gui_box(&canvas, parent)?)
            }
            GuiHandle::Move => None,
            _ if GuiHandle::RESIZE.contains(&handle) => None,
            _ => Some(self.gui_box(&canvas, first.id)?),
        };
        let snaps = self.gui_snaps(&canvas, arena, &first, &items);
        Some(GuiDrag {
            handle,
            items,
            owner,
            start: [x * self.gui_zoom, y * self.gui_zoom],
            snaps,
        })
    }

    /// Snaps to the parent's box, the other drawn elements that do not move with `first`,
    /// and the pixel grid in an upright parent.
    fn gui_snaps(
        &self,
        canvas: &GuiCanvas,
        arena: &InstanceArena,
        first: &GuiElement,
        items: &[GuiElement],
    ) -> SnapLines {
        let mut snaps = SnapLines::default();
        let parent = gui_parent(canvas, arena, first.id);
        if first.parent_rotation == 0.0 {
            snaps.add_box(first.parent);
            if self.gui_grid >= 1.0 {
                snaps.grid = Some((self.gui_grid, [first.parent.x, first.parent.y]));
            }
        }
        for screen in canvas.screens.values() {
            snaps.add_box(*screen);
        }
        let moving: Vec<InstanceId> = items.iter().map(|item| item.id).collect();
        let moves = |id: InstanceId| {
            moving
                .iter()
                .any(|moved| *moved == id || arena.is_descendant_of(id, *moved))
        };
        for layer in &canvas.layers {
            for rect in layer.iter() {
                let id = rect.instance_id;
                if !rect.visible || rect.w <= 0.0 || rect.h <= 0.0 || moves(id) {
                    continue;
                }
                if Some(id) == parent || drawn(arena, rect) {
                    snaps.add_box(gui_gizmo::bounds(rect.rect(), rect.rotation_degrees));
                }
            }
        }
        snaps
    }

    pub fn gui_handle_cursor(&self, handle: GuiHandle) -> &'static str {
        let rotation = self
            .gui_canvas()
            .and_then(|canvas| Some(canvas.rect(*self.selected.first()?)?.rotation_degrees))
            .unwrap_or(0.0);
        handle.cursor_turned(rotation)
    }

    pub fn set_gui_grid(&mut self, step: f32) {
        self.gui_grid = if step.is_finite() { step.max(0.0) } else { 0.0 };
    }

    pub fn gui_drag(
        &self,
        drag: &GuiDrag,
        x: f32,
        y: f32,
        snap: bool,
        even: bool,
    ) -> GuiDragOutcome {
        drag.at(
            [x * self.gui_zoom, y * self.gui_zoom],
            snap,
            even,
            SNAP_REACH * self.gui_zoom,
        )
    }

    pub fn gui_overlay(
        &self,
        pointer: Option<(f32, f32)>,
        drag: Option<(&GuiDrag, &GuiDragOutcome)>,
    ) -> Option<OverlayModel> {
        let canvas = self
            .gui_canvas()
            .filter(|canvas| !self.player_view && !canvas.layers.is_empty())?;
        let world = self.world.as_ref()?;
        let arena = world.instances();
        let by = self.gui_zoom;
        let name = |id: InstanceId| {
            arena
                .get(id)
                .map(|node| node.name.to_string())
                .unwrap_or_default()
        };
        let class = |id: InstanceId| {
            arena
                .get(id)
                .map(|node| node.class.name())
                .unwrap_or_default()
        };
        let elements = self.gui_elements(&canvas, &self.selected);
        let items: Vec<OverlayItem> = elements
            .iter()
            .enumerate()
            .map(|(at, item)| OverlayItem {
                id: instance(item.id),
                rect: turned(item.rect, item.rotation, by),
                bounds: rect_of(item.bounds(), by),
                primary: at == 0,
                placed: item.placed,
                name: name(item.id),
                size: [item.rect.w.round(), item.rect.h.round()],
            })
            .collect();
        let primary = elements.first();
        let owner = primary.and_then(|first| self.gui_box(&canvas, first.id));
        let focus = primary.and_then(|first| self.gui_focus(first.id));
        let handles: Vec<OverlayHandle> = match (primary, &owner, focus) {
            (Some(_), Some(owner), Some(OwnerFocus::Padding)) => GuiHandle::PADDING
                .into_iter()
                .filter(|_| owner.padding.is_some())
                .filter_map(|handle| {
                    let [x, y] = owner.drawn(owner.padding_point(handle)?);
                    Some(OverlayHandle {
                        name: handle.name().to_owned(),
                        kind: OverlayHandleKind::Padding,
                        x: x / by,
                        y: y / by,
                        rotation: owner.rotation,
                        vertical: None,
                    })
                })
                .collect(),
            (Some(_), Some(owner), Some(OwnerFocus::Layout)) => owner
                .gaps()
                .into_iter()
                .map(|(handle, rect)| {
                    let [x, y] = owner.drawn(gui_gizmo::centre(rect));
                    OverlayHandle {
                        name: handle.name().to_owned(),
                        kind: if handle == GuiHandle::RowGap {
                            OverlayHandleKind::RowGap
                        } else {
                            OverlayHandleKind::Gap
                        },
                        x: x / by,
                        y: y / by,
                        rotation: owner.rotation,
                        vertical: Some(
                            matches!(owner.model.flow, Some(Flow::Column | Flow::ColumnReverse))
                                || handle == GuiHandle::RowGap,
                        ),
                    }
                })
                .collect(),
            (Some(first), _, _) => GuiHandle::RESIZE
                .into_iter()
                .map(|handle| {
                    let [x, y] = first.drawn(handle.resize_point(first.rect));
                    OverlayHandle {
                        name: handle.name().to_owned(),
                        kind: OverlayHandleKind::Resize,
                        x: x / by,
                        y: y / by,
                        rotation: first.rotation,
                        vertical: None,
                    }
                })
                .collect(),
            _ => Vec::new(),
        };
        let box_model = owner
            .as_ref()
            .filter(|owner| owner.padding.is_some() || owner.model.flow.is_some())
            .map(|owner| {
                let [left, top, right, bottom] = owner.model.padding;
                OverlayBox {
                    id: instance(owner.id),
                    rect: rect_of(owner.rect, by),
                    content: rect_of(owner.content(), by),
                    padding: [left.round(), top.round(), right.round(), bottom.round()],
                    has_padding: owner.padding.is_some(),
                    flow: owner.model.flow.map(|flow| flow_name(flow).to_owned()),
                    gap: owner.model.gap[0].round(),
                    row_gap: owner.model.gap[1].round(),
                    gaps: owner
                        .gaps()
                        .into_iter()
                        .map(|(_, rect)| rect_of(rect, by))
                        .collect(),
                    children: owner
                        .children
                        .iter()
                        .map(|(_, rect, _)| rect_of(*rect, by))
                        .collect(),
                    turn: turn_of(owner, by),
                    focus: focus.map(|focus| match focus {
                        OwnerFocus::Padding => OverlayFocus::Padding,
                        OwnerFocus::Layout => OverlayFocus::Layout,
                    }),
                }
            });
        let hovered = match self.tree_hover {
            Some((id, None)) if canvas.rect(id).is_some() => Some(id),
            _ => pointer.and_then(|(x, y)| self.gui_element_at(x, y)),
        }
        .filter(|id| !self.selected.contains(id));
        let hover = hovered
            .and_then(|id| canvas.rect(id))
            .map(|rect| OverlayHover {
                id: instance(rect.instance_id),
                rect: turned(rect.rect(), rect.rotation_degrees, by),
                name: name(rect.instance_id),
                class: class(rect.instance_id).to_owned(),
            });
        let (guides, insert, readout, parent, grid) = match drag {
            Some((drag, outcome)) => {
                let parent = drag
                    .owner
                    .as_ref()
                    .filter(|_| drag.handle == GuiHandle::Move)
                    .map(|owner| OverlayLayout {
                        rect: rect_of(owner.rect, by),
                        content: rect_of(owner.content(), by),
                        gaps: owner
                            .gaps()
                            .into_iter()
                            .map(|(_, rect)| rect_of(rect, by))
                            .collect(),
                        turn: turn_of(owner, by),
                    });
                let grid = drag
                    .snaps
                    .grid
                    .filter(|_| {
                        drag.handle == GuiHandle::Move || GuiHandle::RESIZE.contains(&drag.handle)
                    })
                    .zip(drag.items.first())
                    .filter(|(_, first)| !first.placed)
                    .map(|((step, origin), first)| OverlayGrid {
                        step: step / by,
                        origin: [origin[0] / by, origin[1] / by],
                        within: rect_of(first.parent, by),
                    });
                (
                    outcome
                        .guides
                        .iter()
                        .map(|line| line_of(*line, by))
                        .collect(),
                    outcome.insert.map(|line| line_of(line, by)),
                    outcome.readout.map(OverlayReadout::from),
                    parent,
                    grid,
                )
            }
            None => (Vec::new(), None, None, None, None),
        };
        Some(OverlayModel {
            items,
            handles,
            owner: box_model,
            hover,
            guides,
            insert,
            readout,
            layout_parent: parent,
            grid,
            dragging: drag.map(|(drag, _)| drag.handle.name().to_owned()),
        })
    }
}
