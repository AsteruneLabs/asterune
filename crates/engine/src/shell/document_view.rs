use asterune_game_core::instance::{EdgeKey, InstanceArena, InstanceId};
use asterune_game_core::{Payload, enums};
use serde_json::{Value, json};

use crate::editor_view::camera::FlyDirection;
use crate::editor_view::gizmo::paint::Guide;
use crate::editor_view::gizmo::{self, EditorTransform, GizmoHandle, GizmoTool, Reach};
use crate::editor_view::gui_gizmo::{GuiDrag, GuiDragOutcome, GuiHandle, GuiWrite};
use crate::editor_view::gui_overlay::GuiOverlay;
use crate::editor_view::{Course, EditorAxis, EditorScene, EditorViewPreset, GizmoShow};
use crate::render::{Gfx, TerrainBrushOverlay, TerrainRegionOverlay};

const REACH: (f32, f32) = (14.0, 48.0);

fn floor_reach(distance: f32) -> f32 {
    distance * 4.0 + 256.0
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) struct Hole {
    pub id: u64,
    pub rect: [f32; 4],
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(super) enum Gesture {
    Look,
    Orbit,
    Pan,
    Dolly,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) struct InFlight {
    kind: Gesture,
    last: (f32, f32),
    from: (f32, f32),
}

pub(super) struct DocumentView {
    scene: EditorScene,
    hole: Option<Hole>,
    opening: bool,
    gesture: Option<InFlight>,
    pointer: (f32, f32),
    selected: Vec<InstanceId>,
    selected_set: std::collections::HashSet<InstanceId>,
    selection_serial: u64,
    select_groups: bool,
    drilling: bool,
    grab: Option<Grab>,
    gizmo_dirty: bool,
    gui_drag: Option<(GuiDrag, GuiDragOutcome)>,
    gui_merge: std::cell::RefCell<Option<GuiMerge>>,
    world_views: std::cell::RefCell<super::edit_world_views::EditWorldViews>,
}

struct GuiMerge {
    interface: crate::render::GuiRenderData,
    document: crate::render::GuiRenderData,
    hole: [f32; 4],
    merged: crate::render::GuiRenderData,
}

#[derive(Clone, Debug)]
struct Grab {
    point: glam::Vec3,
    offset: glam::Vec3,
    size: glam::Vec3,
    anchor: glam::Vec3,
    parts: Vec<gizmo::PartTransform>,
    ignore: std::collections::HashSet<InstanceId>,
}

impl DocumentView {
    pub(super) fn new() -> Self {
        Self {
            scene: EditorScene::new(),
            hole: None,
            opening: false,
            gesture: None,
            pointer: (0.0, 0.0),
            selected: Vec::new(),
            selected_set: Default::default(),
            selection_serial: 0,
            select_groups: true,
            drilling: false,
            grab: None,
            gizmo_dirty: false,
            gui_drag: None,
            gui_merge: Default::default(),
            world_views: Default::default(),
        }
    }

    pub(super) fn world_views(
        &self,
    ) -> std::cell::RefMut<'_, super::edit_world_views::EditWorldViews> {
        self.world_views.borrow_mut()
    }

    pub(super) fn with_screen_guis(
        &self,
        gui: &crate::render::GuiRenderData,
        covered: bool,
    ) -> crate::render::GuiRenderData {
        let Some(hole) = self.hole.filter(|_| self.has_document() && !covered) else {
            return gui.clone();
        };
        let rig = self.rig_layer(hole.rect);
        let Some((document, zoom)) = self.scene.screen_gui_frame() else {
            return match rig {
                Some(layer) => layer.under(gui),
                None => gui.clone(),
            };
        };
        if let Some(layer) = rig {
            return document
                .placed(1.0 / zoom, hole.rect)
                .under(&layer)
                .under(gui);
        }
        if let Some(kept) = self.gui_merge.borrow().as_ref()
            && kept.hole == hole.rect
            && kept.interface.shares_lists(gui)
            && kept.document.shares_lists(&document)
        {
            return kept.merged.clone();
        }
        let merged = document.placed(1.0 / zoom, hole.rect).under(gui);
        *self.gui_merge.borrow_mut() = Some(GuiMerge {
            interface: gui.clone(),
            document,
            hole: hole.rect,
            merged: merged.clone(),
        });
        merged
    }

    fn rig_layer(&self, hole: [f32; 4]) -> Option<crate::render::GuiRenderData> {
        use crate::editor_view::{EditorScene, composition_guides, rig_preview_layer};
        if self.scene.piloted_rig().is_some() {
            let mut quads = Vec::new();
            composition_guides(hole, &mut quads);
            let mut layer = crate::render::GuiRenderData::default();
            layer.quads = quads.into();
            return Some(layer);
        }
        let rig = self.scene.previewed_rig()?;
        let [x, y, w, h] = EditorScene::rig_preview_rect(hole[2], hole[3])?;
        let view = self
            .scene
            .rig_preview_view(rig, (w.round() as u32, h.round() as u32))?;
        Some(rig_preview_layer(view, [hole[0] + x, hole[1] + y, w, h]))
    }

    fn rig_preview_value(&self) -> Value {
        let Some(rig) = self.scene.previewed_rig() else {
            return Value::Null;
        };
        let (width, height) = self.scene.size();
        let Some([x, y, w, h]) =
            crate::editor_view::EditorScene::rig_preview_rect(width as f32, height as f32)
        else {
            return Value::Null;
        };
        json!({ "id": rig, "name": self.instance_name(rig), "x": x, "y": y, "width": w, "height": h })
    }

    fn name_tags(&self, limit: usize) -> Value {
        let Some(world) = self.scene.world() else {
            return json!([]);
        };
        let camera = self.scene.camera_ref();
        let eye = camera.eye();
        let (width, height) = camera.size();
        let mut tags: Vec<(f32, Value)> = world
            .objects()
            .filter_map(|(id, _)| {
                let (pose, size) = world.object_box(id)?;
                let top = pose.position + glam::Vec3::Y * (size.y * 0.5);
                let [x, y] = camera.world_to_screen(top)?;
                let inside = (0.0..width as f32).contains(&x) && (0.0..height as f32).contains(&y);
                inside.then(|| {
                    let name = world
                        .instances()
                        .get(id)
                        .map(|node| node.name.clone())
                        .unwrap_or_default();
                    (
                        eye.distance_squared(top),
                        json!({ "id": id, "name": name, "x": x, "y": y }),
                    )
                })
            })
            .collect();
        tags.sort_by(|a, b| a.0.total_cmp(&b.0));
        json!(
            tags.into_iter()
                .take(limit.min(256))
                .map(|(_, tag)| tag)
                .collect::<Vec<_>>()
        )
    }

    fn curve_place(&self, payload: &Value) -> Value {
        let from = payload
            .get("from")
            .and_then(Value::as_array)
            .and_then(|axes| {
                let axes: Vec<f32> = axes
                    .iter()
                    .filter_map(|axis| axis.as_f64().map(|axis| axis as f32))
                    .collect();
                (axes.len() == 3).then(|| glam::Vec3::new(axes[0], axes[1], axes[2]))
            });
        let (Some(from), Some((x, y))) = (from, self.local(delta(payload))) else {
            return Value::Null;
        };
        let Some((origin, direction)) = self.scene.screen_ray(x, y) else {
            return Value::Null;
        };
        let level = payload.text("plane").unwrap_or("ground") == "ground";
        let facing = (self.scene.camera_ref().eye() - from).normalize_or(glam::Vec3::Y);
        let normal = if level && direction.y.abs() > 0.15 {
            glam::Vec3::Y
        } else {
            facing
        };
        let denominator = direction.dot(normal);
        if denominator.abs() < 1e-5 {
            return Value::Null;
        }
        let t = (from - origin).dot(normal) / denominator;
        if t <= 0.0 {
            return Value::Null;
        }
        json!((origin + direction * t).to_array())
    }

    fn look_targets(&self) -> Value {
        let Some(world) = self.scene.world() else {
            return json!([]);
        };
        let root = world.world_root_id();
        let arena = world.instances();
        let targets: Vec<Value> = arena
            .iter()
            .filter(|node| arena.is_descendant_of(node.id, root))
            .filter_map(|node| {
                let kind = if matches!(
                    node.component,
                    asterune_game_core::instance::InstanceComponent::Camera(_)
                ) {
                    "camera"
                } else if world.object(node.id).is_some_and(|object| {
                    object.has(asterune_game_core::instance::object::ComponentKind::CameraRig)
                }) {
                    "rig"
                } else {
                    return None;
                };
                Some(json!({ "id": node.id, "name": node.name, "kind": kind }))
            })
            .take(64)
            .collect();
        json!(targets)
    }

    fn instance_name(&self, id: InstanceId) -> String {
        self.scene
            .world()
            .and_then(|world| world.instances().get(id).map(|node| node.name.clone()))
            .unwrap_or_default()
    }

    fn pilot_edit(&mut self) -> Value {
        use asterune_game_core::world::RigWrite;
        let Some((rig, writes)) = self.scene.pilot_writes() else {
            return Value::Null;
        };
        let writes: Vec<Value> = writes
            .into_iter()
            .map(|(name, value)| {
                let value = match value {
                    RigWrite::Number(number) => json!(number),
                    RigWrite::Vector(v) => json!([v.x, v.y, v.z]),
                };
                json!({ "name": name, "value": value })
            })
            .collect();
        json!({ "id": rig, "writes": writes })
    }

    pub(super) fn set_gui_zoom(&mut self, zoom: f32) {
        self.scene.set_gui_zoom(zoom);
    }

    pub(super) fn scene(&self) -> &EditorScene {
        &self.scene
    }

    pub(super) fn update_transforms(
        &mut self,
        gfx: &Gfx,
        transforms: Vec<asterune_game_core::DocumentTransform>,
    ) {
        self.scene.update_transforms(gfx, transforms);
    }

    pub(super) fn set_ghosts(&mut self, ghosts: Vec<asterune_game_core::DocumentGhost>) {
        self.scene.set_ghosts(ghosts);
    }

    pub(super) fn set_paths(&mut self, paths: Vec<asterune_game_core::DocumentPath>) {
        self.scene.set_paths(paths);
    }

    pub(super) fn apply_terrain(&mut self, delta: asterune_game_core::DocumentTerrain) {
        self.scene.apply_terrain(delta);
    }

    pub(super) fn sync_terrain(&mut self, gfx: &Gfx, dt: f32) -> bool {
        let changed = self.scene.sync_terrain(gfx, dt);
        let people_moved = self.scene.sync_people(gfx);
        let pictures_pending = self.scene.sync_pictures(gfx);
        let lods_pending = self.scene.sync_lods(gfx);
        let lods_swapped = self.scene.take_lods_swapped();
        let lights_pending = self.scene.sync_light_textures(gfx);
        changed
            || people_moved
            || pictures_pending
            || lods_pending
            || lods_swapped
            || lights_pending
            || self.scene.sky_pending()
            || self.scene.fog_textures_pending()
            || self
                .scene
                .terrain()
                .is_some_and(|terrain| terrain.brush().is_some())
    }

    pub(super) fn set_covered(&mut self, gfx: &mut Gfx, covered: bool) {
        self.scene.set_covered(gfx, covered);
    }

    pub(super) fn advance(&mut self, dt: f32) -> bool {
        self.scene.advance(dt)
    }

    pub(super) fn navigating(&self) -> bool {
        self.gesture.is_some()
    }

    pub(super) fn set_fly_key(&mut self, direction: FlyDirection, pressed: bool) {
        self.scene.camera_mut().set_fly_key(direction, pressed);
    }

    pub(super) fn release_fly_keys(&mut self) {
        self.scene.camera_mut().release_fly_keys();
    }

    pub(super) fn set_fly_modifiers(&mut self, boost: bool, crawl: bool) {
        self.scene.camera_mut().set_boost(boost);
        self.scene.camera_mut().set_crawl(crawl);
    }

    pub(super) fn hole(&self) -> Option<Hole> {
        self.hole
    }

    pub(super) fn set_opening(&mut self, opening: bool) {
        self.opening = opening;
    }

    pub(super) fn has_document(&self) -> bool {
        self.scene.has_document()
    }

    pub(super) fn upload_again(&mut self, gfx: &Gfx) {
        self.scene.upload_again(gfx);
        self.world_views.get_mut().forget();
    }

    pub(super) fn load(
        &mut self,
        gfx: &Gfx,
        scene: asterune_game_core::DocumentScene,
    ) -> anyhow::Result<()> {
        let frame = scene.frame;
        self.scene.set_scene(gfx, scene)?;
        self.scene.set_selected(self.selected.iter().copied());
        if frame {
            self.scene.frame_opened();
        }
        Ok(())
    }

    pub(super) fn set_selected(&mut self, selected: Vec<InstanceId>) -> bool {
        if self.selected == selected {
            return false;
        }
        self.scene.set_selected(selected.iter().copied());
        self.selected_set = selected.iter().copied().collect();
        self.selected = selected;
        self.selection_serial += 1;
        true
    }

    pub(super) fn set_hole(&mut self, hole: Option<Hole>) {
        self.hole = hole;
        if let Some(hole) = hole {
            self.scene
                .set_size(hole.rect[2].max(1.0) as u32, hole.rect[3].max(1.0) as u32);
        }
    }

    pub(super) fn is_hole(&self, id: Option<u64>) -> bool {
        match (self.hole, id) {
            (Some(hole), Some(id)) => hole.id == id,
            _ => false,
        }
    }

    fn local(&self, (x, y): (f32, f32)) -> Option<(f32, f32)> {
        let hole = self.hole?;
        Some((x - hole.rect[0], y - hole.rect[1]))
    }

    pub(super) fn press_picks(&self, position: (f32, f32)) -> bool {
        !self
            .local(position)
            .is_some_and(|(x, y)| self.scene.gizmo_pick(x, y).is_some())
            && self.gui_handle_at(position).is_none()
    }

    pub(super) fn note_pointer(&mut self, position: (f32, f32)) {
        self.pointer = position;
    }

    pub(super) fn pick_entity(&self, position: (f32, f32)) -> Option<Value> {
        let (x, y) = self.local(position)?;
        let (entity, _) = self.scene.pick_entity(x, y)?;
        let seen = self.scene.inspect_entity(entity)?;
        Some(self.inspection_json(seen))
    }

    fn inspection_json(&self, seen: asterune_game_core::entities::EntityInspection) -> Value {
        let owner = seen.owner;
        let mut value = serde_json::to_value(seen).unwrap_or(Value::Null);
        if let (Some(owner), Some(world)) = (owner, self.scene.world())
            && let Some(node) = world.instances().get(owner)
        {
            value["ownerName"] = json!(node.name);
            value["ownerClass"] = json!(node.class.name());
        }
        value
    }

    pub(super) fn mark_entity(&mut self, picked: Option<&Value>) {
        let mark = picked.and_then(|seen| {
            let bounds = seen.get("bounds")?;
            let vector = |key: &str| -> Option<Vec<f32>> {
                bounds
                    .get(key)?
                    .as_array()?
                    .iter()
                    .map(|v| v.as_f64().map(|v| v as f32))
                    .collect()
            };
            let (centre, rotation, size) =
                (vector("centre")?, vector("rotation")?, vector("size")?);
            (centre.len() == 3 && rotation.len() == 4 && size.len() == 3).then(|| {
                (
                    glam::Vec3::from_slice(&centre),
                    glam::Quat::from_slice(&rotation).normalize(),
                    glam::Vec3::from_slice(&size),
                )
            })
        });
        self.scene.set_entity_mark(mark);
    }

    pub(super) fn pick(&self, position: (f32, f32)) -> Option<InstanceId> {
        let (x, y) = self.local(position)?;
        self.gui_at(x, y).or_else(|| self.scene.pick(x, y))
    }

    fn gui_at(&self, x: f32, y: f32) -> Option<InstanceId> {
        let hole = self.hole?;
        if x < 0.0 || y < 0.0 || x > hole.rect[2] || y > hole.rect[3] {
            return None;
        }
        self.scene.gui_element_at(x, y)
    }

    fn gui_handle_at(&self, position: (f32, f32)) -> Option<GuiHandle> {
        let hole = self.hole?;
        let (x, y) = self.local(position)?;
        if x < 0.0 || y < 0.0 || x > hole.rect[2] || y > hole.rect[3] {
            return None;
        }
        self.scene.gui_handle_at(x, y)
    }

    pub(super) fn is_inside_hole(&self, id: Option<u64>, arena: &InstanceArena) -> bool {
        let Some(hole) = self.hole else {
            return false;
        };
        let mut current = id;
        for _ in 0..64 {
            let Some(node) = current else {
                return false;
            };
            if node == hole.id {
                return true;
            }
            current = arena.get(node).and_then(|node| node.parent);
        }
        false
    }

    pub(super) fn begin_gesture(&mut self, gesture: Gesture, position: (f32, f32)) {
        self.gesture = Some(InFlight {
            kind: gesture,
            last: position,
            from: position,
        });
    }

    pub(super) fn drag_to(&mut self, position: (f32, f32)) -> bool {
        let Some(flight) = self.gesture else {
            return false;
        };
        let delta = (position.0 - flight.last.0, position.1 - flight.last.1);
        self.gesture = Some(InFlight {
            last: position,
            ..flight
        });
        self.pointer = position;
        match flight.kind {
            Gesture::Look => self.scene.look(delta.0, delta.1),
            Gesture::Orbit => self.scene.orbit(delta.0, delta.1),
            Gesture::Pan => self.scene.pan(delta.0, delta.1),
            Gesture::Dolly => self.scene.zoom(delta.1 * 4.0),
        }
        true
    }

    pub(super) fn end_gesture(&mut self) -> Option<(Gesture, f32)> {
        let flight = self.gesture.take()?;
        let (dx, dy) = (
            self.pointer.0 - flight.from.0,
            self.pointer.1 - flight.from.1,
        );
        Some((flight.kind, (dx * dx + dy * dy).sqrt()))
    }

    pub(super) fn zoom(&mut self, lines: f32) {
        match self.local(self.pointer) {
            Some((x, y)) => self.scene.zoom_at(-lines * 90.0, x, y),
            None => self.scene.zoom(-lines * 90.0),
        }
    }

    pub(super) fn nudge_fly_speed(&mut self, lines: f32) {
        self.scene.camera_mut().nudge_fly_speed(lines);
    }

    fn begin_surface_drag(&mut self, position: (f32, f32)) -> bool {
        self.grab = None;
        let Some((x, y)) = self.local(position) else {
            return false;
        };
        let parts = self.scene.selection_parts();
        if parts.is_empty() {
            return false;
        }
        let Some([minimum, maximum]) = self.scene.selection_bounds() else {
            return false;
        };
        let Some(anchor) = self.scene.primary_anchor() else {
            return false;
        };
        let centre = (minimum + maximum) * 0.5;
        let ignore: std::collections::HashSet<InstanceId> = parts.iter().copied().collect();
        let grabbed = self
            .scene
            .raycast_excluding(x, y, &std::collections::HashSet::new())
            .filter(|hit| hit.part.is_some_and(|part| ignore.contains(&part)));
        let point = grabbed.map_or(centre, |hit| hit.point);
        self.grab = Some(Grab {
            point,
            offset: centre - point,
            size: maximum - minimum,
            anchor,
            parts: self.frozen_parts(&parts),
            ignore,
        });
        true
    }

    fn frozen_parts(&self, ids: &[InstanceId]) -> Vec<gizmo::PartTransform> {
        ids.iter()
            .filter_map(|id| {
                let transform = self.scene.part_transform(*id)?;
                Some(gizmo::PartTransform { id: *id, transform })
            })
            .collect()
    }

    fn surface_drag(&self, payload: &Value) -> Result<Value, String> {
        let Some(grab) = self.grab.as_ref() else {
            return Ok(Value::Null);
        };
        let (window_x, window_y) = delta(payload);
        let Some((x, y)) = self.local((window_x, window_y)) else {
            return Ok(Value::Null);
        };
        let snap = payload.number("snap").unwrap_or_default() as f32;
        let anchored = grab.point + grab.offset;
        let Some((centre, normal)) = self.resting_place(
            x,
            y,
            grab.size,
            grab.offset,
            snap,
            &grab.ignore,
            Some(anchored),
        ) else {
            return Ok(Value::Null);
        };
        let shift = centre - (grab.point + grab.offset);
        let edits: Vec<Value> = grab
            .parts
            .iter()
            .map(|part| {
                let moved = glam::Vec3::from_array(part.transform.position) + shift;
                json!({ "id": part.id, "position": moved.to_array() })
            })
            .collect();
        Ok(json!({
            "position": (grab.anchor + shift).to_array(),
            "normal": normal.to_array(),
            "edits": edits,
            "amount": shift.length(),
        }))
    }

    fn collision_reach(
        &self,
        tool: GizmoTool,
        origin: EditorTransform,
        parts: &[gizmo::PartTransform],
        first: glam::Vec3,
        second: Option<glam::Vec3>,
        amount: f32,
        secondary: f32,
    ) -> Reach {
        if tool == GizmoTool::Rotate {
            return Reach::unlimited();
        }
        let Some((minimum, maximum)) = frozen_bounds(origin, parts) else {
            return Reach::unlimited();
        };
        let ignore: std::collections::HashSet<InstanceId> =
            parts.iter().map(|part| part.id).collect();
        let centre = (minimum + maximum) * 0.5;
        let half = (maximum - minimum) * 0.5;
        let along = |direction: glam::Vec3, travel: f32| -> f32 {
            if travel.abs() < 1e-6 {
                return f32::INFINITY;
            }
            let heading = if travel < 0.0 { -direction } else { direction };
            match tool {
                GizmoTool::Scale => {
                    if travel < 0.0 {
                        return f32::INFINITY;
                    }
                    let face = centre + heading * half.dot(heading.abs());
                    self.scene
                        .sweep_limit(face, flatten(half, heading), heading, &ignore)
                }
                _ => self.scene.sweep_limit(centre, half, heading, &ignore),
            }
        };
        Reach {
            first: along(first, amount),
            second: second.map_or(f32::INFINITY, |second| along(second, secondary)),
        }
    }

    fn end_surface_drag(&mut self) {
        self.grab = None;
    }

    fn resting_place(
        &self,
        x: f32,
        y: f32,
        size: glam::Vec3,
        offset: glam::Vec3,
        snap: f32,
        ignore: &std::collections::HashSet<InstanceId>,
        through: Option<glam::Vec3>,
    ) -> Option<(glam::Vec3, glam::Vec3)> {
        let (surface, normal) = match self.scene.raycast_excluding(x, y, ignore) {
            Some(hit) => (hit.point, hit.normal),
            None => match self.ground_point(x, y) {
                Some(point) => (point, glam::Vec3::Y),
                None => (
                    match through.and_then(|through| self.view_plane_point(x, y, through)) {
                        Some(point) => point,
                        None => self.in_front(),
                    },
                    glam::Vec3::Y,
                ),
            },
        };
        Some((
            gizmo::rest_on_surface(surface, normal, size, snap, offset),
            normal,
        ))
    }

    fn view_plane_point(&self, x: f32, y: f32, through: glam::Vec3) -> Option<glam::Vec3> {
        let (origin, direction) = self.scene.screen_ray(x, y)?;
        let (right, up) = self.scene.screen_axes();
        let normal = right.cross(up);
        let denominator = direction.dot(normal);
        if denominator.abs() < 1e-6 {
            return None;
        }
        let distance = (through - origin).dot(normal) / denominator;
        (distance > 0.0).then(|| origin + direction * distance)
    }

    fn ground_point(&self, x: f32, y: f32) -> Option<glam::Vec3> {
        let (origin, direction) = self.scene.screen_ray(x, y)?;
        if direction.y.abs() < 1e-4 {
            return None;
        }
        let distance = -origin.y / direction.y;
        (distance > 0.0 && distance <= floor_reach(self.scene.camera_ref().distance()))
            .then(|| origin + direction * distance)
    }

    fn in_front(&self) -> glam::Vec3 {
        let camera = self.scene.camera_ref();
        let (_, _, forward) = camera.basis();
        camera.eye() + forward * camera.distance().clamp(REACH.0, REACH.1)
    }

    fn placement(&self, _payload: &Value) -> Value {
        let Some(hole) = self.hole else {
            return Value::Null;
        };
        let (x, y) = match self.local(self.pointer) {
            Some((x, y)) if x >= 0.0 && y >= 0.0 && x <= hole.rect[2] && y <= hole.rect[3] => {
                (x, y)
            }
            _ => (hole.rect[2] * 0.5, hole.rect[3] * 0.5),
        };
        let ignore = std::collections::HashSet::new();
        let (point, normal) = match self.scene.raycast_excluding(x, y, &ignore) {
            Some(hit) => (hit.point, hit.normal),
            None => match self.ground_point(x, y) {
                Some(point) => (point, glam::Vec3::Y),
                None => (self.in_front(), glam::Vec3::Y),
            },
        };
        json!({
            "point": point.to_array(),
            "normal": normal.to_array(),
        })
    }

    pub(super) fn invoke(&mut self, method: &str, payload: &Value) -> Result<Value, String> {
        match method {
            "state" => Ok(self.state()),
            "gizmo" => Ok(self.gizmo(payload)),
            "showGizmo" => Ok(self.show_gizmo(payload)),
            "gizmoPick" => {
                let (x, y) = delta(payload);
                Ok(self
                    .local((x, y))
                    .and_then(|(x, y)| self.scene.gizmo_pick(x, y))
                    .map_or(Value::Null, |handle| json!(handle.name())))
            }
            "markersKey" => {
                use std::hash::{Hash, Hasher};
                let mut hasher = std::collections::hash_map::DefaultHasher::new();
                let hovered = self.scene.hovered();
                for (id, icon, [x, y]) in self.scene.marker_positions() {
                    (id, icon, (x + 0.5).floor() as i32, (y + 0.5).floor() as i32)
                        .hash(&mut hasher);
                    (self.selected_set.contains(&id), hovered == Some(id)).hash(&mut hasher);
                }
                Ok(json!(format!("{:016x}", hasher.finish())))
            }
            "markers" => Ok(Value::Array(
                self.scene
                    .marker_positions()
                    .into_iter()
                    .map(|(id, icon, [x, y])| {
                        json!({
                            "id": id,
                            "icon": icon,
                            "x": x,
                            "y": y,
                            "selected": self.selected_set.contains(&id),
                            "hovered": self.scene.hovered() == Some(id),
                        })
                    })
                    .collect(),
            )),
            "gizmoDrag" => self.gizmo_drag(payload),
            "guiHandleAt" => {
                let (x, y) = delta(payload);
                Ok(self
                    .gui_handle_at((x, y))
                    .map_or(Value::Null, |handle| json!({ "name": handle.name(), "cursor": self.scene.gui_handle_cursor(handle) })))
            }
            "guiBegin" => {
                let handle = payload
                    .text("handle")
                    .and_then(GuiHandle::parse)
                    .ok_or_else(|| "guiBegin expects a handle".to_owned())?;
                let (x, y) = delta(payload);
                let Some((x, y)) = self.local((x, y)) else {
                    return Ok(json!(false));
                };
                let drag = self.scene.gui_begin(handle, payload.uint("hit"), x, y);
                let began = drag.is_some();
                self.gui_drag = drag.map(|drag| (drag, GuiDragOutcome::default()));
                Ok(json!(began))
            }
            "guiDrag" => {
                let (x, y) = delta(payload);
                let (Some((drag, _)), Some((x, y))) = (self.gui_drag.take(), self.local((x, y)))
                else {
                    return Ok(Value::Null);
                };
                let outcome = self.scene.gui_drag(
                    &drag,
                    x,
                    y,
                    payload.boolean("snap").unwrap_or(true),
                    payload.flag("even"),
                );
                let answer = json!({
                    "edits": outcome.edits.iter().map(|edit| {
                        let mut row = json!({ "id": edit.id });
                        match &edit.write {
                            GuiWrite::UDim2(name, [x, y]) => {
                                row["name"] = json!(name);
                                row["udim2"] = json!([x.scale, x.offset, y.scale, y.offset]);
                            }
                            GuiWrite::UDim(name, value) => {
                                row["name"] = json!(name);
                                row["udim"] = json!([value.scale, value.offset]);
                            }
                            GuiWrite::Int(name, value) => {
                                row["name"] = json!(name);
                                row["int"] = json!(value);
                            }
                        }
                        row
                    }).collect::<Vec<_>>(),
                });
                self.gui_drag = Some((drag, outcome));
                Ok(answer)
            }
            "guiDrop" => {
                let position = match (payload.number("x"), payload.number("y")) {
                    (Some(x), Some(y)) => (x as f32, y as f32),
                    _ => self.pointer,
                };
                let Some((x, y)) = self.local(position) else {
                    return Ok(Value::Null);
                };
                let hole = self.hole.map_or([0.0; 4], |hole| hole.rect);
                if x < 0.0 || y < 0.0 || x > hole[2] || y > hole[3] {
                    return Ok(Value::Null);
                }
                Ok(self
                    .scene
                    .gui_drop(x, y)
                    .map_or(Value::Null, |drop| drop.to_json()))
            }
            "guiEnd" => {
                self.gui_drag = None;
                Ok(Value::Null)
            }
            "guiOverlay" => {
                let pointer = self
                    .local(self.pointer)
                    .filter(|_| self.gesture.is_none() && self.gui_drag.is_none());
                let Some(model) = self.scene.gui_overlay(
                    pointer,
                    self.gui_drag
                        .as_ref()
                        .map(|(drag, outcome)| (drag, outcome)),
                ) else {
                    return Ok(Value::Null);
                };
                let signature = {
                    use std::hash::{Hash, Hasher};
                    let mut hasher = std::collections::hash_map::DefaultHasher::new();
                    serde_json::to_string(&model)
                        .unwrap_or_default()
                        .hash(&mut hasher);
                    format!("{:016x}", hasher.finish())
                };
                let overlay = if payload.text("since") == Some(signature.as_str()) {
                    GuiOverlay::Same
                } else {
                    GuiOverlay::Draw { signature, model }
                };
                Ok(serde_json::to_value(overlay).unwrap_or(Value::Null))
            }
            "selectionRect" => {
                let Some([min, max]) = self.scene.parts_bounds() else {
                    return Ok(Value::Null);
                };
                let camera = self.scene.camera_ref();
                let mut low = [f32::MAX; 2];
                let mut high = [f32::MIN; 2];
                for corner in 0..8 {
                    let point = glam::Vec3::new(
                        if corner & 1 == 0 { min.x } else { max.x },
                        if corner & 2 == 0 { min.y } else { max.y },
                        if corner & 4 == 0 { min.z } else { max.z },
                    );
                    if let Some([x, y]) = camera.world_to_screen(point) {
                        low = [low[0].min(x), low[1].min(y)];
                        high = [high[0].max(x), high[1].max(y)];
                    }
                }
                if low[0] > high[0] {
                    return Ok(Value::Null);
                }
                Ok(
                    json!({ "x": low[0], "y": low[1], "width": high[0] - low[0], "height": high[1] - low[1] }),
                )
            }
            "project" => {
                let camera = self.scene.camera_ref();
                Ok(Value::Array(
                    payload
                        .array("points")
                        .map(|points| {
                            points
                                .iter()
                                .take(65_536)
                                .map(|point| {
                                    let axis = |index: usize| {
                                        point.get(index).and_then(Value::as_f64).unwrap_or(f64::NAN)
                                            as f32
                                    };
                                    let world = glam::Vec3::new(axis(0), axis(1), axis(2));
                                    if !world.is_finite() {
                                        return Value::Null;
                                    }
                                    camera
                                        .world_to_screen(world)
                                        .map_or(Value::Null, |[x, y]| json!([x, y]))
                                })
                                .collect()
                        })
                        .unwrap_or_default(),
                ))
            }
            "raycast" => {
                let (Some(origin), Some(direction)) =
                    (payload.vec3("origin"), payload.vec3("direction"))
                else {
                    return Err("raycast needs an origin and a direction".to_owned());
                };
                let reach = direction.length();
                if reach < 1e-6 {
                    return Ok(Value::Null);
                }
                let mut ignore: std::collections::HashSet<InstanceId> =
                    payload.ids("ignore").into_iter().collect();
                if payload.boolean("terrain") == Some(false)
                    && let Some(terrain) = self.scene.terrain_instance()
                {
                    ignore.insert(terrain);
                }
                Ok(
                    match self.scene.raycast_ray(
                        origin,
                        direction / reach,
                        reach.min(100_000.0),
                        &ignore,
                    ) {
                        Some(hit) => json!({
                            "id": hit.part,
                            "point": hit.point.to_array(),
                            "normal": hit.normal.to_array(),
                            "distance": hit.point.distance(origin),
                            "terrain": hit.part.is_some() && hit.part == self.scene.terrain_instance(),
                        }),
                        None => Value::Null,
                    },
                )
            }
            "lookAt" => {
                let (Some(eye), Some(focus)) = (payload.vec3("eye"), payload.vec3("focus")) else {
                    return Err("lookAt needs an eye and a focus".to_owned());
                };
                let now = payload.flag("now");
                self.scene.camera_mut().look_at(eye, focus, now);
                Ok(Value::Null)
            }
            "camera" => {
                let camera = self.scene.camera_ref();
                let (right, up, forward) = camera.basis();
                let (width, height) = camera.size();
                Ok(json!({
                    "eye": camera.eye().to_array(),
                    "focus": camera.focus().to_array(),
                    "right": right.to_array(),
                    "up": up.to_array(),
                    "forward": forward.to_array(),
                    "fieldOfView": camera.field_of_view().to_degrees(),
                    "orthographic": camera.orthographic(),
                    "distance": camera.distance(),
                    "size": [width, height],
                }))
            }
            "ray" => {
                let (x, y) = delta(payload);
                let Some((x, y)) = self.local((x, y)) else {
                    return Ok(Value::Null);
                };
                Ok(match self.scene.screen_ray(x, y) {
                    Some((origin, direction)) => json!({
                        "origin": origin.to_array(),
                        "direction": direction.to_array(),
                    }),
                    None => Value::Null,
                })
            }
            "terrainHit" => {
                let (x, y) = delta(payload);
                let Some((x, y)) = self.local((x, y)) else {
                    return Ok(Value::Null);
                };
                Ok(match self.scene.terrain_hit(x, y) {
                    Some(hit) => json!({
                        "point": hit.point.to_array(),
                        "normal": hit.normal.to_array(),
                        "material": enums::material_name(hit.material),
                        "distance": hit.distance,
                        "ground": hit.ground,
                    }),
                    None => Value::Null,
                })
            }
            "terrainRay" => {
                let (x, y) = delta(payload);
                let Some((x, y)) = self.local((x, y)) else {
                    return Ok(Value::Null);
                };
                Ok(match self.scene.screen_ray(x, y) {
                    Some((origin, direction)) => json!({
                        "origin": origin.to_array(),
                        "direction": direction.to_array(),
                    }),
                    None => Value::Null,
                })
            }
            "terrainBrush" => {
                let brush = terrain_brush(payload);
                if let Some(terrain) = self.scene.terrain_mut() {
                    terrain.set_brush(brush);
                }
                Ok(Value::Null)
            }
            "terrainRegion" => {
                let region = terrain_region(payload);
                if let Some(terrain) = self.scene.terrain_mut() {
                    terrain.set_region(region);
                }
                Ok(Value::Null)
            }
            "course" => {
                let points = payload.array("points").map(|points| {
                    points
                        .iter()
                        .filter_map(|point| {
                            let axes = point.as_array().filter(|axes| axes.len() == 3)?;
                            let axis = |at: usize| axes[at].as_f64().map(|axis| axis as f32);
                            Some(glam::Vec3::new(axis(0)?, axis(1)?, axis(2)?))
                        })
                        .collect()
                });
                self.scene.set_course(points.map(|points| Course {
                    points,
                    width: payload.float("width").unwrap_or(1.0).max(0.1),
                    color: colour(payload, "color", [0.35, 0.7, 1.0]),
                }));
                Ok(Value::Null)
            }
            "terrainFrame" => {
                let (Some(min), Some(max)) = (payload.vec3("min"), payload.vec3("max")) else {
                    return Err("terrainFrame needs a min and a max corner".to_owned());
                };
                const LEAST: f32 = 0.25;
                let side = |name: &str, open: f32| payload.float(name).unwrap_or(open);
                let sides = [side("left", 0.0).max(0.0), side("right", 1.0).min(1.0)];
                let open = sides[1] - sides[0] >= LEAST;
                let sides = if open { sides } else { [0.0, 1.0] };
                self.scene.frame_terrain(min.min(max), min.max(max), sides);
                Ok(Value::Null)
            }
            "terrainSpot" => {
                let (Some(x), Some(z)) = (payload.float("x"), payload.float("z")) else {
                    return Err("terrainSpot needs an x and a z".to_owned());
                };
                self.scene.frame_spot(x, z);
                Ok(Value::Null)
            }
            "meshStats" => Ok(match self.scene.mesh_stats() {
                Some(stats) => serde_json::to_value(stats).map_err(|error| error.to_string())?,
                None => Value::Null,
            }),
            "setForcedLod" => {
                let level = payload.uint("level").map(|level| level as usize);
                self.scene.set_forced_lod(level);
                Ok(Value::Null)
            }
            "terrainInfo" => {
                let terrain = self.scene.terrain();
                Ok(json!({
                    "chunks": terrain.map_or(0, |terrain| terrain.chunk_count()),
                    "triangles": terrain.map_or(0, |terrain| terrain.triangle_count()),
                }))
            }
            "beginDrag" => {
                let (x, y) = delta(payload);
                Ok(json!(self.begin_surface_drag((x, y))))
            }
            "dragTo" => self.surface_drag(payload),
            "endDrag" => {
                self.end_surface_drag();
                Ok(Value::Null)
            }
            "placement" => Ok(self.placement(payload)),
            "setSelectionScope" => {
                self.select_groups = payload.boolean("groups").unwrap_or(true);
                Ok(json!(self.select_groups))
            }
            "pickElement" => {
                let Some(id) = payload.uint("id") else {
                    return Ok(Value::Null);
                };
                let (x, y) = delta(payload);
                let Some((x, y)) = self.local((x, y)) else {
                    return Ok(Value::Null);
                };
                Ok(match self.scene.pick_mesh_element(id, x, y) {
                    Some(hit) => json!({
                        "face": hit.face,
                        "vertex": hit.vertex,
                        "edge": [hit.edge.0, hit.edge.1],
                        "point": hit.point.to_array(),
                    }),
                    None => Value::Null,
                })
            }
            "meshSelection" => {
                self.scene.set_mesh_selection(mesh_selection(payload));
                Ok(Value::Null)
            }
            "frameSelection" => Ok(json!(self.scene.frame_selected())),
            "frameAll" => Ok(json!(self.scene.frame_all())),
            "pickEntity" => {
                let (x, y) = delta(payload);
                Ok(self.pick_entity((x, y)).unwrap_or(Value::Null))
            }
            "inspectEntity" => {
                let entity = asterune_game_core::entities::storage::Entity {
                    index: payload.uint("index").unwrap_or(0) as u32,
                    generation: payload.uint("generation").unwrap_or(0) as u32,
                };
                Ok(self
                    .scene
                    .inspect_entity(entity)
                    .map(|seen| self.inspection_json(seen))
                    .unwrap_or(Value::Null))
            }
            "entityReport" => Ok(self
                .scene
                .entity_report()
                .and_then(|report| serde_json::to_value(report).ok())
                .unwrap_or(Value::Null)),
            "markEntity" => {
                let picked = payload.get("bounds").is_some().then_some(payload);
                self.mark_entity(picked);
                Ok(Value::Null)
            }
            "pickAt" => {
                let (x, y) = delta(payload);
                Ok(match self.pick((x, y)) {
                    Some(id) => json!(id),
                    None => Value::Null,
                })
            }
            "marquee" => {
                let read = |name: &str| payload.number(name).unwrap_or_default() as f32;
                let Some((x, y)) = self.local((read("x"), read("y"))) else {
                    return Ok(json!([] as [u64; 0]));
                };
                let rect = [x, y, read("width"), read("height")];
                let guis = self.scene.gui_in_screen_rect(rect);
                if !guis.is_empty() {
                    return Ok(json!(guis));
                }
                Ok(json!(self.scene.parts_in_screen_rect(rect)))
            }
            "setView" => {
                let name = payload
                    .text("view")
                    .ok_or_else(|| "setView expects a view".to_owned())?;
                let preset = EditorViewPreset::parse(name)
                    .ok_or_else(|| format!("{name:?} is not a camera preset"))?;
                let preset = if self.scene.camera_ref().current_preset() == Some(preset) {
                    preset.opposite()
                } else {
                    preset
                };
                self.scene.set_view_preset(preset);
                Ok(json!(view_name(preset)))
            }
            "setProjection" => {
                let orthographic = payload.flag("orthographic");
                self.scene.camera_mut().set_orthographic(orthographic);
                Ok(Value::Null)
            }
            "setRenderView" => {
                let view = payload.uint("view").unwrap_or(0) as u32;
                let known = asterune_game_core::devtools::DEBUG_VIEWS
                    .iter()
                    .any(|(id, _)| *id == view);
                if !known {
                    return Err(format!("{view} is not a render view"));
                }
                self.scene.set_render_view(view);
                Ok(json!(view))
            }
            "setGrid" => {
                let visible = payload.boolean("visible").unwrap_or(true);
                self.scene.set_grid_visible(visible);
                Ok(Value::Null)
            }
            "setMarkers" => {
                let visible = payload.boolean("visible").unwrap_or(true);
                self.scene.set_markers_visible(visible);
                Ok(Value::Null)
            }
            "pilot" => {
                let rig = payload.get("id").and_then(Value::as_u64);
                Ok(json!(self.scene.pilot(rig)))
            }
            "pilotEdit" => Ok(self.pilot_edit()),
            "setPlayerView" => {
                let on = payload.flag("on");
                self.scene.set_player_view(on);
                Ok(json!(self.scene.player_view()))
            }
            "setColliders" => {
                let visible = payload.boolean("visible").unwrap_or(false);
                self.scene.set_colliders_visible(visible);
                Ok(Value::Null)
            }
            "setTreeHover" => {
                let id = payload.get("id").and_then(Value::as_u64);
                let kind = payload
                    .text("component")
                    .and_then(asterune_game_core::instance::object::ComponentKind::from_name);
                self.scene.set_tree_hover(id.map(|id| (id, kind)));
                Ok(Value::Null)
            }
            "setShow" => {
                let name = payload.text("name").unwrap_or_default();
                if !self.scene.set_shown(name, payload.flag("on")) {
                    return Err(format!("{name} is not an overlay the Show menu knows"));
                }
                Ok(json!(self.scene.shown()))
            }
            "nameTags" => Ok(self.name_tags(payload.uint("limit").unwrap_or(64) as usize)),
            "curveHandles" => Ok(json!(
                self.scene
                    .curve_handles()
                    .into_iter()
                    .map(|handle| json!({
                        "id": handle.id,
                        "index": handle.index,
                        "part": handle.part,
                        "world": handle.world.to_array(),
                        "x": handle.screen[0],
                        "y": handle.screen[1],
                    }))
                    .collect::<Vec<_>>()
            )),
            "curvePlace" => Ok(self.curve_place(payload)),
            "look" => Ok(json!(self.scene.editor_look())),
            "lookTargets" => Ok(self.look_targets()),
            "setLook" => {
                let look: crate::editor_view::EditorLook = serde_json::from_value(payload.clone())
                    .map_err(|error| format!("setLook: {error}"))?;
                self.scene.set_editor_look(look);
                Ok(json!(self.scene.editor_look()))
            }
            "setPeople" => {
                self.scene.set_people(people_of(payload));
                Ok(Value::Null)
            }
            "setMarked" => {
                let ids = |key: &str| -> Vec<InstanceId> {
                    payload
                        .get(key)
                        .and_then(Value::as_array)
                        .map(|list| list.iter().filter_map(Value::as_u64).collect())
                        .unwrap_or_default()
                };
                self.scene.set_marked(ids("stale"), ids("derived"));
                Ok(Value::Null)
            }
            "setPoints" => {
                let visible = payload.boolean("visible").unwrap_or(false);
                self.scene.set_points_visible(visible);
                Ok(Value::Null)
            }
            "setComponentFocus" => {
                let focus = payload
                    .get("rows")
                    .and_then(Value::as_array)
                    .into_iter()
                    .flatten()
                    .filter_map(|row| {
                        let id = row.get("id")?.as_u64()?;
                        let kind = asterune_game_core::instance::object::ComponentKind::from_name(
                            row.get("name")?.as_str()?,
                        )?;
                        Some((id, kind))
                    })
                    .collect();
                self.scene.set_component_focus(focus);
                Ok(Value::Null)
            }
            "setGuiGrid" => {
                let step = payload.number("step").unwrap_or_default() as f32;
                self.scene.set_gui_grid(step);
                Ok(Value::Null)
            }
            "setGuis" => {
                let visible = payload.boolean("visible").unwrap_or(true);
                self.scene.set_guis_visible(visible);
                Ok(Value::Null)
            }
            "setFeel" => {
                let camera = self.scene.camera_mut();
                let mut feel = camera.feel();
                if let Some(rate) = payload.number("turnRate") {
                    feel.turn_rate = rate as f32;
                }
                if let Some(invert) = payload.boolean("invertY") {
                    feel.invert_pitch = invert;
                }
                if let Some(boost) = payload.number("boost") {
                    feel.boost = boost as f32;
                }
                if let Some(crawl) = payload.number("crawl") {
                    feel.crawl = crawl as f32;
                }
                if let Some(pointer) = payload.boolean("zoomToPointer") {
                    feel.zoom_to_pointer = pointer;
                }
                if let Some(degrees) = payload.number("fieldOfView") {
                    feel.field_of_view = degrees as f32;
                }
                if let Some(near) = payload.number("near") {
                    feel.near = near as f32;
                }
                if let Some(far) = payload.number("far") {
                    feel.far = (far > 0.0).then_some(far as f32);
                }
                camera.set_feel(feel);
                Ok(self.feel())
            }
            "feel" => Ok(self.feel()),
            "setSpeed" => {
                if let Some(speed) = payload.number("speed") {
                    self.scene.camera_mut().set_fly_speed(speed as f32);
                }
                if let Some(notches) = payload.number("notches") {
                    self.scene.camera_mut().nudge_fly_speed(notches as f32);
                }
                Ok(json!(self.scene.camera_ref().fly_speed()))
            }
            "zoom" => {
                let lines = payload.number("lines").unwrap_or_default() as f32;
                self.zoom(lines);
                Ok(Value::Null)
            }
            "orbit" => {
                let (dx, dy) = delta(payload);
                self.scene.orbit(dx, dy);
                Ok(Value::Null)
            }
            "pan" => {
                let (dx, dy) = delta(payload);
                self.scene.pan(dx, dy);
                Ok(Value::Null)
            }
            other => Err(format!("viewport.{other} is not a viewport operation")),
        }
    }

    fn feel(&self) -> Value {
        let feel = self.scene.camera_ref().feel();
        json!({
            "turnRate": feel.turn_rate,
            "invertY": feel.invert_pitch,
            "boost": feel.boost,
            "crawl": feel.crawl,
            "zoomToPointer": feel.zoom_to_pointer,
            "fieldOfView": feel.field_of_view,
            "near": feel.near,
            "far": feel.far.unwrap_or(0.0),
        })
    }

    fn hovered(&self) -> Option<InstanceId> {
        if self.gesture.is_some() {
            return None;
        }
        let hole = self.hole?;
        let (x, y) = self.local(self.pointer)?;
        if x < 0.0 || y < 0.0 || x > hole.rect[2] || y > hole.rect[3] {
            return None;
        }
        if self.gui_at(x, y).is_some() {
            return None;
        }
        self.scene.pick_target(x, y, self.grouping())
    }

    fn grouping(&self) -> bool {
        self.select_groups && !self.drilling
    }

    pub(super) fn set_drilling(&mut self, drilling: bool) {
        self.drilling = drilling;
    }

    pub(super) fn pick_target(&self, position: (f32, f32)) -> Option<InstanceId> {
        let (x, y) = self.local(position)?;
        self.gui_at(x, y)
            .or_else(|| self.scene.pick_target(x, y, self.grouping()))
    }

    pub(super) fn refresh_hover(&mut self, on_hole: bool) {
        let handle = if on_hole && self.gesture.is_none() {
            self.gizmo_under_pointer()
        } else {
            None
        };
        self.gizmo_dirty |= self.scene.set_gizmo_hovered(handle);
        let hovered = if handle.is_some() {
            None
        } else {
            self.hovered()
        };
        self.scene.set_hovered(hovered);
    }

    pub(super) fn gui_cursor(&self, on_hole: bool) -> Option<&'static str> {
        if let Some((drag, _)) = &self.gui_drag {
            return Some(drag.cursor());
        }
        if !on_hole || self.gesture.is_some() {
            return None;
        }
        if let Some(handle) = self.gui_handle_at(self.pointer) {
            return Some(self.scene.gui_handle_cursor(handle));
        }
        let (x, y) = self.local(self.pointer)?;
        self.gui_at(x, y)
            .filter(|id| self.selected_set.contains(id))
            .map(|_| GuiHandle::Move.cursor())
    }

    pub(super) fn gizmo_hovered(&self) -> Option<&'static str> {
        self.scene.gizmo_hovered().map(GizmoHandle::name)
    }

    fn gizmo_under_pointer(&self) -> Option<GizmoHandle> {
        let hole = self.hole?;
        let (x, y) = self.local(self.pointer)?;
        if x < 0.0 || y < 0.0 || x > hole.rect[2] || y > hole.rect[3] {
            return None;
        }
        self.scene.gizmo_pick(x, y)
    }

    pub(super) fn hovered_id(&self) -> Option<InstanceId> {
        self.scene.hovered()
    }

    pub(super) fn overlay_counts(&self) -> (usize, usize) {
        self.scene.overlay_counts()
    }

    fn state(&self) -> Value {
        let camera = self.scene.camera_ref();
        let eye = camera.eye();
        let focus = camera.focus();
        let (width, height) = self.scene.size();
        let origin = self
            .hole
            .map_or([0.0, 0.0], |hole| [hole.rect[0], hole.rect[1]]);
        json!({
            "occupied": self.scene.has_document(),
            "opening": self.opening,
            "x": origin[0],
            "y": origin[1],
            "width": width,
            "height": height,
            "camera": { "x": eye.x, "y": eye.y, "z": eye.z },
            "focus": { "x": focus.x, "y": focus.y, "z": focus.z },
            "distance": camera.distance(),
            "speed": camera.fly_speed(),
            "speedMultiplier": camera.speed_multiplier(),
            "orthographic": camera.orthographic(),
            "grid": self.scene.grid_visible(),
            "markers": self.scene.markers_visible(),
            "guis": self.scene.guis_visible(),
            "colliders": self.scene.colliders_visible(),
            "shown": self.scene.shown(),
            "points": self.scene.points_visible(),
            "marked": self.scene.marked_count(),
            "treeHover": self.scene.tree_hovered(),
            "view": camera.current_preset().map(view_name),
            "navigating": self.navigating(),
            "hover": self.scene.hovered(),
            "selectionCount": self.selected.len(),
            "selectionSerial": self.selection_serial,
            "rigPreview": self.rig_preview_value(),
            "pilot": self.scene.piloted_rig().map(|rig| json!({ "id": rig, "name": self.instance_name(rig) })),
        })
    }

    fn gizmo_value(&self, tool: GizmoTool, local_axes: bool) -> Value {
        let Some(transform) = self.scene.selected_transform() else {
            return Value::Null;
        };
        let Some(layout) = self.scene.gizmo_layout_for(tool, local_axes) else {
            return Value::Null;
        };
        let handles: Vec<Value> = layout
            .handles
            .iter()
            .map(|shape| {
                json!({
                    "id": shape.handle.name(),
                    "kind": handle_kind(shape.handle),
                    "axis": axis_of(shape.handle),
                    "freedom": shape.handle.degrees_of_freedom(),
                    "x": shape.anchor.x,
                    "y": shape.anchor.y,
                })
            })
            .collect();
        json!({
            "origin": { "x": layout.origin.x, "y": layout.origin.y },
            "arm": layout.arm,
            "position": transform.position,
            "rotation": transform.rotation,
            "size": transform.size,
            "handles": handles,
        })
    }

    fn gizmo(&self, payload: &Value) -> Value {
        let tool = payload
            .text("tool")
            .and_then(GizmoTool::parse)
            .unwrap_or(GizmoTool::Move);
        self.gizmo_value(tool, flag(payload, "localAxes"))
    }

    fn show_gizmo(&mut self, payload: &Value) -> Value {
        let show = payload
            .text("tool")
            .and_then(GizmoTool::parse)
            .map(|tool| GizmoShow {
                tool,
                local_axes: flag(payload, "localAxes"),
                held: payload.text("held").and_then(GizmoHandle::parse),
            });
        self.gizmo_dirty |= self.scene.set_gizmo(show);
        match show {
            Some(show) => self.gizmo_value(show.tool, show.local_axes),
            None => Value::Null,
        }
    }

    pub(super) fn take_gizmo_dirty(&mut self) -> bool {
        std::mem::take(&mut self.gizmo_dirty)
    }

    fn gizmo_drag(&mut self, payload: &Value) -> Result<Value, String> {
        let tool = payload
            .text("tool")
            .and_then(GizmoTool::parse)
            .ok_or_else(|| "gizmoDrag expects a tool".to_owned())?;
        let handle = payload
            .get("handle")
            .or_else(|| payload.get("axis"))
            .and_then(Value::as_str)
            .and_then(GizmoHandle::parse)
            .ok_or_else(|| "gizmoDrag expects a handle".to_owned())?;
        let local_axes = tool.local_axes(flag(payload, "localAxes"));
        let snap = payload
            .number("snap")
            .map_or_else(|| tool.default_snap(), |snap| snap as f32);
        let snap = if flag(payload, "invertSnap") {
            if snap > 0.0 { 0.0 } else { tool.default_snap() }
        } else {
            snap
        };
        let origin = EditorTransform {
            position: axes(payload, "position"),
            rotation: axes(payload, "rotation"),
            size: axes(payload, "size"),
        };
        let (dx, dy) = delta(payload);
        let start = match (payload.number("startX"), payload.number("startY")) {
            (Some(x), Some(y)) => self.local((x as f32, y as f32)),
            _ => None,
        };
        let now = start.map(|(x, y)| (x + dx, y + dy));
        let previous = payload.number("previous").unwrap_or_default() as f32;
        let screen = self.scene.screen_axes();
        let centre = glam::Vec3::from_array(origin.position);
        let (first, second) = gizmo::directions(handle, origin, local_axes, screen);
        let mut raw = None;
        let mut turn_from = None;
        let (amount, secondary) = if tool.angular() {
            let axis = gizmo::rotation_axis(handle, origin, local_axes, screen.0.cross(screen.1));
            let ring = self.scene.gizmo_layout_for(tool, local_axes).map(|layout| {
                layout.world_arm
                    * if handle == GizmoHandle::Screen {
                        gizmo::layout::VIEW_RING
                    } else {
                        1.0
                    }
            });
            let exact = match (start, now, ring) {
                (Some(start), Some(now), Some(radius)) => {
                    turn_from = self.scene.ring_point_towards(centre, axis, radius, start);
                    self.scene
                        .rotation_drag_exact(centre, axis, radius, start, now, previous)
                }
                _ => None,
            };
            match exact.or_else(|| {
                self.scene
                    .projected_rotation_drag_degrees(origin.position, axis.to_array(), dx, dy)
            }) {
                Some(amount) => {
                    raw = Some(amount);
                    (amount, 0.0)
                }
                None => return Ok(Value::Null),
            }
        } else if let Some(second) = second {
            let exact = match (start, now) {
                (Some(start), Some(now)) => self
                    .scene
                    .plane_drag_exact(centre, first, second, start, now),
                _ => None,
            };
            match exact.or_else(|| {
                self.scene.plane_drag_amounts(
                    origin.position,
                    first.to_array(),
                    second.to_array(),
                    dx,
                    dy,
                )
            }) {
                Some(pair) => pair,
                None => return Ok(Value::Null),
            }
        } else {
            let exact = match (start, now) {
                (Some(start), Some(now)) => self.scene.axis_drag_exact(centre, first, start, now),
                _ => None,
            };
            match exact.or_else(|| {
                self.scene
                    .projected_axis_drag_amount(origin.position, first.to_array(), dx, dy)
            }) {
                Some(amount) => (amount, 0.0),
                None => return Ok(Value::Null),
            }
        };
        let parts = frozen(payload);
        let holds_parts = parts.iter().all(|part| self.scene.is_part(part.id));
        let reach = if flag(payload, "collide") && holds_parts {
            self.collision_reach(tool, origin, &parts, first, second, amount, secondary)
        } else {
            Reach::unlimited()
        };
        let edit = gizmo::apply(
            tool, handle, local_axes, snap, origin, amount, secondary, screen, reach,
        );
        let guide = if tool.angular() {
            let axis = gizmo::rotation_axis(handle, origin, local_axes, screen.0.cross(screen.1));
            turn_from.map(|from| Guide::Turn {
                axis,
                from,
                degrees: edit.amount,
                radius: if handle == GizmoHandle::Screen {
                    gizmo::layout::VIEW_RING
                } else {
                    1.0
                },
            })
        } else if second.is_none() {
            Some(Guide::Slide { direction: first })
        } else {
            None
        };
        if self.scene.gizmo().is_some_and(|show| show.held.is_some()) {
            self.scene.set_gizmo_guide(guide);
            self.gizmo_dirty = true;
        }
        let edits: Vec<Value> = gizmo::distribute(origin, &edit, &parts)
            .into_iter()
            .map(|mut part| {
                if part.size.is_some()
                    && self.scene.is_terrain_stamp(part.id)
                    && let Some(position) = &mut part.position
                    && let Some(from) = parts.iter().find(|from| from.id == part.id)
                {
                    position[1] = from.transform.position[1];
                }
                json!({
                    "id": part.id,
                    "position": part.position,
                    "rotation": part.rotation,
                    "size": part.size,
                })
            })
            .collect();
        Ok(json!({
            "position": edit.position,
            "rotation": edit.rotation,
            "size": edit.size,
            "amount": edit.amount,
            "secondary": edit.secondary,
            "raw": raw,
            "edits": edits,
        }))
    }
}

