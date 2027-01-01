use std::collections::HashMap;
use std::sync::Arc;

use asterune_game_core::Payload;
use asterune_game_core::instance::foliage_brush::{FoliageBrush, FoliageBrushOp};
use asterune_game_core::instance::object::Shape;
use asterune_game_core::instance::{
    ClassId, FoliageCell, FoliageComponent, FoliagePlacement, FoliageType, InstanceId,
};
use glam::{EulerRot, Quat, Vec3};
use serde_json::{Value, json};

use super::{StudioHost, unknown_method};
use crate::i18n::tr;

const SHAPES: [Shape; 8] = [
    Shape::Block,
    Shape::Ball,
    Shape::Cylinder,
    Shape::Wedge,
    Shape::CornerWedge,
    Shape::Pyramid,
    Shape::Prism,
    Shape::Ramp,
];

fn shape_name(shape: Shape) -> String {
    format!("{shape:?}")
}

const TEMPLATE_CHOICES: usize = 200;

#[derive(Default)]
pub(crate) struct CountCache {
    counts: HashMap<
        InstanceId,
        (
            usize,
            Arc<std::collections::BTreeMap<FoliageCell, asterune_game_core::instance::CellBlob>>,
            Vec<usize>,
        ),
    >,
}

fn turn_degrees(rotation: [f32; 4]) -> [f32; 3] {
    let (y, x, z) = Quat::from_array(rotation)
        .normalize()
        .to_euler(EulerRot::YXZ);
    let round = |v: f32| (v.to_degrees() * 100.0).round() / 100.0;
    [round(x), round(y), round(z)]
}

fn turn_from_degrees(degrees: [f32; 3]) -> [f32; 4] {
    Quat::from_euler(
        EulerRot::YXZ,
        degrees[1].to_radians(),
        degrees[0].to_radians(),
        degrees[2].to_radians(),
    )
    .to_array()
}

fn type_json(kind: &FoliageType) -> Value {
    let mut value = serde_json::to_value(kind).unwrap_or(Value::Null);
    if let Some(shapes) = value.get_mut("shapes").and_then(Value::as_array_mut) {
        for (part, source) in shapes.iter_mut().zip(&kind.shapes) {
            part["turn"] = json!(turn_degrees(source.rotation));
            part["shapeName"] = json!(shape_name(Shape::from_wire_id(source.shape)));
        }
    }
    value
}

fn type_from_json(mut value: Value) -> Result<FoliageType, String> {
    if let Some(shapes) = value.get_mut("shapes").and_then(Value::as_array_mut) {
        for part in shapes.iter_mut() {
            if let Some(turn) = part.get("turn").and_then(Value::as_array) {
                let axis = |i: usize| turn.get(i).and_then(Value::as_f64).unwrap_or(0.0) as f32;
                part["rotation"] = json!(turn_from_degrees([axis(0), axis(1), axis(2)]));
            }
            if let Some(name) = part.get("shapeName").and_then(Value::as_str)
                && let Some(shape) = SHAPES.iter().find(|s| shape_name(**s) == name)
            {
                part["shape"] = json!(*shape as u8);
            }
        }
    }
    serde_json::from_value::<FoliageType>(value)
        .map(FoliageType::sanitized)
        .map_err(|error| {
            tr!(
                "terrain.errors.foliage_type_unreadable",
                error = error.to_string()
            )
        })
}

fn cell_of(payload: &Value) -> Option<FoliageCell> {
    let cell = payload.get("cell")?.as_array()?;
    Some(FoliageCell {
        x: i32::try_from(cell.first()?.as_i64()?).ok()?,
        z: i32::try_from(cell.get(1)?.as_i64()?).ok()?,
    })
}

fn kind(payload: &Value, key: &str) -> Option<u8> {
    payload
        .int(key)
        .filter(|k| (0..=254).contains(k))
        .map(|k| k as u8)
}

