use anyhow::{Result, anyhow};
use asterune_game_core::Payload;
use asterune_game_core::instance::ecs::{
    ComponentDef, DefinitionStatus, FieldDef, FieldType, FieldValue, Replicate,
};
use asterune_game_core::instance::{ClassId, InstanceArena, InstanceId};
use serde_json::{Value, json};

use crate::i18n::tr;
use crate::{StudioDocument, i18n};

pub(super) const PREFIX: &str = "component:";

pub(super) fn groups(document: &StudioDocument, id: InstanceId) -> Vec<Value> {
    let arena = document.arena();
    let store = arena.components();
    let mut groups = Vec::new();
    for key in arena.component_keys_of(id) {
        let Some(def) = store.definition(key) else {
            continue;
        };
        let values = arena.component_values(id, key).unwrap_or_default();
        let rows: Vec<Value> = def
            .fields
            .iter()
            .zip(&values)
            .map(|(field, value)| {
                let mut row = row(arena, def, field, value);
                if let (FieldType::Ref { class, .. }, FieldValue::Ref(target)) = (&field.ty, value)
                    && let Value::Object(extras) = super::references::instance_extras(
                        document,
                        id,
                        &field.name,
                        class.as_deref(),
                        *target,
                    )
                {
                    for (key, value) in extras {
                        if key != "create" {
                            row[key] = value;
                        }
                    }
                }
                row
            })
            .collect();
        let definition = arena.definition_of(&def.name);
        groups.push(json!({
            "name": def.name,
            "properties": rows,
            "collapsed": false,
            "component": {
                "name": def.name,
                "doc": def.options.doc,
                "definition": definition,
                "warning": relevance_warning(document, id, def, definition),
            },
        }));
    }
    for name in arena.orphan_components_of(id) {
        let reason = arena
            .iter()
            .find(|node| node.class == ClassId::ComponentDefinition && node.name == name)
            .and_then(|node| match arena.definition_status(node.id) {
                Some(DefinitionStatus::Error(text)) => Some(format!("{name}: {text}")),
                _ => None,
            })
            .unwrap_or_else(|| tr!("shell.messages.name_no_definition_place", name = name));
        let saved = arena
            .component_key(&name)
            .and_then(|key| arena.orphan_component_json(id, key))
            .unwrap_or("{}")
            .to_owned();
        groups.push(json!({
            "name": name,
            "properties": [{
                "name": format!("{PREFIX}{name}"),
                "label": tr!("common.states.saved"),
                "kind": "text",
                "value": saved,
                "readOnly": true,
                "lockedBecause": tr!("shell.labels.preserved_saved"),
            }],
            "collapsed": false,
            "component": {
                "name": name,
                "orphan": true,
                "reason": reason,
            },
        }));
    }
    groups
}

fn row(arena: &InstanceArena, def: &ComponentDef, field: &FieldDef, value: &FieldValue) -> Value {
    let value = match value {
        FieldValue::Ref(target) => json!(
            target
                .and_then(|target| arena.get(target))
                .map(|node| node.name.as_str())
                .unwrap_or("")
        ),
        other => to_wire(other),
    };
    let mut row = json!({
        "name": format!("{PREFIX}{}.{}", def.name, field.name),
        "label": field.name,
        "kind": kind(&field.ty),
        "value": value,
    });
    if !field.doc.is_empty() {
        row["doc"] = json!(field.doc);
    }
    match &field.ty {
        FieldType::Number { min, max, step } => {
            if let Some(min) = min {
                row["min"] = json!(min);
            }
            if let Some(max) = max {
                row["max"] = json!(max);
            }
            if let Some(step) = step {
                row["step"] = json!(step);
            }
        }
        FieldType::Integer { min, max } => {
            if let Some(min) = min {
                row["min"] = json!(min);
            }
            if let Some(max) = max {
                row["max"] = json!(max);
            }
        }
        FieldType::Enum(members) => {
            row["options"] = json!(members.names());
        }
        FieldType::Ref { class, on_destroy } if field.doc.is_empty() => {
            row["doc"] = json!(match class.as_deref() {
                Some(class) => tr!(
                    "shell.messages.class_instance_reference_name_destruction_action",
                    class = class,
                    action = on_destroy.name()
                ),
                None => tr!(
                    "shell.messages.instance_reference_name_destruction_action",
                    action = on_destroy.name()
                ),
            });
        }
        FieldType::Transform => {
            row["readOnly"] = json!(true);
            row["lockedBecause"] = json!(tr!("shell.messages.transform_field_controlled_script"));
        }
        ty if ty.is_composite() => {
            row["readOnly"] = json!(true);
            row["lockedBecause"] = json!(tr!(
                "shell.messages.kind_field_controlled_script",
                kind = ty.name()
            ));
        }
        _ => {}
    }
    row
}