fn frozen_bounds(
    origin: EditorTransform,
    parts: &[gizmo::PartTransform],
) -> Option<(glam::Vec3, glam::Vec3)> {
    if parts.is_empty() {
        return Some(gizmo::transform_aabb(origin));
    }
    let mut minimum = glam::Vec3::splat(f32::INFINITY);
    let mut maximum = glam::Vec3::splat(f32::NEG_INFINITY);
    for part in parts {
        let (low, high) = gizmo::transform_aabb(part.transform);
        minimum = minimum.min(low);
        maximum = maximum.max(high);
    }
    (minimum.is_finite() && maximum.is_finite()).then_some((minimum, maximum))
}

fn flatten(half: glam::Vec3, direction: glam::Vec3) -> glam::Vec3 {
    let weight = direction.abs();
    if weight.x >= weight.y && weight.x >= weight.z {
        glam::Vec3::new(0.0, half.y, half.z)
    } else if weight.y >= weight.z {
        glam::Vec3::new(half.x, 0.0, half.z)
    } else {
        glam::Vec3::new(half.x, half.y, 0.0)
    }
}

fn frozen(payload: &Value) -> Vec<gizmo::PartTransform> {
    payload
        .array("objects")
        .map(|parts| {
            parts
                .iter()
                .filter_map(|part| {
                    Some(gizmo::PartTransform {
                        id: part.uint("id")?,
                        transform: EditorTransform {
                            position: axes(part, "position"),
                            rotation: axes(part, "rotation"),
                            size: axes(part, "size"),
                        },
                    })
                })
                .collect()
        })
        .unwrap_or_default()
}