fn op(payload: &Value) -> Result<FoliageBrushOp, String> {
    let chosen = kind(payload, "kind");
    Ok(match payload.text("op").unwrap_or("Paint") {
        "Paint" => FoliageBrushOp::Paint {
            kind: chosen.ok_or_else(|| tr!("terrain.actions.choose_foliage_type"))?,
        },
        "Erase" => FoliageBrushOp::Erase { kind: chosen },
        "Thin" => FoliageBrushOp::Thin { kind: chosen },
        "Replace" => FoliageBrushOp::Replace {
            from: kind(payload, "from"),
            to: chosen.ok_or_else(|| tr!("terrain.actions.choose_foliage_type"))?,
        },
        other => {
            return Err(tr!(
                "terrain.errors.unknown_foliage_brush_other",
                other = other
            ));
        }
    })
}

impl StudioHost {
    pub(super) fn foliage_invoke(&self, method: &str, payload: &Value) -> Result<Value, String> {
        match method {
            "foliage.state" => Ok(self.foliage_state()),
            "foliage.create" => {
                let id = self
                    .project
                    .borrow_mut()
                    .document_mut()
                    .insert_instance(ClassId::Foliage, None)
                    .map_err(|error| self.refuse(&format!("{error:#}")))?;
                self.announce_document();
                Ok(json!({ "id": id }))
            }
            "foliage.beginStroke" => {
                let id = self
                    .foliage_target(payload.uint("id"))
                    .ok_or_else(|| tr!("terrain.actions.add_foliage_first"))?;
                let label = payload.text("label").unwrap_or("Paint foliage");
                self.project
                    .borrow_mut()
                    .document_mut()
                    .begin_foliage_stroke(id, label)
                    .map_err(|error| self.refuse(&format!("{error:#}")))?;
                Ok(json!({ "id": id }))
            }
            "foliage.stroke" => {
                let op = op(payload)?;
                let centre = payload
                    .vec3("center")
                    .ok_or_else(|| tr!("terrain.labels.stroke_centre_required"))?;
                let radius = payload
                    .float("radius")
                    .ok_or_else(|| tr!("terrain.labels.stroke_radius_required"))?
                    .clamp(0.5, 512.0);
                let brush = FoliageBrush {
                    centre,
                    radius,
                    strength: payload.float("strength").unwrap_or(0.5).clamp(0.0, 1.0),
                    seed: payload.uint("seed").unwrap_or(0),
                };
                let result = self
                    .project
                    .borrow_mut()
                    .document_mut()
                    .foliage_stroke(op, brush)
                    .map_err(|error| format!("{error:#}"))?;
                if result.any() {
                    self.scene.dirty.set(true);
                }
                Ok(json!({
                    "added": result.added,
                    "removed": result.removed,
                    "changed": result.changed,
                }))
            }
            "foliage.endStroke" => {
                let cells = self
                    .project
                    .borrow_mut()
                    .document_mut()
                    .end_foliage_stroke()
                    .map_err(|error| self.refuse(&format!("{error:#}")))?;
                if cells > 0 {
                    self.announce_document();
                }
                Ok(json!({ "cells": cells }))
            }
            "foliage.setType" | "foliage.patchType" => {
                let id = self.foliage_id(payload)?;
                let index = payload
                    .uint("index")
                    .ok_or_else(|| tr!("terrain.errors.no_such_foliage_type"))?
                    as usize;
                let mut types = self.foliage_types(id)?;
                let slot = types
                    .get_mut(index)
                    .ok_or_else(|| tr!("terrain.errors.no_such_foliage_type"))?;
                let mut value = payload.get("type").cloned().unwrap_or(Value::Null);
                if method == "foliage.patchType" {
                    value = serde_json::to_value(&*slot).map_err(|error| error.to_string())?;
                    if let Some(patch) = payload.get("patch").and_then(Value::as_object) {
                        for (field, setting) in patch {
                            if !setting.is_null() {
                                value[field] = setting.clone();
                            }
                        }
                    }
                }
                let kind = type_from_json(value)?;
                let label = tr!(
                    "terrain.actions.edit_foliage_type",
                    name = kind.name.clone()
                );
                *slot = kind;
                self.project
                    .borrow_mut()
                    .document_mut()
                    .set_foliage_types(id, types, &label, payload.flag("coalesce"))
                    .map_err(|error| self.refuse(&format!("{error:#}")))?;
                self.announce_document();
                Ok(Value::Null)
            }
            "foliage.addType" => {
                let id = self.foliage_id(payload)?;
                let kind = match payload.text("preset").unwrap_or("Tree") {
                    "Model" => {
                        let model = payload
                            .uint("model")
                            .or_else(|| self.selected_model())
                            .ok_or_else(|| tr!("terrain.messages.select_object_first"))?;
                        self.project
                            .borrow()
                            .document()
                            .foliage_type_from_model(model)
                            .map_err(|error| format!("{error:#}"))?
                    }
                    "Bush" => bush(&tr!("terrain.labels.foliage_preset_bush")),
                    "Rock" => rock(&tr!("terrain.labels.foliage_preset_rock")),
                    _ => FoliageType::tree(&tr!("terrain.labels.foliage_preset_tree"), 9.0),
                };
                let kind = FoliageType {
                    name: self.unique_type_name(id, &kind.name),
                    ..kind
                };
                let index = self
                    .project
                    .borrow_mut()
                    .document_mut()
                    .add_foliage_type(id, kind)
                    .map_err(|error| self.refuse(&format!("{error:#}")))?;
                self.announce_document();
                Ok(json!({ "index": index }))
            }
            "foliage.duplicateType" => {
                let id = self.foliage_id(payload)?;
                let index = payload.uint("index").unwrap_or(u64::MAX) as usize;
                let types = self.foliage_types(id)?;
                let source = types
                    .get(index)
                    .ok_or_else(|| tr!("terrain.errors.no_such_foliage_type"))?;
                let copy = FoliageType {
                    name: self.unique_type_name(id, &source.name),
                    ..source.clone()
                };
                let index = self
                    .project
                    .borrow_mut()
                    .document_mut()
                    .add_foliage_type(id, copy)
                    .map_err(|error| self.refuse(&format!("{error:#}")))?;
                self.announce_document();
                Ok(json!({ "index": index }))
            }
            "foliage.removeType" => {
                let id = self.foliage_id(payload)?;
                let index = payload.uint("index").unwrap_or(u64::MAX) as usize;
                let removed = self
                    .project
                    .borrow_mut()
                    .document_mut()
                    .remove_foliage_type(id, index)
                    .map_err(|error| self.refuse(&format!("{error:#}")))?;
                self.announce_document();
                Ok(json!({ "removed": removed }))
            }
            "foliage.placement" => {
                let id = self.foliage_id(payload)?;
                let cell =
                    cell_of(payload).ok_or_else(|| tr!("terrain.errors.no_such_placement"))?;
                let row = payload.uint("row").unwrap_or(u64::MAX) as usize;
                let project = self.project.borrow();
                let foliage = project
                    .document()
                    .foliage(id)
                    .ok_or_else(|| tr!("terrain.errors.not_foliage"))?;
                Ok(match foliage.placement(cell, row) {
                    Some(placement) => placement_json(foliage, placement),
                    None => Value::Null,
                })
            }
            "foliage.editPlacement" => {
                let id = self.foliage_id(payload)?;
                let cell =
                    cell_of(payload).ok_or_else(|| tr!("terrain.errors.no_such_placement"))?;
                let row = payload.uint("row").unwrap_or(u64::MAX) as usize;
                let types = self.foliage_types(id)?;
                let op = payload.text("op").unwrap_or("");
                let value = payload.number("value").unwrap_or(0.0) as f32;
                let label = match op {
                    "delete" => tr!("terrain.actions.delete_placement"),
                    "kind" => tr!("terrain.actions.change_placement_type"),
                    "scale" => tr!("terrain.actions.scale_placement"),
                    "turn" => tr!("terrain.actions.turn_placement"),
                    other => return Err(tr!("terrain.errors.unknown_placement_edit", op = other)),
                };
                let edit = |placement: FoliagePlacement| -> Option<FoliagePlacement> {
                    let kind = |k: u8| types.get(k as usize);
                    match op {
                        "delete" => None,
                        "kind" => {
                            let to = value.round().clamp(0.0, 254.0) as u8;
                            let (from, into) = (kind(placement.kind)?, kind(to)?);
                            let scale = from.scale_of(placement.scale);
                            Some(FoliagePlacement {
                                kind: to,
                                scale: into.scale_byte(scale),
                                ..placement
                            })
                        }
                        "scale" => Some(FoliagePlacement {
                            scale: kind(placement.kind)?.scale_byte(value),
                            ..placement
                        }),
                        _ => {
                            let (yaw, pitch, roll) = placement.rotation.to_euler(EulerRot::YXZ);
                            let _ = yaw;
                            Some(FoliagePlacement {
                                rotation: Quat::from_euler(
                                    EulerRot::YXZ,
                                    value.to_radians(),
                                    pitch,
                                    roll,
                                ),
                                ..placement
                            })
                        }
                    }
                };
                let found = self
                    .project
                    .borrow_mut()
                    .document_mut()
                    .edit_foliage_placement(id, cell, row, &label, edit)
                    .map_err(|error| self.refuse(&format!("{error:#}")))?;
                if found {
                    self.scene.dirty.set(true);
                    self.announce_document();
                }
                if op == "delete" {
                    self.picked_entity.borrow_mut().take();
                    self.push(json!({ "kind": "entityPicked", "entity": Value::Null }));
                }
                Ok(json!({ "found": found }))
            }
            other => Err(unknown_method(other)),
        }
    }