fn kind(ty: &FieldType) -> &'static str {
    match ty {
        FieldType::Number { .. } | FieldType::Integer { .. } => "number",
        FieldType::Boolean => "bool",
        FieldType::String { .. } => "text",
        FieldType::Enum(_) => "select",
        FieldType::Vector2 => "vector2",
        FieldType::Vector3 => "vector3",
        FieldType::Color => "color",
        FieldType::UDim2 => "udim2",
        FieldType::Ref { .. } => "ref",
        FieldType::Transform => "text",
        FieldType::List { .. }
        | FieldType::Map { .. }
        | FieldType::Struct(_)
        | FieldType::Optional(_)
        | FieldType::Buffer { .. } => "text",
    }
}

pub(super) fn to_wire(value: &FieldValue) -> Value {
    match value {
        FieldValue::Bool(value) => json!(value),
        FieldValue::Int(value) => json!(value),
        FieldValue::Float(value) => json!(value),
        FieldValue::String(value) | FieldValue::Enum(value) => json!(value),
        FieldValue::Vector2(value) => json!(value),
        FieldValue::Vector3(value) => json!(value),
        FieldValue::Color(value) => json!(
            value
                .iter()
                .map(|channel| (channel.clamp(0.0, 1.0) * 255.0).round() as u8)
                .collect::<Vec<_>>()
        ),
        FieldValue::UDim2 { x, y } => json!([x.0, x.1, y.0, y.1]),
        FieldValue::Transform { position, .. } => {
            json!(format!("{}, {}, {}", position[0], position[1], position[2]))
        }
        FieldValue::Ref(target) => json!(target),
        FieldValue::Nil => json!("nil"),
        FieldValue::List(_)
        | FieldValue::Map(_)
        | FieldValue::Struct(_)
        | FieldValue::Buffer(_) => {
            json!(value.describe())
        }
    }
}

pub(super) fn from_wire(field: &FieldDef, value: &Value) -> Option<FieldValue> {
    let numbers = |count: usize| -> Option<Vec<f64>> {
        let list = value.as_array()?;
        (list.len() == count)
            .then(|| list.iter().map(Value::as_f64).collect::<Option<Vec<f64>>>())
            .flatten()
            .filter(|values| values.iter().all(|value| value.is_finite()))
    };
    Some(match &field.ty {
        FieldType::Number { .. } => FieldValue::Float(value.as_f64().filter(|v| v.is_finite())?),
        FieldType::Integer { .. } => {
            let number = value.as_f64()?;
            if number.fract() != 0.0 {
                return None;
            }
            FieldValue::Int(number as i64)
        }
        FieldType::Boolean => FieldValue::Bool(value.as_bool()?),
        FieldType::String { .. } => FieldValue::String(value.as_str()?.to_owned()),
        FieldType::Enum(_) => FieldValue::Enum(value.as_str()?.to_owned()),
        FieldType::Vector2 => {
            let axes = numbers(2)?;
            FieldValue::Vector2([axes[0] as f32, axes[1] as f32])
        }
        FieldType::Vector3 => {
            let axes = numbers(3)?;
            FieldValue::Vector3([axes[0] as f32, axes[1] as f32, axes[2] as f32])
        }
        FieldType::Color => {
            let channels = numbers(3)?;
            FieldValue::Color([
                (channels[0].clamp(0.0, 255.0) / 255.0) as f32,
                (channels[1].clamp(0.0, 255.0) / 255.0) as f32,
                (channels[2].clamp(0.0, 255.0) / 255.0) as f32,
            ])
        }
        FieldType::UDim2 => {
            let parts = numbers(4)?;
            FieldValue::UDim2 {
                x: (parts[0] as f32, parts[1].round() as i32),
                y: (parts[2] as f32, parts[3].round() as i32),
            }
        }
        FieldType::Transform
        | FieldType::Ref { .. }
        | FieldType::List { .. }
        | FieldType::Map { .. }
        | FieldType::Struct(_)
        | FieldType::Optional(_)
        | FieldType::Buffer { .. } => return None,
    })
}

pub(super) fn set(
    document: &mut StudioDocument,
    id: InstanceId,
    name: &str,
    value: &Value,
) -> Result<()> {
    let (component, field) = name.split_once('.').ok_or_else(|| {
        anyhow!(
            "{}",
            tr!("shell.errors.name_not_component_field", name = name)
        )
    })?;
    let def = {
        let arena = document.arena();
        let key = arena
            .component_key(component)
            .filter(|key| arena.has_component(id, *key))
            .ok_or_else(|| {
                anyhow!(
                    "{}",
                    tr!(
                        "document.messages.component_component_not_assigned_instance",
                        component = component
                    )
                )
            })?;
        arena.components().definition(key).cloned().ok_or_else(|| {
            anyhow!(
                "{}",
                tr!(
                    "shell.errors.component_component_not_defined_place",
                    component = component
                )
            )
        })?
    };
    let index = def.field_index(field).ok_or_else(|| {
        anyhow!(
            "{}",
            tr!(
                "shell.errors.field_field_not_found_component_component",
                component = component,
                field = field
            )
        )
    })?;
    if let FieldType::Ref { class, .. } = &def.fields[index].ty {
        let target = super::references::parse(document, id, value, name, class.as_deref())?;
        return document.set_component_field(id, component, field, FieldValue::Ref(target));
    }
    let typed = from_wire(&def.fields[index], value).ok_or_else(|| {
        anyhow!(
            "{component}.{field} expects {}, and the panel sent {value}",
            def.fields[index].ty.name()
        )
    })?;
    document.set_component_field(id, component, field, typed)
}

