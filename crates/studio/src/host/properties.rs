use asterune_game_core::instance::{
    ClassId, InstanceComponent, InstanceId, InstanceNode, MaterialVariantComponent,
};
use asterune_game_core::reflection::{
    EnumValue, PropertyCategory, PropertyLock, PropertySlot, TransformValue, UDimValue, Variant,
    enum_choices, slots,
};
use asterune_game_core::{Payload, enums, reflection};
use serde_json::{Value, json};

use crate::StudioDocument;
use crate::document::{ScriptProperty, TransformProperty};
use crate::i18n::tr;

const PART: char = '/';

pub(super) fn groups(
    document: &StudioDocument,
    id: Option<InstanceId>,
    posed: Option<(glam::Vec3, glam::Quat)>,
) -> Value {
    let Some(id) = id else {
        return Value::Array(Vec::new());
    };
    let arena = document.arena();
    let Some(node) = arena.get(id) else {
        return Value::Array(Vec::new());
    };

    let mut collected: Vec<(&'static str, Vec<Value>)> = Vec::new();

    let subject = Subject::of(node);
    let sections = family_sections(node.class, subject);
    for slot in slots(arena, id) {
        if slot.name.starts_with('@') {
            continue;
        }
        if subject == Subject::Object
            && matches!(slot.name, "Position" | "Rotation" | "LocalPosition")
        {
            continue;
        }
        if slot.lock == Some(PropertyLock::Unbacked) {
            continue;
        }
        let group = group_for(&slot, subject, sections);
        let rows = if let Some((position, rotation)) = posed
            && slot.label == "Transform"
            && matches!(slot.value, Variant::Transform(_))
        {
            let mut staged = slot.clone();
            staged.value = Variant::Transform(TransformValue {
                position: position.to_array(),
                rotation: rotation.to_array(),
            });
            rows_for(document, id, &staged)
        } else {
            rows_for(document, id, &slot)
        };
        if rows.is_empty() {
            continue;
        }
        match collected.iter_mut().find(|(name, _)| *name == group) {
            Some((_, existing)) => existing.extend(rows),
            None => collected.push((group, rows)),
        }
    }

    for (name, rows) in &mut collected {
        if subject == Subject::Object && *name == "Transform" {
            transform_rows(rows);
        } else if let Some((_, order)) = sections.iter().find(|(section, _)| section == name) {
            rows.sort_by_key(|row| {
                let name = row.text("name").unwrap_or_default();
                let base = name.split('/').next().unwrap_or_default();
                order
                    .iter()
                    .position(|wanted| *wanted == base)
                    .unwrap_or(order.len())
            });
        } else if let Some(kind) = component_group(arena, id, subject, name) {
            builtin_rows(kind, rows);
            if let Some(water) = arena.object(id).and_then(|object| object.water())
                && kind == asterune_game_core::instance::object::ComponentKind::Water
            {
                rows.retain(|row| {
                    let field = row.text("name").and_then(|name| name.split_once('.'));
                    field.is_none_or(|(_, field)| water.form.uses(field))
                });
            }
        } else if *name == "Instance" {
            instance_rows(rows);
        } else {
            rows.sort_by(|a, b| a.text("label").cmp(&b.text("label")));
        }
    }
    let selection: Vec<InstanceId> = document.selection().collect();
    if subject.composes() && selection.len() > 1 {
        collected.retain(|(name, _)| {
            asterune_game_core::instance::object::ComponentKind::from_name(name)
                .is_none_or(|kind| selection.iter().all(|id| arena.has_builtin(*id, kind)))
        });
    }
    collected.sort_by_key(|(name, _)| group_rank(name, sections));

    let mut groups: Vec<Value> = collected
        .into_iter()
        .filter(|(_, rows)| !rows.is_empty())
        .map(|(name, rows)| {
            let mut group = json!({
                "name": name,
                "label": group_label(name),
                "properties": rows,
                "collapsed": starts_closed(name),
            });
            if subject.composes() {
                if name == "Transform" && subject == Subject::Object {
                    group["frames"] = json!(true);
                } else if let Some(kind) = component_group(arena, id, subject, name) {
                    group["component"] = builtin_card(arena, id, kind);
                }
            }
            group
        })
        .collect();
    groups.extend(super::components::groups(document, id));
    groups.extend(super::texture_graph::property_groups(document, id));
    Value::Array(groups)
}

fn component_group(
    arena: &asterune_game_core::instance::InstanceArena,
    id: InstanceId,
    subject: Subject,
    name: &str,
) -> Option<asterune_game_core::instance::object::ComponentKind> {
    if !subject.composes() {
        return None;
    }
    let kind = asterune_game_core::instance::object::ComponentKind::from_name(name)?;
    arena.has_builtin(id, kind).then_some(kind)
}

fn instance_rows(rows: &mut [Value]) {
    for row in rows.iter_mut() {
        if row.text("name") == Some("Archivable") {
            row["label"] = json!(tr!("properties.labels.archivable"));
            row["doc"] = json!(tr!("properties.messages.archivable_doc"));
        }
    }
}

fn transform_rows(rows: &mut [Value]) {
    for row in rows.iter_mut() {
        let name = row.text("name").unwrap_or_default().to_owned();
        if let Some(half) = name.strip_prefix("Transform/") {
            row["frame"] = json!("world");
            row["label"] = json!(transform_half_label(half));
        } else if let Some(half) = name.strip_prefix("LocalTransform/") {
            row["frame"] = json!("local");
            row["label"] = json!(transform_half_label(half));
        } else if name == "Geometry.Size" {
            row["label"] = json!(tr!("common.labels.size"));
            row["unit"] = json!("m");
        }
    }
    let rank = |row: &Value| match row.text("name").unwrap_or_default() {
        name if name.ends_with("/Position") => 0,
        name if name.ends_with("/Rotation") => 1,
        "Geometry.Size" => 2,
        _ => 3,
    };
    rows.sort_by_key(rank);
}

fn transform_half_label(half: &str) -> String {
    match half {
        "Position" => tr!("common.labels.position"),
        "Rotation" => tr!("common.labels.rotation"),
        other => other.to_owned(),
    }
}

fn builtin_rows(kind: asterune_game_core::instance::object::ComponentKind, rows: &mut Vec<Value>) {
    let info = kind.info();
    let field_of =
        |row: &Value| -> Option<&'static asterune_game_core::instance::object::FieldInfo> {
            let name = row.text("name")?;
            let field = name.split_once('.')?.1;
            let field = field.split_once(PART).map_or(field, |(field, _)| field);
            info.field(field)
        };
    let switch = info.enabled.map(|enabled| enabled.name);
    rows.retain(|row| {
        field_of(row).is_none_or(|field| !field.hidden && Some(field.name) != switch)
    });
    for row in rows.iter_mut() {
        let Some(field) = field_of(row) else {
            continue;
        };
        let half = row
            .text("name")
            .and_then(|name| name.split_once(PART))
            .map(|(_, half)| half.to_owned());
        row["label"] = json!(match half {
            Some(half) => format!("{} {}", field.label, half.to_lowercase()),
            None => field.label.to_owned(),
        });
        row["doc"] = json!(field.doc);
        let unit = field.unit.suffix();
        if !unit.is_empty() {
            row["unit"] = json!(unit);
        }
        if !field.basic {
            row["advanced"] = json!(true);
        }
    }
    let order = |row: &Value| {
        field_of(row)
            .and_then(|field| {
                info.fields
                    .iter()
                    .position(|candidate| candidate.name == field.name)
            })
            .unwrap_or(usize::MAX)
    };
    rows.sort_by_key(order);
}

