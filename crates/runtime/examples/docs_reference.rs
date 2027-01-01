use asterune_api_meta::Kind;
use asterune_runtime::api::{self, ChildRule, ParentRule};
use asterune_runtime::instance::ClassId;
use asterune_runtime::instance::object::{KINDS, RECIPES};
use asterune_runtime::project_settings::{DefaultValue, SCHEMA, SettingKind};
use asterune_runtime::{reflection, world_api};
use serde_json::{Map, Value, json};

fn main() {
    let out = json!({
        "classes": classes(),
        "members": members(),
        "components": components(),
        "recipes": recipes(),
        "settings": settings(),
    });
    println!(
        "{}",
        serde_json::to_string_pretty(&out).expect("plain JSON")
    );
}

fn classes() -> Map<String, Value> {
    api::classes()
        .filter(|spec| !spec.planned)
        .map(|spec| {
            let name = spec.name();
            let (parents, under) = match api::parent_rule(name) {
                ParentRule::Any => ("any", Vec::new()),
                ParentRule::Anywhere => ("anywhere", Vec::new()),
                ParentRule::Under(classes) => ("under", classes.to_vec()),
                ParentRule::Unparentable => ("none", Vec::new()),
            };
            let (children, only) = match api::child_rule(name) {
                ChildRule::Any => ("any", Vec::new()),
                ChildRule::Storage => ("storage", Vec::new()),
                ChildRule::Only(classes) => ("only", classes.to_vec()),
                ChildRule::Nothing => ("none", Vec::new()),
            };
            let ranges: Map<String, Value> = ClassId::from_name(name)
                .map(|id| {
                    reflection::number_ranges(id)
                        .map(|(property, min, max)| {
                            let bound = |value: f32| value.is_finite().then_some(value);
                            (property.to_owned(), json!([bound(min), bound(max)]))
                        })
                        .collect()
                })
                .unwrap_or_default();
            let entry = json!({
                "family": api::family(name).label(),
                "parents": { "rule": parents, "classes": under },
                "children": { "rule": children, "classes": only },
                "home": api::required_home(name).or_else(|| api::natural_home(name)),
                "homeRequired": api::required_home(name).is_some(),
                "ranges": ranges,
            });
            (name.to_owned(), entry)
        })
        .collect()
}

fn members() -> Vec<Value> {
    world_api::FAMILIES
        .iter()
        .flat_map(|family| {
            family.members.iter().map(|member| {
                let yields = matches!(member.kind, Kind::Method { yields: true, .. });
                json!({
                    "class": family.class,
                    "name": member.astra,
                    "docs": member.docs,
                    "rust": member.rust,
                    "yields": yields,
                })
            })
        })
        .collect()
}

fn components() -> Vec<Value> {
    KINDS
        .iter()
        .map(|kind| {
            let names = |kinds: &[_]| -> Vec<&'static str> {
                kinds
                    .iter()
                    .map(|kind: &asterune_runtime::instance::object::ComponentKind| kind.name())
                    .collect()
            };
            let fields: Vec<Value> = kind
                .fields
                .iter()
                .filter(|field| !field.hidden)
                .map(|field| {
                    json!({
                        "name": field.name,
                        "docs": field.doc,
                        "unit": field.unit.suffix(),
                        "range": field.range,
                    })
                })
                .collect();
            let events: Vec<Value> = kind
                .events
                .iter()
                .map(|event| json!({ "name": event.name, "docs": event.doc }))
                .collect();
            json!({
                "name": kind.kind.name(),
                "summary": kind.summary,
                "category": kind.category.name(),
                "icon": kind.icon,
                "tint": kind.tint,
                "hosts": kind.on.iter().map(|host| host.name()).collect::<Vec<_>>(),
                "needs": names(kind.needs),
                "implies": names(kind.implies),
                "conflicts": names(kind.conflicts),
                "fields": fields,
                "events": events,
            })
        })
        .collect()
}

fn recipes() -> Vec<Value> {
    RECIPES
        .iter()
        .map(|recipe| {
            json!({
                "name": recipe.label,
                "astra": recipe.astra,
                "summary": recipe.summary,
                "group": recipe.group.name(),
                "icon": recipe.icon,
            })
        })
        .collect()
}

fn settings() -> Vec<Value> {
    SCHEMA
        .iter()
        .map(|setting| {
            let range = match setting.kind {
                SettingKind::Number { min, max } => json!([min, max]),
                SettingKind::Integer { min, max } => json!([min, max]),
                _ => Value::Null,
            };
            let default = match setting.default {
                DefaultValue::Number(value) => json!(value),
                DefaultValue::Integer(value) => json!(value),
                DefaultValue::Bool(value) => json!(value),
                DefaultValue::Choice(value) => json!(value),
                DefaultValue::Vector3(value) => json!(value),
                DefaultValue::Names(value) => json!(value),
            };
            json!({
                "category": setting.category,
                "name": setting.name,
                "type": setting.astra_type(),
                "range": range,
                "default": default,
                "docs": setting.docs,
                "player": setting.user,
                "live": setting.live,
            })
        })
        .collect()
}
