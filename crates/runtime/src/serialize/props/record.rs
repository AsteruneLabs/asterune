use super::components::{build_component, fill_component_props};
use super::value::{get_bool, get_string};
use super::{PropMap, PropRecord, PropVal};
use crate::instance::{ClassId, DEFAULT_VIEW_DISTANCE};
use crate::place::{Component, Record};
use crate::reflection;
use crate::reflection::ReflectionRegistry;

pub(crate) fn saved_props(record: &Record) -> PropMap {
    to_prop_record(record, ReflectionRegistry::standard()).props
}

const OMITTED_WHEN_EMPTY: [&str; 2] = ["Shader", "Clip"];

pub(crate) fn to_prop_record(record: &Record, registry: &ReflectionRegistry) -> PropRecord {
    let mut prop_record = to_live_prop_record(record, registry);
    prop_record
        .props
        .retain(|name, _| !super::objects::LIVE_PROPS.contains(name));
    prop_record
}

pub(crate) fn to_live_prop_record(record: &Record, registry: &ReflectionRegistry) -> PropRecord {
    let mut prop_record = to_prop_record_full(record, registry);
    prop_record
        .props
        .retain(|name, value| !(OMITTED_WHEN_EMPTY.contains(name) && *value == PropVal::Ref(None)));
    prop_record
}

fn to_prop_record_full(record: &Record, registry: &ReflectionRegistry) -> PropRecord {
    let mut props = PropMap::new();
    props.insert("Name", PropVal::String(record.name.clone()));
    if let Some(json) = serde_json::to_string(&record.attributes)
        .ok()
        .filter(|_| !record.attributes.is_empty())
    {
        props.insert(ATTRIBUTES_PROP, PropVal::String(json));
    }
    if let Some(encoded) = encode_tags(&record.tags) {
        props.insert(TAGS_PROP, PropVal::String(encoded));
    }
    if let Some(unique_id) = record.unique_id {
        props.insert(UNIQUE_ID_PROP, PropVal::String(encode_unique_id(unique_id)));
    }
    if !record.components.is_empty() {
        let json = serde_json::to_string(&record.components)
            .expect("raw component JSON is always writable");
        props.insert(COMPONENTS_PROP, PropVal::String(json));
    }
    if let Some(link) = &record.scene {
        props.insert(
            SCENE_LINK_PROP,
            PropVal::String(crate::scene::expand::link_json(link)),
        );
    }
    fill_component_props(record, &mut props);
    if record.locked {
        props.insert(EDITOR_LOCKED_PROP, PropVal::Bool(true));
    }
    props.retain(|name, _| {
        registry
            .member(&record.class, name)
            .is_none_or(|member| member.functionality.can_xml_write)
    });
    if matches!(
        props.get("ViewDistance"),
        Some(PropVal::Float(distance)) if *distance == DEFAULT_VIEW_DISTANCE
    ) {
        props.remove("ViewDistance");
    }
    for (name, unset) in [
        ("SkyboxHdr", PropVal::Content(String::new())),
        ("SkyboxBrightness", PropVal::Float(1.0)),
        ("SkyboxRotation", PropVal::Float(0.0)),
    ] {
        if props.get(name) == Some(&unset) {
            props.remove(name);
        }
    }
    for name in ["ShaderParameters", "OperatorParameters", "Parameters"] {
        if matches!(props.get(name), Some(PropVal::String(json)) if json == "[]") {
            props.remove(name);
        }
    }
    PropRecord {
        id: record.id,
        class: record.class.clone(),
        parent: record.parent,
        props,
    }
}

pub(crate) fn live_props(record: &Record) -> PropMap {
    let mut props = PropMap::new();
    props.insert("Name", PropVal::String(record.name.clone()));
    fill_component_props(record, &mut props);
    props
}

pub(crate) fn live_component(class: ClassId, props: &PropMap) -> Component {
    build_component(class, props)
}