fn builtin_card(
    arena: &asterune_game_core::instance::InstanceArena,
    id: InstanceId,
    kind: asterune_game_core::instance::object::ComponentKind,
) -> Value {
    use asterune_game_core::instance::composition;
    let info = kind.info();
    let value = composition::row_value(arena, id, kind);
    let readouts: Vec<Value> = composition::readouts(arena, id)
        .into_iter()
        .filter(|readout| readout.kind == Some(kind))
        .map(|readout| json!({ "key": readout.key, "label": readout.label, "text": readout.text, "target": readout.target }))
        .collect();
    let warnings: Vec<Value> = composition::warnings(arena, id)
        .into_iter()
        .filter(|warning| warning.kind == Some(kind))
        .map(|warning| warning_json(&warning))
        .collect();
    json!({
        "name": kind.name(),
        "builtin": true,
        "label": info.label,
        "doc": info.summary,
        "summary": value,
        "icon": info.icon,
        "tint": info.tint,
        "docs": info.docs,
        "enabled": composition::enabled(arena, id, kind),
        "readouts": readouts,
        "warnings": warnings,
    })
}

pub(super) fn warning_json(warning: &asterune_game_core::instance::composition::Warning) -> Value {
    json!({
        "key": warning.key,
        "text": warning.message,
        "fix": warning.fix.as_ref().map(|fix| fix.label()),
    })
}

pub(super) fn card(document: &StudioDocument, id: Option<InstanceId>) -> Value {
    use asterune_game_core::instance::composition;
    let arena = document.arena();
    let Some((id, node)) = id.and_then(|id| Some((id, arena.get(id)?))) else {
        return Value::Null;
    };
    let object = arena.object(id);
    let look = composition::icon(arena, id);
    let readouts: Vec<Value> = composition::readouts(arena, id)
        .into_iter()
        .filter(|readout| readout.kind.is_none())
        .map(|readout| json!({ "key": readout.key, "label": readout.label, "text": readout.text, "target": readout.target }))
        .collect();
    let warnings: Vec<Value> = composition::warnings(arena, id)
        .into_iter()
        .filter(|warning| warning.kind.is_none())
        .map(|warning| warning_json(&warning))
        .collect();
    let focus: Vec<&str> = document
        .component_focus()
        .iter()
        .filter(|(owner, _)| *owner == id)
        .map(|(_, name)| name.as_str())
        .collect();
    let drawn = object.and_then(|object| object.renderable.as_ref());
    let hud = object.map(|object| {
        json!({
            "physics": match object.body.as_deref().map(|body| body.mode) {
                None => "Static",
                Some(asterune_game_core::instance::object::BodyMode::Kinematic) => "Kinematic",
                Some(_) => "Dynamic",
            },
            "collision": match &object.collider {
                Some(collider) if collider.enabled && collider.sensor => "Trigger",
                Some(collider) if collider.enabled => "Solid",
                _ => "None",
            },
            "visible": drawn.is_some_and(|look| look.visible),
            "colour": drawn.map(|look| {
                let srgb = |linear: f32| (linear.clamp(0.0, 1.0).powf(1.0 / 2.2) * 255.0).round();
                [srgb(look.color[0]), srgb(look.color[1]), srgb(look.color[2])]
            }),
            "material": drawn.map(|look| asterune_game_core::enums::material_name(look.material)),
        })
    });
    let empty = object.is_some_and(|object| object.kinds().next().is_none());
    json!({
        "id": id,
        "hud": hud,
        "name": node.name,
        "class": node.class.name(),
        "icon": look.map(|(icon, _)| icon),
        "tint": look.map(|(_, tint)| tint),
        "summary": object.map(|_| composition::summary(arena, id)),
        "tags": arena.tags(id),
        "readouts": readouts,
        "warnings": warnings,
        "empty": empty,
        "group": empty && !node.children.is_empty(),
        "composes": Subject::of(node).composes(),
        "mesh": object.and_then(|object| object.geometry.as_ref()).is_some_and(|geometry| {
            !matches!(geometry.source, asterune_game_core::instance::object::GeometrySource::Primitive(_))
        }),
        "components": arena.builtin_kinds(id).into_iter().map(|kind| kind.name()).collect::<Vec<_>>(),
        "focus": focus,
    })
}

pub(super) fn set(
    document: &mut StudioDocument,
    id: InstanceId,
    name: &str,
    value: &Value,
) -> anyhow::Result<()> {
    match prepare(document, id, name, value)? {
        Some((slot, next)) => document.set_reflected_property(id, &slot, next),
        None => Ok(()),
    }
}

pub(super) fn set_many(
    document: &mut StudioDocument,
    ids: &[InstanceId],
    name: &str,
    value: &Value,
) -> (usize, Option<anyhow::Error>) {
    let mut applied = 0;
    let mut last = None;
    let mut writes = Vec::new();
    for &id in ids {
        match prepare(document, id, name, value) {
            Ok(Some((slot, next))) => writes.push((id, slot, next)),
            Ok(None) => applied += 1,
            Err(error) => last = Some(error),
        }
    }
    if !writes.is_empty() {
        let ids: Vec<InstanceId> = writes.iter().map(|(id, ..)| *id).collect();
        let label = document.set_label(&writes[0].1, &ids);
        for answer in document.set_reflected_properties(label, writes) {
            match answer {
                Ok(()) => applied += 1,
                Err(error) => last = Some(error),
            }
        }
    }
    (applied, last)
}

fn prepare(
    document: &mut StudioDocument,
    id: InstanceId,
    name: &str,
    value: &Value,
) -> anyhow::Result<Option<(String, Variant)>> {
    if name == "Name" {
        return document
            .rename(id, value.as_str().unwrap_or_default())
            .map(|()| None);
    }
    if name == "MaterialVariant" && value.as_str() == Some(NEW_VARIANT) {
        return document.new_material_variant(id).map(|_| None);
    }
    if let Some(field) = name.strip_prefix(super::components::PREFIX) {
        return super::components::set(document, id, field, value).map(|()| None);
    }
    if let Some(rest) = name.strip_prefix(super::texture_graph::PREFIX)
        && let Some((path, parameter)) = rest.rsplit_once('|')
    {
        return super::texture_graph::set_use(document, id, path, parameter, value).map(|()| None);
    }
    let (slot, half) = resolve(document, id, name).ok_or_else(|| {
        anyhow::anyhow!(
            "{}",
            tr!(
                "properties.messages.value_no_name",
                value = class_name(document, id),
                name = name
            )
        )
    })?;
    if let Some(lock) = slot.lock {
        return Err(anyhow::anyhow!(
            "{}",
            tr!(
                "properties.messages.property_reason",
                property = slot.label,
                reason = lock_reason(lock)
            )
        ));
    }
    let key = match half {
        Some(half) => format!("{}{PART}{half}", slot.name),
        None => slot.name.to_owned(),
    };
    if let Some(result) = set_typed(document, id, &key, value) {
        return result.map(|()| None);
    }
    let next = match (&slot.value, half) {
        (Variant::Transform(frame), Some(half)) => {
            Variant::Transform(with_half(frame, half, value)?)
        }
        (_, Some(half)) => {
            return Err(anyhow::anyhow!(
                "{}",
                tr!(
                    "properties.messages.label_no_half",
                    label = slot.label,
                    half = half
                )
            ));
        }
        (Variant::Instance(_), None) => Variant::Instance(super::references::parse(
            document,
            id,
            value,
            slot.label,
            super::references::reference_class(document, id, slot.name),
        )?),
        (current, None) => from_wire(document, id, current, value, slot.label)?,
    };
    Ok(Some((slot.name.to_owned(), next)))
}

