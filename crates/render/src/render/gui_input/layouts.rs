use std::sync::Arc;

use asterune_runtime::gui::{GuiLayoutRect, resolve_gui_layout_screen};
use asterune_runtime::instance::{ClassId, InstanceArena, InstanceId};

#[cfg(test)]
use crate::render::gui_input::state::catches_pointer_at;
#[cfg(test)]
use crate::render::gui_input::state::takes_input;

#[cfg(test)]
fn hit_test_active(gui_rects: &[GuiLayoutRect], point: (f32, f32)) -> Option<&GuiLayoutRect> {
    gui_rects
        .iter()
        .rev()
        .find(|rect| catches_pointer_at(rect, point) && takes_input(rect))
}

pub(super) fn point_in_layout(rect: &GuiLayoutRect, point: (f32, f32)) -> bool {
    if !rect.clip.contains([point.0, point.1]) {
        return false;
    }
    let point = match rect.transform.map(|moved| moved.inverse()) {
        None => point,
        Some(Some(back)) => {
            let [x, y] = back.apply([point.0, point.1]);
            (x, y)
        }
        Some(None) => return false,
    };
    let point = if rect.rotation_degrees == 0.0 {
        point
    } else {
        let center = (rect.x + rect.w * 0.5, rect.y + rect.h * 0.5);
        rotate_around(point, center, -rect.rotation_degrees.to_radians())
    };
    point_in_rect(rect.x, rect.y, rect.w, rect.h, point)
}

fn point_in_rect(x: f32, y: f32, w: f32, h: f32, point: (f32, f32)) -> bool {
    point.0 >= x && point.1 >= y && point.0 <= x + w && point.1 <= y + h
}

fn rotate_around(point: (f32, f32), origin: (f32, f32), radians: f32) -> (f32, f32) {
    let offset = (point.0 - origin.0, point.1 - origin.1);
    let (sin, cos) = radians.sin_cos();
    (
        origin.0 + offset.0 * cos - offset.1 * sin,
        origin.1 + offset.0 * sin + offset.1 * cos,
    )
}

pub(super) fn signal_position(point: (f32, f32)) -> (i32, i32) {
    (point.0 as i32, point.1 as i32)
}

pub fn collect_gui_layouts(
    arena: &InstanceArena,
    viewport: (u32, u32),
    gui_inset: (f32, f32, f32, f32),
) -> Vec<GuiLayoutRect> {
    collect_gui_layout_layers(arena, viewport, gui_inset)
        .iter()
        .flat_map(|layer| layer.iter().cloned())
        .collect()
}

pub fn collect_gui_layout_layers(
    arena: &InstanceArena,
    viewport: (u32, u32),
    gui_inset: (f32, f32, f32, f32),
) -> Vec<Arc<Vec<GuiLayoutRect>>> {
    screen_roots(arena)
        .into_iter()
        .filter(|root| screen_is_renderable(arena, *root))
        .map(|root| resolve_gui_layout_screen(arena, root, viewport, gui_inset))
        .filter(|layer| !layer.is_empty())
        .collect()
}

fn screen_roots(arena: &InstanceArena) -> Vec<InstanceId> {
    let mut roots = arena.gui_special_ids().screens.clone();
    roots.sort_by_key(|id| {
        arena
            .get(*id)
            .and_then(|node| node.gui_layer())
            .map_or(0, |layer| layer.display_order)
    });
    roots
}

fn screen_is_renderable(arena: &InstanceArena, screen_id: InstanceId) -> bool {
    let mut parent = arena.get(screen_id).and_then(|node| node.parent);
    while let Some(id) = parent {
        let Some(node) = arena.get(id) else {
            return false;
        };
        if matches!(node.class, ClassId::PlayerUI | ClassId::EngineUI) {
            return true;
        }
        if node.class == ClassId::ScreenGui {
            return false;
        }
        parent = node.parent;
    }
    false
}

#[cfg(test)]
mod tests;
