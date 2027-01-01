use std::cell::{Cell, RefCell};
use std::collections::BTreeMap;

use asterune_game_core::instance::InstanceId;
use asterune_game_core::{DocumentTransform, Payload};
use serde_json::{Value, json};

use super::{StudioHost, unknown_method};

pub(super) struct SceneState {
    pub(super) viewport: RefCell<Option<[f32; 4]>>,
    pub(super) last_viewport: Cell<Option<(f32, f32)>>,
    pub(super) viewport_scale: Cell<f32>,
    pub(super) interface_scale: Cell<f32>,
    pub(super) dirty: Cell<bool>,
    pub(super) frame: Cell<bool>,
    pub(super) sent: Cell<Option<(u64, u64, usize)>>,
    pub(super) transforms: RefCell<BTreeMap<InstanceId, DocumentTransform>>,
    pub(super) fracture_preview: RefCell<Option<super::fracture::Preview>>,
    pub(super) code_selected: Cell<Option<u64>>,
    pub(super) code_dropped: Cell<bool>,
}

impl Default for SceneState {
    fn default() -> Self {
        Self {
            viewport: RefCell::new(None),
            last_viewport: Cell::new(None),
            viewport_scale: Cell::new(1.0),
            interface_scale: Cell::new(1.0),
            dirty: Cell::new(true),
            frame: Cell::new(false),
            sent: Cell::new(None),
            transforms: RefCell::default(),
            fracture_preview: RefCell::default(),
            code_selected: Cell::new(None),
            code_dropped: Cell::new(false),
        }
    }
}

impl StudioHost {
    pub(super) fn drop_code_selection(&self) -> bool {
        let had = self.scene.code_selected.take().is_some();
        if had {
            self.scene.code_dropped.set(true);
        }
        had
    }

    pub(super) fn viewport_invoke(&self, method: &str, payload: &Value) -> Result<Value, String> {
        match method {
            "viewport.rect" => {
                let rect = payload.number("width").map(|width| {
                    [
                        payload.number("x").unwrap_or(0.0) as f32,
                        payload.number("y").unwrap_or(0.0) as f32,
                        width as f32,
                        payload.number("height").unwrap_or(0.0) as f32,
                    ]
                });
                if let Some([_, _, width, height]) = rect
                    && width >= 16.0
                    && height >= 16.0
                {
                    self.scene.last_viewport.set(Some((width, height)));
                }
                *self.scene.viewport.borrow_mut() = rect;
                if let Some(scale) = payload.number("scale").filter(|scale| *scale > 0.0) {
                    self.scene.viewport_scale.set(scale as f32);
                    let interface = payload
                        .number("interfaceScale")
                        .filter(|scale| *scale > 0.0)
                        .unwrap_or(scale);
                    self.scene.interface_scale.set(interface as f32);
                }
                Ok(Value::Null)
            }
            "viewport.pick" => {
                if self.picking_reference() {
                    if let Some(id) = payload.uint("id").or_else(|| payload.uint("target")) {
                        self.pick_reference(id, false, payload);
                    }
                    return Ok(Value::Null);
                }
                if self.terrain.armed.get() {
                    return Ok(Value::Null);
                }
                if let Some(entity) = payload.get("entity").filter(|e| !e.is_null()) {
                    self.note_picked_entity(Some(entity.clone()));
                    let dropped = self.drop_code_selection();
                    let had = self
                        .project
                        .borrow()
                        .document()
                        .selection()
                        .next()
                        .is_some();
                    if had {
                        self.project
                            .borrow_mut()
                            .document_mut()
                            .set_selection(Vec::new());
                    }
                    if had || dropped {
                        self.announce_selection();
                    }
                    return Ok(Value::Null);
                }
                self.note_picked_entity(None);
                let drilling = payload.flag("alt");
                let picked = self.press_target(payload, drilling);
                let additive = payload.flag("ctrl") || payload.flag("shift");
                let current: Vec<InstanceId> =
                    self.project.borrow().document().selection().collect();
                let selection = match (additive, picked) {
                    (true, Some(id)) if current.contains(&id) => current
                        .iter()
                        .copied()
                        .filter(|other| *other != id)
                        .collect(),
                    (true, Some(id)) => {
                        let mut next = current.clone();
                        next.push(id);
                        next
                    }
                    (true, None) => current.clone(),
                    (false, picked) => picked.into_iter().collect(),
                };
                let dropped = !(additive && picked.is_none()) && self.drop_code_selection();
                if current == selection {
                    if dropped {
                        self.announce_selection();
                    }
                    return Ok(Value::Null);
                }
                self.project
                    .borrow_mut()
                    .document_mut()
                    .set_selection(selection);
                self.announce_selection();
                Ok(Value::Null)
            }
            "viewport.context" => {
                let picked = self.press_target(payload, false);
                if let Some(id) = picked {
                    let dropped = self.drop_code_selection();
                    let held: Vec<InstanceId> =
                        self.project.borrow().document().selection().collect();
                    if dropped || !held.contains(&id) {
                        self.project
                            .borrow_mut()
                            .document_mut()
                            .set_selection(vec![id]);
                        self.announce_selection();
                    }
                }
                self.push(json!({
                    "kind": "context",
                    "x": payload.number("x").unwrap_or_default(),
                    "y": payload.number("y").unwrap_or_default(),
                    "hit": picked.is_some(),
                }));
                Ok(Value::Null)
            }
            other => Err(unknown_method(other)),
        }
    }
}