fn resolve<'a>(
    document: &StudioDocument,
    id: InstanceId,
    name: &'a str,
) -> Option<(PropertySlot, Option<&'a str>)> {
    let (property, half) = match name.split_once(PART) {
        Some((property, half)) => (property, Some(half)),
        None => (name, None),
    };
    let slots = slots(document.arena(), id);
    let found = slots
        .iter()
        .find(|slot| slot.name == property)
        .or_else(|| slots.iter().find(|slot| slot.label == property));
    if let Some(slot) = found {
        return Some((slot.clone(), half));
    }
    if half.is_some() {
        return None;
    }
    let half = match property {
        "Position" => "Position",
        "Rotation" | "Orientation" => "Rotation",
        _ => return None,
    };
    slots
        .iter()
        .find(|slot| matches!(slot.value, Variant::Transform(_)) && slot.label == "Transform")
        .map(|slot| (slot.clone(), Some(half)))
}

fn set_typed(
    document: &mut StudioDocument,
    id: InstanceId,
    name: &str,
    value: &Value,
) -> Option<anyhow::Result<()>> {
    let is_part = document.arena().is_object(id);
    let is_script = matches!(
        document.arena().get(id).map(|node| &node.component),
        Some(InstanceComponent::Script(_))
    );
    Some(match name {
        "Transform/Position" if is_part => match vec3(value) {
            Ok(axes) => document.transform(TransformProperty::Position, &[(id, axes)]),
            Err(error) => Err(error),
        },
        "Transform/Rotation" if is_part => match vec3(value) {
            Ok(axes) => document.transform(TransformProperty::Rotation, &[(id, axes)]),
            Err(error) => Err(error),
        },
        "Source" if is_script => document.set_script_property(
            id,
            ScriptProperty::Source(value.as_str().unwrap_or_default().to_owned()),
        ),
        _ => return None,
    })
}

fn rows_for(document: &StudioDocument, id: InstanceId, slot: &PropertySlot) -> Vec<Value> {
    let lock = slot.lock.map(lock_reason);
    match &slot.value {
        Variant::Transform(frame) => {
            let (x, y, z) = glam::Quat::from_array(frame.rotation)
                .normalize()
                .to_euler(glam::EulerRot::XYZ);
            let (position, rotation) = transform_labels(slot.label);
            vec![
                decorate(
                    slot,
                    json!({
                        "name": format!("{}{PART}Position", slot.name),
                        "label": position,
                        "kind": "vector3",
                        "value": vector(frame.position),
                        "readOnly": lock.is_some(),
                        "lockedBecause": lock,
                    }),
                ),
                decorate(
                    slot,
                    json!({
                        "name": format!("{}{PART}Rotation", slot.name),
                        "label": rotation,
                        "kind": "vector3",
                        "value": vector([x.to_degrees(), y.to_degrees(), z.to_degrees()]),
                        "readOnly": lock.is_some(),
                        "lockedBecause": lock,
                    }),
                ),
            ]
        }
        Variant::String(_) if slot.name == "GraphData" => {
            let summary = document
                .graph(id)
                .map(|graph| {
                    let states: usize = graph
                        .layers
                        .iter()
                        .map(|layer| layer.machine.states.len())
                        .sum();
                    tr!(
                        "properties.messages.layers_states_parameters",
                        layers = graph.layers.len(),
                        states = states,
                        parameters = graph.parameters.len()
                    )
                })
                .unwrap_or_default();
            vec![opened(
                locked_row(
                    slot.name,
                    &tr!("common.labels.graph"),
                    "text",
                    json!(summary),
                    &tr!("properties.actions.edit_graphs_animation_graph_panel"),
                ),
                "openGraph",
                &tr!("properties.actions.open_graph"),
            )]
        }
        Variant::String(_) if slot.name == "ProfileData" => {
            let summary = document
                .retarget_profile(id)
                .map(|profile| {
                    let mapped = profile.entries.iter().filter(|entry| entry.enabled).count();
                    if profile.source.name.is_empty() {
                        tr!("properties.counts.retargeted_joints_mapped", count = mapped)
                    } else {
                        tr!(
                            "properties.messages.count_plural_one_rig_joint_mapped_other",
                            rig = profile.source.name.as_str(),
                            count = mapped
                        )
                    }
                })
                .unwrap_or_default();
            vec![opened(
                locked_row(
                    slot.name,
                    &tr!("common.labels.profile"),
                    "text",
                    json!(summary),
                    &tr!("properties.actions.edit_retarget_profiles_rig_panel"),
                ),
                "openRig",
                &tr!("properties.actions.open_rig"),
            )]
        }
        _ if matches!(slot.name, "Compiled") && shader_source(document, id).is_some() => Vec::new(),
        _ if matches!(
            slot.name,
            "CompileError" | "SurfaceShaderError" | "OperatorError"
        ) && shader_source(document, id).is_some() =>
        {
            let source = shader_source(document, id).unwrap_or_default();
            let (status, why) = match asterune_engine::shader_compile_result(&source) {
                _ if source.trim().is_empty() => return Vec::new(),
                Some(Some(error)) => (error, tr!("properties.messages.shader_failed")),
                Some(None) => (
                    tr!("properties.labels.shader_compiled"),
                    tr!("properties.messages.shader_compiled_by_renderer"),
                ),
                None => (
                    tr!("properties.labels.shader_not_compiled"),
                    tr!("properties.messages.shader_compiles_when_drawn"),
                ),
            };
            vec![locked_row(
                slot.name,
                &tr!("properties.labels.compile_status"),
                "text",
                json!(status),
                &why,
            )]
        }
        Variant::String(source) if slot.name == "Source" => {
            let mut row = opened(
                locked_row(
                    slot.name,
                    &tr!("properties.labels.source"),
                    "text",
                    json!(tr!(
                        "properties.counts.lines",
                        count = source.lines().count()
                    )),
                    "",
                ),
                "openSource",
                &tr!("properties.actions.edit_source"),
            );
            row["lockedBecause"] = Value::Null;
            row["doc"] = json!(tr!("properties.messages.scripts_edited_script_editor"));
            vec![row]
        }
        Variant::String(source) if is_inline_shader(document, id, slot.name) => {
            if source.trim().is_empty() {
                return Vec::new();
            }
            let class = if slot.name == "Operator" {
                "ParticleOperator"
            } else {
                "SurfaceShader"
            };
            vec![decorate(
                slot,
                opened(
                    locked_row(
                        slot.name,
                        &tr!("properties.labels.inline_shader"),
                        "text",
                        json!(tr!(
                            "properties.counts.lines",
                            count = source.lines().count()
                        )),
                        &tr!(
                            "properties.messages.inline_shader_deprecated",
                            class = class
                        ),
                    ),
                    "extractShader",
                    &tr!("properties.actions.move_into_class", class = class),
                ),
            )]
        }
        _ => {
            let (kind, value, extra) = control_for(document, id, slot);
            let mut row = json!({
                "name": slot.name,
                "label": slot.label,
                "kind": kind,
                "value": value,
                "readOnly": lock.is_some(),
                "lockedBecause": lock,
            });
            if let Value::Object(extra) = extra {
                for (key, value) in extra {
                    row[key] = value;
                }
            }
            vec![decorate(slot, row)]
        }
    }
}