fn view_name(preset: EditorViewPreset) -> &'static str {
    match preset {
        EditorViewPreset::Front => "Front",
        EditorViewPreset::Back => "Back",
        EditorViewPreset::Right => "Right",
        EditorViewPreset::Left => "Left",
        EditorViewPreset::Top => "Top",
        EditorViewPreset::Bottom => "Bottom",
    }
}

fn handle_kind(handle: GizmoHandle) -> &'static str {
    match handle {
        GizmoHandle::Axis { .. } => "axis",
        GizmoHandle::Plane(_) => "plane",
        GizmoHandle::Screen => "screen",
    }
}

fn axis_of(handle: GizmoHandle) -> Option<&'static str> {
    match handle {
        GizmoHandle::Axis { axis, .. } | GizmoHandle::Plane(axis) => Some(axis_name(axis)),
        GizmoHandle::Screen => None,
    }
}

fn axis_name(axis: EditorAxis) -> &'static str {
    match axis {
        EditorAxis::X => "X",
        EditorAxis::Y => "Y",
        EditorAxis::Z => "Z",
    }
}

fn colour(payload: &Value, name: &str, fallback: [f32; 3]) -> [f32; 3] {
    payload
        .vec3(name)
        .map_or(fallback, |value| value.to_array())
}

fn terrain_brush(payload: &Value) -> Option<TerrainBrushOverlay> {
    let center = payload.vec3("center")?;
    let radius = payload.float("radius").unwrap_or(8.0).max(0.1);
    Some(TerrainBrushOverlay {
        center,
        radius,
        half_height: payload.float("halfHeight").unwrap_or(radius).max(0.1),
        shape: match payload.text("shape") {
            Some("Cube") => 1,
            Some("Cylinder") => 2,
            _ => 0,
        },
        falloff: payload.float("falloff").unwrap_or(0.3).clamp(0.0, 1.0),
        strength: payload.float("strength").unwrap_or(0.5).clamp(0.0, 1.0),
        color: colour(payload, "color", [0.35, 0.7, 1.0]),
        yaw: payload.float("yaw").unwrap_or(0.0),
        grid: flag(payload, "grid"),
        ground: flag(payload, "ground"),
    })
}