    fn foliage_id(&self, payload: &Value) -> Result<InstanceId, String> {
        self.foliage_target(payload.uint("id"))
            .ok_or_else(|| tr!("terrain.actions.add_foliage_first"))
    }

    fn foliage_types(&self, id: InstanceId) -> Result<Vec<FoliageType>, String> {
        self.project
            .borrow()
            .document()
            .foliage(id)
            .map(|foliage| foliage.types.clone())
            .ok_or_else(|| tr!("terrain.errors.not_foliage"))
    }

    fn selected_model(&self) -> Option<InstanceId> {
        let project = self.project.borrow();
        let document = project.document();
        let arena = document.arena();
        let selected: Vec<InstanceId> = document.selection().collect();
        let [only] = selected.as_slice() else {
            return None;
        };
        let mut cursor = Some(*only);
        while let Some(id) = cursor {
            let node = arena.get(id)?;
            let object = arena.object(id)?;
            if object.geometry.is_none() && !node.children.is_empty() {
                return Some(id);
            }
            cursor = node.parent;
        }
        None
    }

    fn unique_type_name(&self, id: InstanceId, name: &str) -> String {
        let taken: Vec<String> = self
            .foliage_types(id)
            .map(|types| types.into_iter().map(|t| t.name).collect())
            .unwrap_or_default();
        if !taken.iter().any(|t| t == name) {
            return name.to_owned();
        }
        let stem = name
            .trim_end_matches(|c: char| c.is_ascii_digit())
            .trim_end();
        (2..)
            .map(|n| format!("{stem} {n}"))
            .find(|candidate| !taken.contains(candidate))
            .expect("a free name")
    }