pub(super) fn action_row(
    name: &str,
    label: &str,
    value: &str,
    hint: &str,
    action: &str,
    button: &str,
) -> Value {
    opened(
        locked_row(name, label, "text", json!(value), hint),
        action,
        button,
    )
}

fn opened(mut row: Value, action: &str, label: &str) -> Value {
    row["action"] = json!({ "id": action, "label": label });
    row
}

fn shader_source(document: &StudioDocument, id: InstanceId) -> Option<String> {
    let arena = document.arena();
    Some(match &arena.get(id)?.component {
        InstanceComponent::ShaderSource(shader) => shader.source.clone(),
        InstanceComponent::ShaderEffect(effect) => effect.source.clone(),
        InstanceComponent::MaterialVariant(variant) => variant.effective_shader(arena).to_owned(),
        InstanceComponent::Particle(particle) => particle.effective_operator(arena).to_owned(),
        _ => return None,
    })
}

fn is_inline_shader(document: &StudioDocument, id: InstanceId, name: &str) -> bool {
    let class = document.arena().get(id).map(|node| node.class);
    matches!(
        (class, name),
        (Some(ClassId::MaterialVariant), "SurfaceShader")
            | (Some(ClassId::ParticleEmitter), "Operator")
    )
}

fn control_for(
    document: &StudioDocument,
    id: InstanceId,
    slot: &PropertySlot,
) -> (&'static str, Value, Value) {
    match &slot.value {
        Variant::Bool(value) => ("bool", json!(value), Value::Null),
        Variant::Int(value)
            if matches!(
                slot.name,
                "Renderable.VisibilityMask" | "VisibilityMask" | "CullingMask"
            ) =>
        {
            ("mask", json!(value), Value::Null)
        }
        Variant::Int(value) => ("number", json!(value), number_range(document, id, slot)),
        Variant::Float(value) => (
            "number",
            json!(finite(*value)),
            number_range(document, id, slot),
        ),
        Variant::String(value)
            if matches!(slot.name, "MaterialVariant" | "Renderable.MaterialVariant") =>
        {
            (
                "select",
                json!(value),
                json!({"options": variant_choices(document, id, value)}),
            )
        }
        Variant::String(value)
            if matches!(slot.name, "MaterialAsset" | "Renderable.MaterialAsset") =>
        {
            (
                "select",
                json!(value),
                json!({"options": material_asset_choices(value)}),
            )
        }
        Variant::String(value)
            if matches!(slot.name, "CollisionGroup" | "Collider.CollisionGroup") =>
        {
            (
                "text",
                json!(value),
                json!({ "suggestions": collision_groups(document, value) }),
            )
        }
        Variant::String(value) if particle_curve(document, id, slot.name).is_some() => (
            particle_curve(document, id, slot.name).unwrap_or("text"),
            json!(
                value
                    .split_whitespace()
                    .filter_map(|number| number.parse::<f64>().ok())
                    .collect::<Vec<_>>()
            ),
            Value::Null,
        ),
        Variant::String(value) => ("text", json!(value), Value::Null),
        Variant::ContentId(value) if slot.name == "AnimationId" => (
            "text",
            json!(value),
            json!({ "suggestions": animation_keys(document, value) }),
        ),
        Variant::ContentId(value) => match document.arena().get(id) {
            Some(node)
                if super::references::content_accepts(node.class, slot.name)
                    != (&[][..], &[][..]) =>
            {
                (
                    "content",
                    json!(value),
                    super::references::content_extras(node.class, slot.name, value),
                )
            }
            _ => ("text", json!(value), Value::Null),
        },
        Variant::Vector2(axes) => ("vector2", json!(axes), Value::Null),
        Variant::Vector3(axes) => ("vector3", vector(*axes), Value::Null),
        Variant::Color(color) => ("color", channels(*color), Value::Null),
        Variant::Enum(item) => (
            "select",
            json!(enums::enum_item_name(item.enum_name, item.value).unwrap_or("")),
            json!({"options": enum_choices(slot)}),
        ),
        Variant::UDim2([x, y]) => (
            "udim2",
            json!([x.scale, x.offset, y.scale, y.offset]),
            Value::Null,
        ),
        Variant::UDim(value) => ("udim", json!([value.scale, value.offset]), Value::Null),
        Variant::Instance(target) => (
            "ref",
            json!(
                target
                    .and_then(|target| document.arena().get(target))
                    .map(|node| node.name.as_str())
                    .unwrap_or("")
            ),
            super::references::instance_extras(
                document,
                id,
                slot.name,
                super::references::reference_class(document, id, slot.name),
                *target,
            ),
        ),
        Variant::PhysicalProperties(properties) => (
            "text",
            json!(format!(
                "{}, {}, {}, {}, {}",
                properties.density,
                properties.friction,
                properties.elasticity,
                properties.friction_weight,
                properties.elasticity_weight,
            )),
            Value::Null,
        ),
        Variant::Nil
            if matches!(
                slot.name,
                "CustomPhysicalProperties" | "Collider.CustomPhysicalProperties"
            ) =>
        {
            let _ = id;
            ("text", json!(""), Value::Null)
        }
        _ => ("text", json!("—"), Value::Null),
    }
}

fn particle_curve(document: &StudioDocument, id: InstanceId, name: &str) -> Option<&'static str> {
    let emitter = document
        .arena()
        .get(id)
        .is_some_and(|node| node.class == asterune_game_core::instance::ClassId::ParticleEmitter);
    if !emitter {
        return None;
    }
    match name {
        "Lifetime" | "Speed" | "Rotation" | "RotSpeed" | "FlipbookFramerate" => Some("range"),
        "Size" | "Transparency" | "Squash" => Some("numberSequence"),
        "Color" => Some("colorSequence"),
        _ => None,
    }
}

fn animation_keys(document: &StudioDocument, current: &str) -> Vec<String> {
    use asterune_core_scripts::native::character_clips::{CLIP_PREFIX, shipped_names};
    let mut keys: Vec<String> = shipped_names()
        .into_iter()
        .map(|name| format!("clip://{CLIP_PREFIX}{name}"))
        .chain(
            document
                .arena()
                .iter()
                .flat_map(|node| match &node.component {
                    InstanceComponent::Animation(animation) => vec![animation.animation_id.clone()],
                    InstanceComponent::Animations(service) => {
                        service.clips.keys().cloned().collect()
                    }
                    _ => Vec::new(),
                }),
        )
        .chain([current.to_owned()])
        .filter(|key| !key.is_empty())
        .collect();
    keys.sort();
    keys.dedup();
    keys
}

