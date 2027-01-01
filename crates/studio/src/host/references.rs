use asterune_game_core::assets::{AssetPath, SCHEME};
use asterune_game_core::instance::{ClassId, InstanceId};
use asterune_game_core::{assets, reflection};
use serde_json::{Value, json};

pub(super) use asterune_studio_services::reference_check::content_accepts;

use crate::StudioDocument;
use crate::document::references;
use crate::i18n::tr;

pub(super) fn accepted_classes(class: &str) -> Vec<&'static str> {
    if class == "Instance" {
        return Vec::new();
    }
    let mut classes: Vec<&'static str> = ClassId::ALL
        .iter()
        .filter(|candidate| candidate.is_a(class))
        .map(|candidate| candidate.name())
        .collect();
    classes.sort_unstable();
    classes
}

pub(super) fn instance_target(document: &StudioDocument, target: Option<InstanceId>) -> Value {
    let arena = document.arena();
    let Some(node) = target.and_then(|target| arena.get(target)) else {
        return Value::Null;
    };
    json!({
        "id": node.id,
        "name": node.name,
        "class": node.class.name(),
        "path": arena.full_name(node.id).unwrap_or_else(|| node.name.clone()),
    })
}

pub(super) fn instance_extras(
    document: &StudioDocument,
    owner: InstanceId,
    property: &str,
    class: Option<&str>,
    target: Option<InstanceId>,
) -> Value {
    let wanted = class.unwrap_or("Instance");
    let mut extras = json!({
        "target": instance_target(document, target),
        "accepts": {
            "classes": accepted_classes(wanted),
            "class": wanted,
        },
    });
    if let Some(made) = ClassId::from_name(wanted)
        && references::reference_home(document.arena(), owner, property, made).is_some()
    {
        extras["create"] = json!({
            "class": wanted,
            "label": tr!("properties.actions.new_class", class = wanted),
        });
    }
    extras
}

pub(super) fn reference_class(
    document: &StudioDocument,
    owner: InstanceId,
    property: &str,
) -> Option<&'static str> {
    let class = document.arena().get(owner)?.class.name();
    if let Some((kind, field)) = property.split_once('.') {
        use asterune_game_core::instance::object::ComponentKind;
        let kind = ComponentKind::ALL
            .into_iter()
            .find(|each| each.name() == kind)?;
        return reflection::builtin_field_types(kind)
            .any(|(name, ty)| name == field && ty == "Object?")
            .then_some("Object");
    }
    reflection::reference_class(class, property)
}

pub(super) fn content_target(value: &str) -> Value {
    let value = value.trim();
    if value.is_empty() {
        return Value::Null;
    }
    if value.starts_with(SCHEME) {
        return match AssetPath::parse(value) {
            Ok(path) => {
                let missing = assets::resolve_content(value)
                    .map_or(true, |(_, file)| !asterune_platform::fs::exists(&file));
                json!({
                    "name": path.name(),
                    "kind": path.kind().id(),
                    "source": "project",
                    "missing": missing,
                })
            }
            Err(_) => json!({ "name": value, "source": "other", "missing": true }),
        };
    }
    if value.starts_with("astasset://") {
        return match asterune_engine::builtin_content()
            .into_iter()
            .find(|content| content.id == value)
        {
            Some(content) => json!({
                "name": content.name,
                "kind": content.kind.id(),
                "source": "builtin",
            }),
            None => json!({
                "name": value.rsplit('/').next().unwrap_or(value),
                "source": "builtin",
            }),
        };
    }
    json!({ "name": value, "source": "other" })
}

pub(super) fn content_extras(class: ClassId, property: &str, value: &str) -> Value {
    let (assets, builtin) = content_accepts(class, property);
    json!({
        "target": content_target(value),
        "accepts": { "assets": assets, "builtin": builtin },
    })
}

pub(super) fn builtins() -> Value {
    Value::Array(
        asterune_engine::builtin_content()
            .into_iter()
            .map(|content| {
                json!({
                    "id": content.id,
                    "name": content.name,
                    "kind": content.kind.id(),
                })
            })
            .collect(),
    )
}

pub(super) fn parse(
    document: &StudioDocument,
    owner: InstanceId,
    value: &Value,
    property: &str,
    class: Option<&str>,
) -> anyhow::Result<Option<InstanceId>> {
    let arena = document.arena();
    let fits = |id: InstanceId| {
        class.is_none_or(|class| arena.get(id).is_some_and(|node| node.class.is_a(class)))
    };
    let id = match value {
        Value::Number(number) => number.as_u64(),
        Value::Object(object) => match object.get("id") {
            Some(Value::Null) | None => return Ok(None),
            Some(id) => id.as_u64(),
        },
        Value::Null => return Ok(None),
        _ => None,
    };
    if let Some(id) = id {
        let Some(node) = arena.get(id) else {
            anyhow::bail!(
                "{}",
                tr!("properties.errors.reference_missing", property = property)
            );
        };
        if !fits(id) {
            anyhow::bail!(
                "{}",
                tr!(
                    "properties.errors.reference_wrong_class",
                    property = property,
                    class = class.unwrap_or("Instance"),
                    found = node.class.name()
                )
            );
        }
        return Ok(Some(id));
    }
    let wanted = match value {
        Value::String(text) => text.trim().to_owned(),
        other => other.to_string(),
    };
    if wanted.is_empty() {
        return Ok(None);
    }
    let mut scope = arena.get(owner).and_then(|node| node.parent);
    let mut fallback = None;
    while let Some(root) = scope {
        for candidate in arena.descendants(root) {
            if arena.get(candidate).is_some_and(|node| node.name == wanted) {
                if fits(candidate) {
                    return Ok(Some(candidate));
                }
                fallback.get_or_insert(candidate);
            }
        }
        scope = arena.get(root).and_then(|node| node.parent);
    }
    if let Some(found) = fallback {
        anyhow::bail!(
            "{}",
            tr!(
                "properties.errors.reference_wrong_class",
                property = property,
                class = class.unwrap_or("Instance"),
                found = arena.get(found).map_or("", |node| node.class.name())
            )
        );
    }
    Err(anyhow::anyhow!(
        "{}",
        tr!(
            "properties.errors.name_wanted_not_found_place",
            name = property,
            wanted = format!("{wanted:?}")
        )
    ))
}