fn terrain_region(payload: &Value) -> Option<TerrainRegionOverlay> {
    let min = payload.vec3("min")?;
    let max = payload.vec3("max")?;
    let color = colour(payload, "color", [1.0, 0.72, 0.25]);
    Some(TerrainRegionOverlay {
        min: min.min(max),
        max: min.max(max),
        color: [
            color[0],
            color[1],
            color[2],
            payload.float("opacity").unwrap_or(1.0),
        ],
        level: payload.float("level").filter(|level| level.is_finite()),
    })
}

fn flag(payload: &Value, name: &str) -> bool {
    payload.flag(name)
}

fn axes(payload: &Value, name: &str) -> [f32; 3] {
    let mut out = [0.0_f32; 3];
    if let Some(values) = payload.array(name) {
        for (slot, value) in out.iter_mut().zip(values) {
            *slot = value.as_f64().unwrap_or_default() as f32;
        }
    }
    out
}

fn delta(payload: &Value) -> (f32, f32) {
    let read = |name: &str| payload.number(name).unwrap_or_default() as f32;
    (read("x"), read("y"))
}

fn mesh_selection(payload: &Value) -> Option<crate::editor_view::mesh_edit::MeshSelection> {
    use crate::editor_view::mesh_edit::{MeshElement, MeshSelection};
    let part = payload.uint("id")?;
    let numbers = |name: &str| -> Vec<u64> { payload.ids(name) };
    let edges = payload
        .array("edges")
        .map(|edges| {
            edges
                .iter()
                .filter_map(|edge| {
                    let pair = edge.as_array()?;
                    Some(EdgeKey::new(
                        pair.first()?.as_u64()? as u32,
                        pair.get(1)?.as_u64()? as u32,
                    ))
                })
                .collect()
        })
        .unwrap_or_default();
    Some(MeshSelection {
        part,
        mode: payload
            .text("mode")
            .and_then(MeshElement::parse)
            .unwrap_or_default(),
        faces: numbers("faces")
            .into_iter()
            .map(|face| face as usize)
            .collect(),
        edges,
        vertices: numbers("vertices")
            .into_iter()
            .map(|vertex| vertex as u32)
            .collect(),
    })
}