fn collision_groups(document: &StudioDocument, current: &str) -> Vec<String> {
    type Known = Option<(
        (u64, (u64, u64, usize)),
        std::rc::Rc<std::collections::BTreeSet<String>>,
    )>;
    thread_local! {
        static KNOWN: std::cell::RefCell<Known> = const { std::cell::RefCell::new(None) };
    }
    let key = (document.load_token(), super::document_key(document));
    let held = KNOWN.with_borrow_mut(|known| match known {
        Some((at, names)) if *at == key => std::rc::Rc::clone(names),
        _ => {
            let names: std::collections::BTreeSet<String> = document
                .arena()
                .iter()
                .filter_map(|node| match &node.component {
                    InstanceComponent::Object(object) => object
                        .collider
                        .as_ref()
                        .map(|collider| collider.collision_group_name()),
                    _ => None,
                })
                .collect::<std::collections::BTreeSet<&str>>()
                .into_iter()
                .map(str::to_owned)
                .collect();
            let names = std::rc::Rc::new(names);
            *known = Some((key, std::rc::Rc::clone(&names)));
            names
        }
    });
    let mut names: std::collections::BTreeSet<&str> = held.iter().map(String::as_str).collect();
    names.insert("Default");
    names.insert(current);
    names
        .into_iter()
        .filter(|name| !name.is_empty())
        .map(str::to_owned)
        .collect()
}

fn number_range(document: &StudioDocument, id: InstanceId, slot: &PropertySlot) -> Value {
    if matches!(
        slot.name,
        "Transparency"
            | "Reflectance"
            | "Renderable.Transparency"
            | "Renderable.Reflectance"
            | "BackgroundTransparency"
            | "TextTransparency"
            | "ImageTransparency"
    ) {
        return json!({"min": 0.0, "max": 1.0});
    }
    let Some((min, max)) = document
        .arena()
        .get(id)
        .and_then(|node| reflection::number_range(node.class, slot.name))
    else {
        return Value::Null;
    };
    let mut range = json!({"min": min});
    if max.is_finite() {
        range["max"] = json!(max);
    }
    range
}

fn variant_choices(document: &StudioDocument, id: InstanceId, current: &str) -> Vec<Value> {
    let arena = document.arena();
    let material = arena
        .object(id)
        .and_then(|object| object.renderable.as_ref())
        .map(|look| look.material);
    let service = arena
        .iter()
        .find(|node| node.class == ClassId::Materials)
        .map(|node| node.id);
    let mut own = Vec::new();
    let mut others = Vec::new();
    for node in arena.iter() {
        let InstanceComponent::MaterialVariant(variant) = &node.component else {
            continue;
        };
        if !service.is_some_and(|service| arena.is_descendant_of(node.id, service)) {
            continue;
        }
        let base = material_name(variant.base_material);
        let summary = variant_summary(variant);
        if Some(variant.base_material) == material {
            own.push((node.name.clone(), summary));
        } else {
            let hint = if summary.is_empty() {
                tr!("properties.messages.base_material_base", base = base)
            } else {
                tr!(
                    "properties.messages.base_material_base_summary",
                    base = base,
                    summary = summary
                )
            };
            others.push((node.name.clone(), hint));
        }
    }
    own.sort();
    own.dedup_by(|a, b| a.0 == b.0);
    others.retain(|other| !own.iter().any(|own| own.0 == other.0));
    others.sort();
    others.dedup_by(|a, b| a.0 == b.0);
    let mut options = vec![
        json!({"id": "", "label": tr!("settings.accessibility.none"), "hint": tr!("properties.labels.material_own_look")}),
    ];
    for (name, hint) in own.into_iter().chain(others) {
        options.push(if hint.is_empty() {
            json!({"id": name, "label": name})
        } else {
            json!({"id": name, "label": name, "hint": hint})
        });
    }
    if !current.is_empty() && !options.iter().any(|option| option["id"] == current) {
        options.push(json!({
            "id": current,
            "label": current,
            "hint": tr!("properties.messages.no_matching_material_variant_material_service"),
        }));
    }
    if let Some(material) = material {
        let base = material_name(material);
        options.push(json!({
            "id": NEW_VARIANT,
            "label": tr!("properties.actions.new_variant_base", base = base),
            "hint": tr!("properties.messages.creates_material_service_variant_matching_object_opens"),
        }));
    }
    options
}

pub(super) const NEW_VARIANT: &str = "\u{1}new";

fn variant_summary(variant: &MaterialVariantComponent) -> String {
    let channels = &variant.channels;
    let mut parts = Vec::new();
    if variant.material_asset.is_empty() {
        parts.push(tr!("properties.labels.default_set"));
    } else {
        parts.push(tr!(
            "properties.actions.set_set",
            set = variant.material_asset.as_str()
        ));
    }
    if variant.roughness >= 0.0 {
        parts.push(tr!(
            "properties.messages.roughness_value",
            value = variant.roughness
        ));
    }
    if variant.metalness >= 0.0 {
        parts.push(tr!(
            "properties.messages.metalness_value",
            value = variant.metalness
        ));
    }
    for (amount, name) in [
        (channels.clearcoat, tr!("properties.actions.clear_coat")),
        (channels.anisotropy, tr!("properties.labels.grain")),
        (channels.sheen, tr!("properties.labels.sheen")),
        (channels.transmission, tr!("properties.labels.transmission")),
        (channels.subsurface, tr!("properties.labels.subsurface")),
        (channels.parallax_depth, tr!("properties.labels.relief")),
        (channels.tiling_break, tr!("properties.labels.tiling_break")),
    ] {
        if amount > 0.0 {
            parts.push(name);
        }
    }
    if channels.specular_tint != [1.0, 1.0, 1.0] {
        parts.push(tr!("properties.labels.tinted_reflection"));
    }
    if channels.emissive_strength > 0.0 {
        parts.push(tr!(
            "properties.messages.luminance_value_nits",
            value = channels.emissive_strength
        ));
    }
    parts.join(" · ")
}

fn material_name(id: u8) -> &'static str {
    enums::MATERIALS
        .get(usize::from(id))
        .map_or("Plastic", |(name, _)| *name)
}

fn material_asset_choices(current: &str) -> Vec<Value> {
    let mut options = vec![json!({
        "id": "",
        "label": tr!("properties.labels.built_in_material"),
    })];
    for asset in asterune_engine::installed_material_library().assets() {
        options.push(json!({"id": asset.id, "label": asset.name}));
    }
    if !current.is_empty() && !options.iter().any(|option| option["id"] == current) {
        options.push(json!({"id": current, "label": current}));
    }
    options
}

fn decorate(slot: &PropertySlot, mut row: Value) -> Value {
    if slot.deprecated {
        row["deprecated"] = json!(true);
    }
    if let Some(alias) = slot.alias_for {
        row["aliasFor"] = json!(alias);
    }
    if !slot.declared {
        row["undeclared"] = json!(true);
    }
    row
}