    fn kind_counts(&self, id: InstanceId, foliage: &FoliageComponent) -> Vec<usize> {
        let mut cache = self.foliage_counts.borrow_mut();
        if let Some((types, cells, counts)) = cache.counts.get(&id)
            && *types == foliage.types.len()
            && Arc::ptr_eq(cells, &foliage.cells)
        {
            return counts.clone();
        }
        let counts = foliage.kind_counts();
        cache.counts.insert(
            id,
            (
                foliage.types.len(),
                Arc::clone(&foliage.cells),
                counts.clone(),
            ),
        );
        counts
    }

    fn foliage_target(&self, asked: Option<u64>) -> Option<InstanceId> {
        let project = self.project.borrow();
        let document = project.document();
        let foliages = document.foliage_ids();
        if let Some(id) = asked
            && foliages.contains(&id)
        {
            return Some(id);
        }
        document
            .selection()
            .find(|id| foliages.contains(id))
            .or_else(|| foliages.first().copied())
    }

    fn foliage_state(&self) -> Value {
        let target = self.foliage_target(None);
        let model = self.selected_model();
        let project = self.project.borrow();
        let document = project.document();
        let arena = document.arena();
        let root = document.root();
        let foliages: Vec<Value> = document
            .foliage_ids()
            .into_iter()
            .filter_map(|id| {
                let foliage = document.foliage(id)?;
                let counts = self.kind_counts(id, foliage);
                Some(json!({
                    "id": id,
                    "name": arena.get(id).map(|node| node.name.clone()).unwrap_or_default(),
                    "count": foliage.count(),
                    "cells": foliage.cells.len(),
                    "locked": document.is_locked(id),
                    "streamDistance": foliage.stream_distance,
                    "types": foliage.types.iter().enumerate().map(|(index, kind)| json!({
                        "index": index,
                        "name": kind.name,
                        "density": kind.density,
                        "count": counts.get(index).copied().unwrap_or(0),
                        "color": kind.shapes.iter()
                            .max_by(|a, b| {
                                let volume = |s: [f32; 3]| s[0] * s[1] * s[2];
                                volume(a.size).total_cmp(&volume(b.size))
                            })
                            .map_or([0.3, 0.5, 0.2], |part| part.color),
                        "templateFound": kind.template.is_empty()
                            || asterune_game_core::instance::paths::resolve_path(arena, root, &kind.template).is_some(),
                        "meshFound": kind.mesh.is_empty()
                            || asterune_game_core::instance::paths::resolve_path(arena, root, &kind.mesh).is_some(),
                        "settings": type_json(kind),
                    })).collect::<Vec<_>>(),
                }))
            })
            .collect();
        let templates: Vec<String> = arena
            .iter()
            .filter(|node| {
                !node.destroyed
                    && !node.children.is_empty()
                    && arena
                        .object(node.id)
                        .is_some_and(|object| object.geometry.is_none())
            })
            .filter_map(|node| {
                asterune_game_core::instance::paths::instance_path(arena, root, node.id)
            })
            .take(TEMPLATE_CHOICES)
            .collect();
        json!({
            "foliages": foliages,
            "target": target,
            "shapes": SHAPES.iter().map(|shape| shape_name(*shape)).collect::<Vec<_>>(),
            "templates": templates,
            "model": model.map(|id| json!({
                "id": id,
                "name": arena.get(id).map(|node| node.name.clone()).unwrap_or_default(),
            })),
        })
    }
}

