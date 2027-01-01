use super::*;

pub(super) fn is_collection(value: &FieldValue) -> bool {
    matches!(
        value,
        FieldValue::List(_) | FieldValue::Map(_) | FieldValue::Struct(_)
    )
}

pub fn collection_edits(old: &FieldValue, new: &FieldValue) -> Option<Vec<CollectionEdit>> {
    let mut edits = Vec::new();
    let whole = match (old, new) {
        (FieldValue::List(old), FieldValue::List(new)) => {
            for (at, item) in new.iter().enumerate() {
                if old.get(at) != Some(item) {
                    edits.push(CollectionEdit::Set(
                        ComponentValue::Int(at as i64 + 1),
                        to_wire(item),
                    ));
                }
            }
            if new.len() < old.len() {
                edits.push(CollectionEdit::Truncate(new.len() as u32));
            }
            new.len()
        }
        (FieldValue::Map(old), FieldValue::Map(new)) => {
            for (key, item) in new {
                if !old
                    .iter()
                    .any(|(old_key, old_item)| old_key == key && old_item == item)
                {
                    edits.push(CollectionEdit::Set(to_wire(key), to_wire(item)));
                }
            }
            for (key, _) in old {
                if !new.iter().any(|(new_key, _)| new_key == key) {
                    edits.push(CollectionEdit::Remove(to_wire(key)));
                }
            }
            new.len()
        }
        (FieldValue::Struct(old), FieldValue::Struct(new)) => {
            for (name, item) in new {
                if !old
                    .iter()
                    .any(|(old_name, old_item)| old_name == name && old_item == item)
                {
                    edits.push(CollectionEdit::Set(
                        ComponentValue::String(name.clone()),
                        to_wire(item),
                    ));
                }
            }
            new.len()
        }
        _ => return None,
    };
    (edits.len() * 2 <= whole.max(1)).then_some(edits)
}

pub fn apply_collection_edits(value: &FieldValue, edits: &[CollectionEdit]) -> FieldValue {
    let mut value = value.clone();
    for edit in edits {
        match (&mut value, edit) {
            (FieldValue::List(items), CollectionEdit::Set(ComponentValue::Int(at), item))
                if *at >= 1 =>
            {
                let at = (*at - 1) as usize;
                if at < items.len() {
                    items[at] = from_wire(item);
                } else if at == items.len() {
                    items.push(from_wire(item));
                }
            }
            (FieldValue::List(items), CollectionEdit::Truncate(length)) => {
                items.truncate(*length as usize)
            }
            (FieldValue::Map(entries), CollectionEdit::Set(key, item)) => {
                let key = from_wire(key);
                let item = from_wire(item);
                match entries.iter_mut().find(|(known, _)| *known == key) {
                    Some(entry) => entry.1 = item,
                    None => {
                        entries.push((key, item));
                        entries.sort_by(|a, b| ecs::map_key_order(&a.0, &b.0));
                    }
                }
            }
            (FieldValue::Map(entries), CollectionEdit::Remove(key)) => {
                let key = from_wire(key);
                entries.retain(|(known, _)| *known != key);
            }
            (
                FieldValue::Struct(fields),
                CollectionEdit::Set(ComponentValue::String(name), item),
            ) => {
                if let Some(field) = fields.iter_mut().find(|(known, _)| known == name) {
                    field.1 = from_wire(item);
                }
            }
            _ => {}
        }
    }
    value
}

pub(super) fn to_wire_named(
    value: &FieldValue,
    named: &HashMap<InstanceId, ReplicaTarget>,
) -> ComponentValue {
    match value {
        FieldValue::Ref(Some(id)) => ComponentValue::Ref(Some(
            named
                .get(id)
                .copied()
                .unwrap_or(ReplicaTarget::Instance(*id)),
        )),
        other => to_wire(other),
    }
}