fn locked_row(name: &str, label: &str, kind: &str, value: Value, why: &str) -> Value {
    json!({
        "name": name,
        "label": label,
        "kind": kind,
        "value": value,
        "readOnly": true,
        "lockedBecause": why,
    })
}

#[derive(Clone, Copy, Eq, PartialEq)]
enum Subject {
    Object,
    Gui,
    Lighting,
    Camera,
    World,
    Terrain,
    Other,
}

impl Subject {
    fn composes(self) -> bool {
        matches!(
            self,
            Self::Object | Self::Gui | Self::Lighting | Self::Camera
        )
    }

    fn of(node: &InstanceNode) -> Self {
        match &node.component {
            InstanceComponent::Object(_) => Self::Object,
            InstanceComponent::GuiObject(_) | InstanceComponent::GuiLayer(_) => Self::Gui,
            InstanceComponent::Environment(_) => Self::Lighting,
            InstanceComponent::WorldSettings(_) => Self::World,
            InstanceComponent::Camera(_) => Self::Camera,
            InstanceComponent::Terrain(_) => Self::Terrain,
            _ => Self::Other,
        }
    }
}

const PLACEMENTS: &[(Subject, &str, &[&str])] = &[
    (
        Subject::Object,
        "Transform",
        &[
            "Transform",
            "LocalTransform",
            "Position",
            "Rotation",
            "LocalPosition",
            "Locked",
        ],
    ),
    (
        Subject::Lighting,
        "Sun",
        &[
            "ClockTime",
            "TimeOfDay",
            "GeographicLatitude",
            "Brightness",
            "GlobalShadows",
            "ShadowSoftness",
            "ColorShift_Top",
            "ColorShift_Bottom",
        ],
    ),
    (
        Subject::Lighting,
        "Exposure",
        &[
            "ExposureCompensation",
            "Tonemapper",
            "ExposureMode",
            "MinExposure",
            "MaxExposure",
            "AdaptationSpeed",
        ],
    ),
    (
        Subject::Lighting,
        "Ambient and Fog",
        &[
            "Ambient",
            "OutdoorAmbient",
            "AmbientBrightness",
            "FogColor",
            "FogStart",
            "FogEnd",
        ],
    ),
    (
        Subject::Lighting,
        "Renderer",
        &[
            "Style",
            "Outlines",
            "EnvironmentDiffuseScale",
            "EnvironmentSpecularScale",
        ],
    ),
    (
        Subject::World,
        "Streaming",
        &[
            "StreamingEnabled",
            "StreamingMinRadius",
            "StreamingTargetRadius",
        ],
    ),
];

type Sections = &'static [(&'static str, &'static [&'static str])];

const GUI_SECTIONS: Sections = &[
    (
        "Transform",
        &[
            "Position",
            "Size",
            "AnchorPoint",
            "Rotation",
            "AutomaticSize",
            "SizeConstraint",
            "Grow",
            "LayoutOrder",
            "ZIndex",
        ],
    ),
    (
        "Appearance",
        &[
            "Visible",
            "BackgroundColor",
            "BackgroundTransparency",
            "Opacity",
            "BorderColor",
            "BorderSizePixel",
            "BorderMode",
            "CornerRadius",
            "Corners",
            "ClipsDescendants",
        ],
    ),
    (
        "Text",
        &[
            "Text",
            "PlaceholderText",
            "TextColor",
            "PlaceholderColor",
            "TextSize",
            "FontFace",
            "FontWeight",
            "FontStyle",
            "FontMono",
            "TextScaled",
            "TextWrapped",
            "TextTruncate",
            "TextXAlignment",
            "TextYAlignment",
            "RichText",
            "LineHeight",
            "LetterSpacing",
            "TextTransparency",
            "TextStrokeColor",
            "TextStrokeTransparency",
            "MaxVisibleGraphemes",
            "MultiLine",
            "TextEditable",
            "ClearTextOnFocus",
        ],
    ),
    (
        "Image",
        &[
            "Image",
            "ImageColor",
            "ImageTransparency",
            "ScaleType",
            "SliceCenter",
            "SliceScale",
            "TileSize",
            "ImageRectOffset",
            "ImageRectSize",
            "ResampleMode",
            "HoverImage",
            "PressedImage",
        ],
    ),
    (
        "Input",
        &[
            "Active",
            "Interactable",
            "CatchesPointer",
            "InputSink",
            "AutoButtonColor",
            "Modal",
        ],
    ),
    (
        "Focus",
        &[
            "Focusable",
            "FocusOrder",
            "FocusScope",
            "ArrowKeys",
            "ShowFocusRing",
            "FocusRing",
            "NextFocusUp",
            "NextFocusDown",
            "NextFocusLeft",
            "NextFocusRight",
            "ActiveDescendant",
        ],
    ),
    (
        "Accessibility",
        &[
            "AccessibleName",
            "AccessibleDescription",
            "AccessibleRole",
            "AccessibleHidden",
            "AccessibleChecked",
            "AccessibleExpanded",
            "AccessibleSelected",
            "AccessibleValue",
            "AccessibleMin",
            "AccessibleMax",
            "AccessibleText",
            "AccessibleCaret",
        ],
    ),
    (
        "Screen",
        &[
            "Enabled",
            "DisplayOrder",
            "IgnoreGuiInset",
            "ZIndexBehavior",
        ],
    ),
];

const CAMERA_SECTIONS: Sections = &[
    ("Transform", &["Transform", "Focus"]),
    (
        "Projection",
        &[
            "ProjectionType",
            "FieldOfView",
            "OrthographicSize",
            "NearClip",
            "ViewDistance",
            "CullingMask",
            "ViewportSize",
        ],
    ),
    ("Control", &["HeadLocked"]),
];

const LIGHT_SECTIONS: Sections = &[
    (
        "Light",
        &[
            "Enabled",
            "Color",
            "Brightness",
            "Temperature",
            "Range",
            "Angle",
            "Face",
            "Width",
            "Height",
            "TwoSided",
        ],
    ),
    ("Shadows", &["Shadows", "ContactShadows", "SourceRadius"]),
    (
        "Rendering",
        &[
            "Volumetric",
            "VolumetricIntensity",
            "Texture",
            "IesProfile",
            "RenderLayer",
        ],
    ),
];

const SOUND_SECTIONS: Sections = &[
    (
        "Playback",
        &[
            "Asset",
            "Volume",
            "PlaybackSpeed",
            "Looped",
            "Playing",
            "PlaybackPosition",
            "Duration",
            "PlayOnRemove",
            "SoundGroup",
        ],
    ),
    (
        "3D sound",
        &["RollOffMode", "RolloffMinDistance", "RolloffMaxDistance"],
    ),
    (
        "Ducking",
        &["DuckedBy", "DuckAmount", "DuckAttack", "DuckRelease"],
    ),
];