fn reaches_clients(arena: &InstanceArena, root: InstanceId, id: InstanceId) -> bool {
    let carried = |class: ClassId| {
        matches!(
            class,
            ClassId::Object | ClassId::Folder | ClassId::LightingScenario
        )
    };
    let mut chain = Vec::new();
    let mut at = Some(id);
    let mut service = None;
    while let Some(current) = at {
        let Some(node) = arena.get(current) else {
            return false;
        };
        if node.parent == Some(root) {
            service = Some(node.class);
            break;
        }
        chain.push(node.class);
        at = node.parent;
    }
    match service {
        None | Some(ClassId::Server) => false,
        Some(ClassId::World) => !chain.is_empty() && chain.iter().all(|class| carried(*class)),
        Some(_) => arena.get(id).is_some_and(|node| {
            node.class != ClassId::Script || asterune_game_core::side::reaches_clients(arena, id)
        }),
    }
}

fn relevance_warning(
    document: &StudioDocument,
    id: InstanceId,
    def: &ComponentDef,
    definition: Option<InstanceId>,
) -> Option<String> {
    let arena = document.arena();
    let root = document.root();
    let definition = definition?;
    if def.options.replicate == Some(Replicate::None) || !reaches_clients(arena, root, definition) {
        return None;
    }
    if reaches_clients(arena, root, id) {
        return None;
    }
    let class = arena.get(id)?.class.name();
    let article = if class.starts_with(['A', 'E', 'I', 'O', 'U']) {
        "an"
    } else {
        "a"
    };
    Some(format!(
        "Clients cannot receive {} on {article} {class} here. Move the component to an Object, Model, or Folder in World, or to Shared.",
        def.name
    ))
}

pub(super) fn picker(document: &StudioDocument, ids: &[InstanceId]) -> Value {
    let arena = document.arena();
    let store = arena.components();
    let root = document.root();
    let mut rows: Vec<Value> = Vec::new();
    let native = document.native_components();
    for key in store.defined() {
        let def = store.definition(key).expect("defined");
        let definition = arena.definition_of(&def.name);
        let package = document.package_of_component(&def.name);
        let declared = definition.is_none() && package.is_none() && native.contains(&def.name);
        if definition.is_none() && package.is_none() && !declared {
            continue;
        }
        let refused: Vec<&str> = ids
            .iter()
            .filter_map(|id| arena.get(*id))
            .filter(|node| !def.allows(node.class))
            .map(|node| node.class.name())
            .collect();
        let present = !ids.is_empty() && ids.iter().all(|id| arena.has_component(*id, key));
        let folder = match (definition, package) {
            (Some(definition), _) => folder_of(arena, root, definition),
            (None, Some(package)) => package.to_owned(),
            (None, None) => tr!("shell.labels.rust_game_components"),
        };
        let adds = also_adds(arena, def, ids);
        rows.push(json!({
            "name": def.name,
            "doc": def.options.doc,
            "folder": folder,
            "definition": definition,
            "native": declared,
            "fields": def.fields.iter().map(|field| field.name.clone()).collect::<Vec<_>>(),
            "allowed": refused.is_empty() && !ids.is_empty(),
            "present": present,
            "adds": adds,
            "reason": if ids.is_empty() {
                Value::from(tr!("shell.actions.select_target_instance_first"))
            } else if !refused.is_empty() {
                Value::from(tr!(
                    "shell.messages.component_component_unsupported_class_supported_classes_classes",
                    class = refused[0],
                    component = def.name.as_str(),
                    classes = i18n::list(&def.options.on, true)
                ))
            } else if present {
                Value::from(tr!("shell.labels.already_assigned_selection"))
            } else {
                Value::Null
            },
        }));
    }
    rows.sort_by(|a, b| {
        (a.text("folder"), a.text("name")).cmp(&(b.text("folder"), b.text("name")))
    });
    Value::Array(rows)
}

fn also_adds(arena: &InstanceArena, def: &ComponentDef, ids: &[InstanceId]) -> Vec<String> {
    let store = arena.components();
    let mut order: Vec<String> = Vec::new();
    let mut pending: Vec<String> = def.options.requires.clone();
    while let Some(name) = pending.pop() {
        if name == def.name || order.contains(&name) {
            continue;
        }
        let Some(key) = store.key(&name) else {
            continue;
        };
        if !ids.iter().any(|id| !arena.has_component(*id, key)) {
            continue;
        }
        order.push(name.clone());
        if let Some(required) = store.definition(key) {
            pending.extend(required.options.requires.iter().cloned());
        }
    }
    order
}

fn folder_of(arena: &InstanceArena, root: InstanceId, id: InstanceId) -> String {
    let mut names = Vec::new();
    let mut at = arena.get(id).and_then(|node| node.parent);
    while let Some(current) = at {
        if current == root {
            break;
        }
        let Some(node) = arena.get(current) else {
            break;
        };
        names.push(node.name.clone());
        at = node.parent;
    }
    names.reverse();
    names.join("/")
}