pub(crate) mod contract;
#[cfg(test)]
mod tests;

fn people_of(payload: &Value) -> Vec<crate::editor_view::PersonMark> {
    let floats = |value: &Value| -> Vec<f32> {
        value
            .as_array()
            .map(|list| {
                list.iter()
                    .filter_map(Value::as_f64)
                    .map(|x| x as f32)
                    .collect()
            })
            .unwrap_or_default()
    };
    let vec3 = |value: &Value| {
        let values = floats(value);
        (values.len() == 3).then(|| glam::Vec3::from_slice(&values))
    };
    let people = payload
        .get("people")
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default();
    people
        .iter()
        .map(|person| {
            let colour = floats(&person["colour"]);
            let channel = |index: usize| colour.get(index).copied().unwrap_or(255.0) / 255.0;
            let pointer = person
                .get("pointer")
                .filter(|pointer| pointer.is_object())
                .and_then(|pointer| Some((vec3(&pointer["point"])?, vec3(&pointer["normal"])?)));
            let dragging = person["dragging"]
                .as_array()
                .map(|list| {
                    list.iter()
                        .filter_map(|drag| {
                            let matrix = floats(&drag["transform"]);
                            let matrix: [f32; 12] = matrix.try_into().ok()?;
                            Some((
                                drag["id"].as_u64()?,
                                glam::Affine3A::from_cols_array(&matrix),
                            ))
                        })
                        .collect()
                })
                .unwrap_or_default();
            crate::editor_view::PersonMark {
                colour: [channel(0), channel(1), channel(2), 1.0],
                selection: person["selection"]
                    .as_array()
                    .map(|list| list.iter().filter_map(Value::as_u64).collect())
                    .unwrap_or_default(),
                pointer,
                hovered: person["hovered"].as_u64(),
                dragging,
                camera: person
                    .get("camera")
                    .filter(|camera| camera.is_object())
                    .and_then(|camera| {
                        let rotation = floats(&camera["rotation"]);
                        let rotation: [f32; 4] = rotation.try_into().ok()?;
                        Some((vec3(&camera["position"])?, glam::Quat::from_array(rotation)))
                    }),
                opacity: person["opacity"]
                    .as_f64()
                    .map_or(1.0, |opacity| opacity as f32),
                lit: person["lit"].as_bool().unwrap_or(false),
                shape: person["shape"]
                    .as_u64()
                    .map_or(0, |shape| (shape % 256) as u8),
            }
        })
        .collect()
}