const EMITTER_SECTIONS: Sections = &[
    (
        "Emission",
        &[
            "Enabled",
            "Preset",
            "Rate",
            "Lifetime",
            "Speed",
            "SpeedRange",
            "EmissionDirection",
            "VelocitySpread",
            "EmitFromSurface",
            "VelocityInheritance",
            "Seed",
        ],
    ),
    (
        "Appearance",
        &[
            "Texture",
            "Color",
            "SecondaryColor",
            "Size",
            "Transparency",
            "Squash",
            "Opacity",
            "Orientation",
            "Brightness",
            "LightEmission",
            "LightInfluence",
            "VolumetricEmission",
            "ZOffset",
            "Shader",
        ],
    ),
    (
        "Motion",
        &[
            "Acceleration",
            "Drag",
            "LockedToObject",
            "Rotation",
            "RotSpeed",
            "RiseVelocity",
            "Heat",
        ],
    ),
    (
        "Flipbook",
        &[
            "FlipbookLayout",
            "FlipbookMode",
            "FlipbookFramerate",
            "FlipbookStartRandom",
        ],
    ),
    (
        "Collision",
        &[
            "WorldCollision",
            "CollisionMode",
            "Bounciness",
            "CollisionFriction",
        ],
    ),
    (
        "Sub-emitters",
        &["SubEmitter", "SubEmitterTrigger", "SubEmitterCount"],
    ),
];

const SCRIPT_SECTIONS: Sections = &[("Script", &["Source", "CompileStatus"])];

fn family_sections(class: asterune_game_core::instance::ClassId, subject: Subject) -> Sections {
    use asterune_game_core::instance::ClassId;
    if matches!(class.name(), "Script" | "LocalScript" | "ModuleScript") {
        return SCRIPT_SECTIONS;
    }
    match (subject, class) {
        (Subject::Gui, _) => GUI_SECTIONS,
        (Subject::Camera, _) => CAMERA_SECTIONS,
        (
            _,
            ClassId::PointLight | ClassId::SpotLight | ClassId::SurfaceLight | ClassId::AreaLight,
        ) => LIGHT_SECTIONS,
        (_, ClassId::Sound) => SOUND_SECTIONS,
        (_, ClassId::ParticleEmitter) => EMITTER_SECTIONS,
        _ => &[],
    }
}

fn group_for(slot: &PropertySlot, subject: Subject, sections: Sections) -> &'static str {
    match slot.name {
        "Name" | "Parent" | "Archivable" => return "Instance",
        "Geometry.Size" if subject == Subject::Object => return "Transform",
        _ => {}
    }
    for (section, names) in sections {
        if names.contains(&slot.name) {
            return section;
        }
    }
    for (wanted, group, names) in PLACEMENTS {
        if *wanted == subject && names.contains(&slot.name) {
            return group;
        }
    }
    if subject.composes()
        && let Some((kind, _)) = slot.name.split_once('.')
        && let Some(kind) = asterune_game_core::instance::object::ComponentKind::from_name(kind)
    {
        return kind.name();
    }
    match slot.category {
        PropertyCategory::Data => "Data",
        PropertyCategory::Appearance => "Appearance",
        PropertyCategory::Behavior => "Behavior",
        PropertyCategory::State => "State",
    }
}

const GROUP_ORDER: &[&str] = &[
    "Instance",
    "Transform",
    "Geometry",
    "Renderable",
    "Collider",
    "RigidBody",
    "Climbable",
    "LodGroup",
    "Animator",
    "Appearance",
    "Water",
    "Sun",
    "Exposure",
    "Ambient and Fog",
    "Data",
    "Behavior",
    "Physics",
    "Sun and Moon",
    "Renderer",
    "Advanced",
    "Streaming",
    "State",
    "Layout",
    "Padding",
    "Scale",
    "SizeLimit",
    "TextSizeLimit",
    "AspectRatio",
    "Corner",
    "Stroke",
    "Outline",
    "Gradient",
    "Shadow",
    "InnerShadow",
    "Backdrop",
    "Effect",
];

fn group_label(name: &str) -> String {
    match name {
        "Instance" => tr!("properties.labels.instance"),
        "Transform" => tr!("common.labels.transform"),
        "Appearance" => tr!("common.labels.appearance"),
        "Sun" => tr!("properties.labels.sun"),
        "Exposure" => tr!("common.labels.exposure"),
        "Ambient and Fog" => tr!("properties.labels.ambient_fog"),
        "Data" => tr!("properties.labels.data"),
        "Behavior" => tr!("properties.labels.behavior"),
        "Physics" => tr!("common.labels.physics"),
        "Sun and Moon" => tr!("properties.labels.sun_moon"),
        "Renderer" => tr!("properties.labels.renderer"),
        "Advanced" => tr!("properties.labels.advanced"),
        "Streaming" => tr!("common.labels.streaming"),
        "State" => tr!("properties.labels.state"),
        "Look" => tr!("common.labels.look"),
        "Water" => tr!("properties.labels.water"),
        "Text" => tr!("properties.sections.text"),
        "Image" => tr!("properties.sections.image"),
        "Input" => tr!("properties.sections.input"),
        "Gamepad navigation" => tr!("properties.sections.gamepad_navigation"),
        "Screen" => tr!("properties.sections.screen"),
        "Projection" => tr!("properties.sections.projection"),
        "Control" => tr!("properties.sections.control"),
        "Light" => tr!("properties.sections.light"),
        "Shadows" => tr!("properties.sections.shadows"),
        "Rendering" => tr!("properties.sections.rendering"),
        "Playback" => tr!("properties.sections.playback"),
        "3D sound" => tr!("properties.sections.spatial_sound"),
        "Ducking" => tr!("properties.sections.ducking"),
        "Emission" => tr!("properties.sections.emission"),
        "Motion" => tr!("properties.sections.motion"),
        "Flipbook" => tr!("properties.sections.flipbook"),
        "Collision" => tr!("properties.sections.collision"),
        "Sub-emitters" => tr!("properties.sections.sub_emitters"),
        "Script" => tr!("properties.sections.script"),
        other => other.to_owned(),
    }
}

fn lock_reason(lock: PropertyLock) -> String {
    match lock {
        PropertyLock::ReadOnly => tr!("properties.labels.read_only_engine_derived"),
        PropertyLock::Restricted => tr!("properties.labels.restricted_engine"),
        PropertyLock::Opaque => tr!("properties.labels.stored_binary_data"),
        PropertyLock::Unbacked => tr!("properties.labels.not_stored"),
    }
}

fn group_rank(name: &str, sections: Sections) -> (usize, usize) {
    let rank = |name: &str| {
        GROUP_ORDER
            .iter()
            .position(|candidate| *candidate == name)
            .unwrap_or(GROUP_ORDER.len())
    };
    match sections.iter().position(|(section, _)| *section == name) {
        Some(index) => (rank("Transform"), index + 1),
        None => (rank(name), 0),
    }
}

fn starts_closed(name: &str) -> bool {
    matches!(
        name,
        "State" | "Renderer" | "Advanced" | "Streaming" | "Gamepad navigation" | "Ducking"
    )
}

fn class_name(document: &StudioDocument, id: InstanceId) -> &'static str {
    document
        .arena()
        .get(id)
        .map_or("this instance", |node| node.class.name())
}