pub fn to_wire(value: &FieldValue) -> ComponentValue {
    match value {
        FieldValue::Ref(target) => ComponentValue::Ref(target.map(ReplicaTarget::Instance)),
        FieldValue::Bool(value) => ComponentValue::Bool(*value),
        FieldValue::Int(value) => ComponentValue::Int(*value),
        FieldValue::Float(value) => ComponentValue::Number(*value),
        FieldValue::String(value) => ComponentValue::String(value.clone()),
        FieldValue::Enum(value) => ComponentValue::Enum(value.clone()),
        FieldValue::Vector2(value) => ComponentValue::Vector2(*value),
        FieldValue::Vector3(value) => ComponentValue::Vector3(*value),
        FieldValue::Color(value) => ComponentValue::Color(*value),
        FieldValue::UDim2 { x, y } => ComponentValue::UDim2 { x: *x, y: *y },
        FieldValue::Transform { position, rotation } => ComponentValue::Transform {
            position: *position,
            rotation: *rotation,
        },
        FieldValue::Nil => ComponentValue::Nil,
        FieldValue::List(items) => ComponentValue::List(items.iter().map(to_wire).collect()),
        FieldValue::Map(entries) => ComponentValue::Map(
            entries
                .iter()
                .map(|(key, value)| (to_wire(key), to_wire(value)))
                .collect(),
        ),
        FieldValue::Struct(fields) => ComponentValue::Struct(
            fields
                .iter()
                .map(|(name, value)| (name.clone(), to_wire(value)))
                .collect(),
        ),
        FieldValue::Buffer(bytes) => ComponentValue::Buffer(bytes.clone()),
    }
}

pub fn from_wire_in(world: &World, value: &ComponentValue) -> FieldValue {
    match value {
        ComponentValue::Ref(Some(ReplicaTarget::Player(player))) => {
            FieldValue::Ref(world.data_model.player_instance(*player))
        }
        other => from_wire(other),
    }
}

pub fn from_wire(value: &ComponentValue) -> FieldValue {
    match value {
        ComponentValue::Ref(target) => FieldValue::Ref(match target {
            Some(ReplicaTarget::Instance(id)) => Some(*id),
            _ => None,
        }),
        ComponentValue::Bool(value) => FieldValue::Bool(*value),
        ComponentValue::Int(value) => FieldValue::Int(*value),
        ComponentValue::Number(value) => FieldValue::Float(*value),
        ComponentValue::String(value) => FieldValue::String(value.clone()),
        ComponentValue::Enum(value) => FieldValue::Enum(value.clone()),
        ComponentValue::Vector2(value) => FieldValue::Vector2(*value),
        ComponentValue::Vector3(value) => FieldValue::Vector3(*value),
        ComponentValue::Color(value) => FieldValue::Color(*value),
        ComponentValue::UDim2 { x, y } => FieldValue::UDim2 { x: *x, y: *y },
        ComponentValue::Transform { position, rotation } => FieldValue::Transform {
            position: *position,
            rotation: *rotation,
        },
        ComponentValue::Nil | ComponentValue::Edits(_) => FieldValue::Nil,
        ComponentValue::List(items) => FieldValue::List(items.iter().map(from_wire).collect()),
        ComponentValue::Map(entries) => FieldValue::Map(
            entries
                .iter()
                .map(|(key, value)| (from_wire(key), from_wire(value)))
                .collect(),
        ),
        ComponentValue::Struct(fields) => FieldValue::Struct(
            fields
                .iter()
                .map(|(name, value)| (name.clone(), from_wire(value)))
                .collect(),
        ),
        ComponentValue::Buffer(bytes) => FieldValue::Buffer(bytes.clone()),
    }
}

pub fn digest(world: &World) -> BTreeMap<String, String> {
    let arena = world.instances();
    let store = arena.components();
    let mut out = BTreeMap::new();
    for node in arena.iter() {
        if node.destroyed {
            continue;
        }
        let mut parts: Vec<String> = Vec::new();
        if !node.tags.is_empty() {
            let tags: Vec<&str> = node.tags.iter().map(String::as_str).collect();
            parts.push(format!("tags[{}]", tags.join(",")));
        }
        for (name, json) in attributes_json(arena, node.id) {
            parts.push(format!("@{name}={json}"));
        }
        for key in arena.component_keys_of(node.id) {
            let Some(def) = store.definition(key) else {
                continue;
            };
            let Some(values) = arena.component_values(node.id, key) else {
                continue;
            };
            let fields: Vec<String> = def
                .fields
                .iter()
                .zip(&values)
                .map(|(field, value)| format!("{}={}", field.name, value.describe()))
                .collect();
            parts.push(format!("{}{{{}}}", def.name, fields.join(",")));
        }
        if parts.is_empty() {
            continue;
        }
        let path = arena
            .full_name(node.id)
            .unwrap_or_else(|| format!("#{}", node.id));
        out.insert(path, parts.join(" "));
    }
    out
}