fn bush(name: &str) -> FoliageType {
    use asterune_game_core::instance::FoliageShape;
    FoliageType {
        name: name.to_owned(),
        shapes: vec![
            FoliageShape {
                shape: Shape::Ball as u8,
                color: [0.10, 0.26, 0.07],
                size: [1.8, 1.1, 1.8],
                offset: [0.0, 0.45, 0.0],
                rotation: [0.0, 0.0, 0.0, 1.0],
                sways: true,
            },
            FoliageShape {
                shape: Shape::Ball as u8,
                color: [0.14, 0.34, 0.09],
                size: [1.1, 0.9, 1.1],
                offset: [0.35, 0.85, 0.2],
                rotation: [0.0, 0.0, 0.0, 1.0],
                sways: true,
            },
        ],
        density: 3.0,
        scale_min: 0.7,
        scale_max: 1.3,
        align: 0.6,
        wind: 0.03,
        shadow_distance: 60.0,
        ..FoliageType::default()
    }
}

fn rock(name: &str) -> FoliageType {
    use asterune_game_core::instance::FoliageShape;
    FoliageType {
        name: name.to_owned(),
        shapes: vec![FoliageShape {
            shape: Shape::Block as u8,
            color: [0.32, 0.31, 0.29],
            size: [1.4, 0.8, 1.1],
            offset: [0.0, 0.3, 0.0],
            rotation: Quat::from_rotation_z(0.12).to_array(),
            sways: false,
        }],
        density: 0.6,
        scale_min: 0.6,
        scale_max: 1.8,
        align: 1.0,
        wind: 0.0,
        shadow_distance: 80.0,
        ..FoliageType::default()
    }
}

fn placement_json(foliage: &FoliageComponent, placement: FoliagePlacement) -> Value {
    let kind = foliage.types.get(placement.kind as usize);
    let (yaw, pitch, roll) = placement.rotation.to_euler(EulerRot::YXZ);
    json!({
        "kind": placement.kind,
        "typeName": kind.map(|k| k.name.clone()).unwrap_or_default(),
        "position": placement.position.to_array(),
        "turn": (yaw.to_degrees() * 10.0).round() / 10.0,
        "lean": (Vec3::new(pitch, 0.0, roll).length().to_degrees() * 10.0).round() / 10.0,
        "scale": kind.map_or(1.0, |k| k.scale_of(placement.scale)),
        "scaleMin": kind.map_or(1.0, |k| k.scale_min),
        "scaleMax": kind.map_or(1.0, |k| k.scale_max),
    })
}