fn from_wire(
    document: &StudioDocument,
    id: InstanceId,
    current: &Variant,
    value: &Value,
    name: &str,
) -> anyhow::Result<Variant> {
    Ok(match current {
        Variant::Bool(_) => Variant::Bool(value.as_bool().unwrap_or_default()),
        Variant::Int(_) => Variant::Int(
            value
                .as_i64()
                .or_else(|| value.as_f64().map(|value| value as i64))
                .ok_or_else(|| {
                    anyhow::anyhow!("{}", tr!("properties.messages.name_number", name = name))
                })?,
        ),
        Variant::Float(_) => Variant::Float(match value {
            Value::String(text) if text.eq_ignore_ascii_case("inf") => f64::INFINITY,
            Value::String(text) if text.eq_ignore_ascii_case("-inf") => f64::NEG_INFINITY,
            other => other.as_f64().ok_or_else(|| {
                anyhow::anyhow!("{}", tr!("properties.messages.name_number", name = name))
            })?,
        }),
        Variant::String(_) if value.is_array() => Variant::String(
            value
                .as_array()
                .into_iter()
                .flatten()
                .filter_map(Value::as_f64)
                .map(|number| ((number * 10_000.0).round() / 10_000.0).to_string())
                .collect::<Vec<_>>()
                .join(" "),
        ),
        Variant::String(_) => Variant::String(text(value)),
        Variant::ContentId(_) => Variant::ContentId(text(value)),
        Variant::Vector2(_) => Variant::Vector2(vec2(value)?),
        Variant::Vector3(_) => Variant::Vector3(vec3(value)?),
        Variant::Color(_) => Variant::Color(from_channels(value)?),
        Variant::Enum(EnumValue { enum_name, .. }) => {
            let chosen = value.as_str().unwrap_or_default();
            Variant::Enum(EnumValue {
                enum_name,
                value: enums::enum_item_value(enum_name, chosen).ok_or_else(|| {
                    anyhow::anyhow!(
                        "{}",
                        tr!(
                            "properties.errors.invalid_option_chosen",
                            chosen = format!("{:?}", chosen)
                        )
                    )
                })?,
            })
        }
        Variant::UDim2(_) => {
            let axes = value
                .as_array()
                .filter(|axes| axes.len() == 4)
                .ok_or_else(|| {
                    anyhow::anyhow!("{}", tr!("properties.messages.name_udim2", name = name))
                })?;
            let number = |index: usize| axes[index].as_f64().unwrap_or_default();
            Variant::UDim2([
                UDimValue {
                    scale: number(0) as f32,
                    offset: number(1) as i32,
                },
                UDimValue {
                    scale: number(2) as f32,
                    offset: number(3) as i32,
                },
            ])
        }
        Variant::UDim(_) => match value {
            Value::Array(parts) if parts.len() == 2 => Variant::UDim(UDimValue {
                scale: parts[0].as_f64().unwrap_or_default() as f32,
                offset: parts[1].as_f64().unwrap_or_default().round() as i32,
            }),
            other => Variant::UDim(UDimValue {
                scale: 0.0,
                offset: other
                    .as_f64()
                    .ok_or_else(|| {
                        anyhow::anyhow!("{}", tr!("properties.messages.name_udim", name = name))
                    })?
                    .round() as i32,
            }),
        },
        Variant::Instance(_) => {
            Variant::Instance(super::references::parse(document, id, value, name, None)?)
        }
        Variant::PhysicalProperties(_) | Variant::Nil => physical_properties(value)?,
        _ => {
            return Err(anyhow::anyhow!(
                "{}",
                tr!(
                    "properties.errors.name_not_editable_value_panel",
                    name = name
                )
            ));
        }
    })
}

fn physical_properties(value: &Value) -> anyhow::Result<Variant> {
    let text = text(value);
    if text.trim().is_empty() {
        return Ok(Variant::Nil);
    }
    let numbers: Vec<f32> = text
        .split(',')
        .map(|field| field.trim().parse::<f32>())
        .collect::<Result<_, _>>()
        .map_err(|_| {
            anyhow::anyhow!(
                "expected density, friction, elasticity, frictionWeight, elasticityWeight"
            )
        })?;
    let [
        density,
        friction,
        elasticity,
        friction_weight,
        elasticity_weight,
    ] = numbers[..]
    else {
        return Err(anyhow::anyhow!(
            "expected five numbers: density, friction, elasticity, frictionWeight, elasticityWeight"
        ));
    };
    Ok(Variant::PhysicalProperties(
        asterune_game_core::PhysicalProperties::custom(
            density,
            friction,
            elasticity,
            friction_weight,
            elasticity_weight,
        ),
    ))
}

fn with_half(frame: &TransformValue, half: &str, value: &Value) -> anyhow::Result<TransformValue> {
    Ok(match half {
        "Position" => TransformValue {
            position: vec3(value)?,
            rotation: frame.rotation,
        },
        "Rotation" => {
            let [x, y, z] = vec3(value)?;
            TransformValue {
                position: frame.position,
                rotation: glam::Quat::from_euler(
                    glam::EulerRot::XYZ,
                    x.to_radians(),
                    y.to_radians(),
                    z.to_radians(),
                )
                .to_array(),
            }
        }
        other => {
            return Err(anyhow::anyhow!(
                "{}",
                tr!("properties.messages.transform_missing_other", other = other)
            ));
        }
    })
}

fn transform_labels(label: &str) -> (String, String) {
    if label == "Transform" {
        (
            transform_half_label("Position"),
            transform_half_label("Rotation"),
        )
    } else {
        (format!("{label} position"), format!("{label} rotation"))
    }
}

fn finite(value: f64) -> Value {
    if value.is_finite() {
        json!(value)
    } else {
        Value::Null
    }
}

fn text(value: &Value) -> String {
    match value {
        Value::String(value) => value.clone(),
        Value::Null => String::new(),
        other => other.to_string(),
    }
}

fn vector(axes: [f32; 3]) -> Value {
    let plain = |axis: f32| {
        let rounded = (axis * 1000.0).round() / 1000.0;
        if rounded == 0.0 { 0.0 } else { rounded }
    };
    json!([plain(axes[0]), plain(axes[1]), plain(axes[2])])
}

fn channels(color: [f32; 3]) -> Value {
    json!(color.map(|channel| (channel.clamp(0.0, 1.0) * 255.0).round()))
}

fn from_channels(value: &Value) -> anyhow::Result<[f32; 3]> {
    Ok(vec3(value)?.map(|channel| (channel / 255.0).clamp(0.0, 1.0)))
}

fn vec2(value: &Value) -> anyhow::Result<[f32; 2]> {
    let axes = value
        .as_array()
        .filter(|axes| axes.len() == 2)
        .ok_or_else(|| anyhow::anyhow!("expected two numbers"))?;
    Ok([
        axes[0].as_f64().unwrap_or_default() as f32,
        axes[1].as_f64().unwrap_or_default() as f32,
    ])
}

fn vec3(value: &Value) -> anyhow::Result<[f32; 3]> {
    let axes = value
        .as_array()
        .filter(|axes| axes.len() == 3)
        .ok_or_else(|| anyhow::anyhow!("expected three numbers"))?;
    Ok([
        axes[0].as_f64().unwrap_or_default() as f32,
        axes[1].as_f64().unwrap_or_default() as f32,
        axes[2].as_f64().unwrap_or_default() as f32,
    ])
}

#[cfg(test)]
mod tests;