pub(crate) fn from_prop_record(rec: PropRecord, registry: &ReflectionRegistry) -> Option<Record> {
    let class_id = ClassId::from_name(&rec.class)?;
    let readable = readable_props_owned(&rec.class, rec.props, registry);
    let name = get_string(&readable, "Name").unwrap_or_else(|| rec.class.clone());
    let component = build_component(class_id, &readable);
    let attributes = get_string(&readable, ATTRIBUTES_PROP)
        .filter(|json| !json.is_empty())
        .map(|json| match reflection::decode_attributes(&json) {
            Ok(attributes) => reflection::attributes_to_wire(&attributes),
            Err(error) => {
                tracing::warn!(
                    "{} '{name}': unreadable attributes dropped: {error}",
                    rec.class
                );
                Default::default()
            }
        })
        .unwrap_or_default();
    let tags = get_string(&readable, TAGS_PROP)
        .map(|encoded| decode_tags(&encoded))
        .unwrap_or_default();
    let components = get_string(&readable, COMPONENTS_PROP)
        .filter(|json| !json.is_empty())
        .map(|json| match serde_json::from_str(&json) {
            Ok(components) => components,
            Err(error) => {
                tracing::warn!(
                    "{} '{name}': unreadable components dropped: {error}",
                    rec.class
                );
                Default::default()
            }
        })
        .unwrap_or_default();
    let unique_id = get_string(&readable, UNIQUE_ID_PROP).and_then(|text| decode_unique_id(&text));
    let scene = get_string(&readable, SCENE_LINK_PROP)
        .and_then(|json| serde_json::from_str::<crate::scene::SceneLink>(&json).ok())
        .or_else(|| {
            let raw = get_string(&readable, SCENE_RAW_PROP)?;
            let source = crate::serialize::json::parse(&raw)
                .ok()?
                .get("scene")?
                .get("source")?
                .as_str()?
                .to_owned();
            Some(crate::scene::SceneLink {
                unresolved: Some(raw),
                ..crate::scene::SceneLink::new(source)
            })
        });
    let locked = get_bool(&readable, EDITOR_LOCKED_PROP).unwrap_or(false);
    Some(Record {
        id: rec.id,
        class: rec.class,
        name,
        archivable: true,
        parent: rec.parent,
        component,
        attributes,
        tags,
        unique_id,
        scene,
        components,
        locked,
    })
}

pub(crate) const UNIQUE_ID_PROP: &str = "UniqueId";

pub(crate) const SCENE_LINK_PROP: &str = "SceneLink";
pub(crate) const SCENE_RAW_PROP: &str = "SceneInstance";

pub(crate) fn encode_unique_id(unique_id: u64) -> String {
    format!("{unique_id:016x}")
}

pub(crate) fn decode_unique_id(text: &str) -> Option<u64> {
    u64::from_str_radix(text.trim(), 16)
        .ok()
        .filter(|id| *id != 0)
}

pub(crate) const ATTRIBUTES_PROP: &str = "AttributesSerialize";
pub(crate) const EDITOR_LOCKED_PROP: &str = "EditorLocked";
pub(crate) const TAGS_PROP: &str = "Tags";
pub(crate) const COMPONENTS_PROP: &str = "Components";

pub(crate) fn encode_tags(tags: &[String]) -> Option<String> {
    (!tags.is_empty()).then(|| tags.join("\u{1f}"))
}

pub(crate) fn decode_tags(encoded: &str) -> Vec<String> {
    encoded
        .split('\u{1f}')
        .filter(|tag| !tag.is_empty())
        .map(str::to_owned)
        .collect()
}

#[cfg(test)]
pub(super) fn readable_props(
    class: &str,
    props: &PropMap,
    registry: &ReflectionRegistry,
) -> PropMap {
    readable_props_owned(class, props.clone(), registry)
}

fn readable_props_owned(class: &str, props: PropMap, registry: &ReflectionRegistry) -> PropMap {
    let mut readable = props;
    readable.retain(|name, _| {
        registry
            .member(class, name)
            .is_none_or(|member| member.functionality.can_xml_read)
    });
    readable
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn read_gate_drops_non_xml_readable_props() {
        let registry = ReflectionRegistry::standard();
        let mut props = PropMap::new();
        props.insert("Name", PropVal::String("Frame".into()));
        props.insert("ZIndex", PropVal::Int(5));
        props.insert("AbsoluteSize", PropVal::Vector2([50.0, 50.0]));
        props.insert("AbsolutePosition", PropVal::Vector2([10.0, 10.0]));

        let filtered = readable_props("Frame", &props, registry);
        assert!(filtered.contains_key("Name"));
        assert!(filtered.contains_key("ZIndex"));
        assert!(!filtered.contains_key("AbsoluteSize"));
        assert!(!filtered.contains_key("AbsolutePosition"));
    }

    #[test]
    fn read_gate_retains_intrinsic_props() {
        let registry = ReflectionRegistry::standard();
        let mut props = PropMap::new();
        props.insert("size", PropVal::Vector3([1.0, 2.0, 3.0]));
        props.insert(
            "Transform",
            PropVal::Transform {
                position: [0.0; 3],
                rotation: [0.0, 0.0, 0.0, 1.0],
            },
        );
        let filtered = readable_props("Part", &props, registry);
        assert!(filtered.contains_key("size"));
        assert!(filtered.contains_key("Transform"));
    }
}
