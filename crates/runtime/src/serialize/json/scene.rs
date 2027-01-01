use std::collections::BTreeMap;
use std::sync::Arc;

use super::ids::{decode_id, encode_id};
use super::schema::{BlobUse, ClassSchema, SPECIAL_PROPS, blob_use, same_bits, schema};
use super::syntax::{Json, Member, parse};
use super::values::{
    attribute_json, guess_kind, linear_color_json, prop_json, read_attribute, read_linear_color,
    read_prop,
};
use crate::blobs::{BlobHash, BlobKind};
use crate::instance::ClassId;
use crate::instance::object::ComponentKind;
use crate::reflection::AttributeMap;
use crate::serialize::props::objects::{self, FieldValue};
use crate::serialize::props::{
    ATTRIBUTES_PROP, COMPONENTS_PROP, EDITOR_LOCKED_PROP, PropMap, PropRecord, PropVal,
    SCENE_RAW_PROP, TAGS_PROP, UNIQUE_ID_PROP, decode_tags, encode_tags, encode_unique_id,
};

pub(crate) const KEYS: [&str; 11] = [
    "class",
    "id",
    "name",
    "order",
    "properties",
    "attributes",
    "tags",
    "components",
    "scene",
    "locked",
    "children",
];

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SceneFileError {
    pub line: u32,
    pub message: String,
}

impl std::fmt::Display for SceneFileError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        if self.line == 0 {
            f.write_str(&self.message)
        } else {
            write!(f, "line {}: {}", self.line, self.message)
        }
    }
}

impl std::error::Error for SceneFileError {}

fn error(line: u32, message: impl Into<String>) -> SceneFileError {
    SceneFileError {
        line,
        message: message.into(),
    }
}

pub(crate) type BlobSink<'a> = dyn FnMut(BlobKind, &Arc<[u8]>) -> BlobHash + 'a;

pub(crate) fn instance_object(
    record: &PropRecord,
    implicit_name: Option<&str>,
    baseline: Option<&PropMap>,
    blobs: &mut BlobSink<'_>,
) -> Result<Json, SceneFileError> {
    let class = ClassId::from_name(&record.class)
        .ok_or_else(|| error(0, format!("no such class: {}", record.class)))?;
    let schema =
        schema(class).ok_or_else(|| error(0, format!("no schema for {}", record.class)))?;
    let defaults = baseline.unwrap_or(&schema.defaults);
    let identity = |id: u64| Some(id);
    let props = &record.props;
    let string = |name: &str| match props.get(name) {
        Some(PropVal::String(text) | PropVal::Content(text)) => Some(text.as_str()),
        _ => None,
    };

    let mut object = Json::object();
    object.push("class", Json::string(record.class.clone()));
    object.push("id", Json::String(encode_id(record.id)));
    let name = string("Name").unwrap_or(&record.class);
    if implicit_name != Some(name) {
        object.push("name", Json::string(name));
    }

    let is_object = class == ClassId::Object
        || hosts_gui_components(class)
        || environment_host(class).is_some();
    let mut properties: Vec<(&'static str, Json)> = Vec::new();
    for (codec, value) in props {
        if SPECIAL_PROPS.contains(codec) {
            continue;
        }
        if is_object && objects::is_builtin_prop(codec) {
            continue;
        }
        if defaults
            .get(codec)
            .is_some_and(|default| same_bits(default, value))
        {
            continue;
        }
        let json = match (blob_use(codec), value) {
            (Some(BlobUse::Data), _) => continue,
            (Some(BlobUse::Hashed(kind)), PropVal::Blob(bytes)) => {
                Json::String(blobs(kind, bytes).to_hex())
            }
            (Some(BlobUse::InlineJson), PropVal::Blob(bytes)) => std::str::from_utf8(bytes)
                .ok()
                .and_then(|text| parse(text).ok())
                .ok_or_else(|| error(0, format!("{}.{codec} is not JSON", record.class)))?,
            _ => match prop_json(value, schema.token_enum(codec), &identity) {
                Some(json) => json,
                None => continue,
            },
        };
        properties.push((schema.public_name(codec), json));
    }
    for codec in defaults.keys() {
        if class == ClassId::Object
            && matches!(*codec, objects::LOCAL_TRANSFORM | objects::WORLD_TRANSFORM)
        {
            continue;
        }
        if !props.contains_key(codec) && blob_use(codec) != Some(BlobUse::Data) {
            properties.push((schema.public_name(codec), Json::Null));
        }
    }
    if !properties.is_empty() {
        properties.sort_by(|a, b| a.0.cmp(b.0));
        object.push(
            "properties",
            Json::Object(
                properties
                    .into_iter()
                    .map(|(key, value)| Member {
                        key: key.to_owned(),
                        value,
                        line: 0,
                    })
                    .collect(),
            ),
        );
    }

    if let Some(json) = string(ATTRIBUTES_PROP).filter(|json| !json.is_empty())
        && let Ok(attributes) = serde_json::from_str::<AttributeMap>(json)
        && !attributes.is_empty()
    {
        let mut out = Json::object();
        for (name, value) in &attributes {
            out.push(name, attribute_json(value, &identity));
        }
        object.push("attributes", out);
    }
    if let Some(encoded) = string(TAGS_PROP) {
        let tags = decode_tags(encoded);
        if !tags.is_empty() {
            object.push(
                "tags",
                Json::Array(tags.into_iter().map(Json::String).collect()),
            );
        }
    }
    let mut components_out = Json::object();
    if is_object {
        builtin_components(props, &identity, blobs, &mut components_out)?;
    }
    if let Some(json) = string(COMPONENTS_PROP).filter(|json| !json.is_empty())
        && let Ok(components) =
            serde_json::from_str::<BTreeMap<String, Box<serde_json::value::RawValue>>>(json)
    {
        for (name, raw) in &components {
            let value = parse(raw.get())
                .map_err(|problem| error(0, format!("component {name}: {problem}")))?;
            components_out.push(name, value);
        }
    }
    if components_out != Json::object() {
        object.push("components", components_out);
    }
    if matches!(props.get(EDITOR_LOCKED_PROP), Some(PropVal::Bool(true))) {
        object.push("locked", Json::Bool(true));
    }
    Ok(object)
}

pub(crate) fn with_children(mut object: Json, children: Vec<Json>) -> Json {
    if !children.is_empty() {
        object.push("children", Json::Array(children));
    }
    object
}

pub(crate) fn sibling_key(object: &Json, implicit_name: Option<&str>) -> String {
    object
        .get("name")
        .and_then(Json::as_str)
        .or(implicit_name)
        .unwrap_or_default()
        .to_owned()
}

pub(crate) fn order_matters(classes: impl IntoIterator<Item = ClassId>) -> bool {
    classes.into_iter().any(|class| class.is_a("GuiObject"))
}

pub(crate) fn ordered_children(children: &[Json]) -> Vec<&Json> {
    let mut indexed: Vec<(i64, usize, &Json)> = children
        .iter()
        .enumerate()
        .map(|(index, child)| {
            (
                child
                    .get("order")
                    .and_then(Json::as_i64)
                    .unwrap_or(i64::MAX),
                index,
                child,
            )
        })
        .collect();
    indexed.sort_by_key(|(order, index, _)| (*order, *index));
    indexed.into_iter().map(|(_, _, child)| child).collect()
}

pub(crate) struct ReadInstance {
    pub record: PropRecord,
    pub minted: bool,
}

pub(crate) fn read_object(
    object: &Json,
    implicit_name: Option<&str>,
    parent: Option<u64>,
    baseline: Option<&PropMap>,
    mint: &mut dyn FnMut() -> u64,
    line: u32,
) -> Result<ReadInstance, SceneFileError> {
    let Json::Object(members) = object else {
        return Err(error(line, "an instance is an object"));
    };
    for member in members {
        if !KEYS.contains(&member.key.as_str()) {
            return Err(error(
                member.line,
                format!("unknown key \"{}\"", member.key),
            ));
        }
    }
    let at = |key: &str| object.member(key).map_or(line, |member| member.line);
    let class_name = object
        .get("class")
        .and_then(Json::as_str)
        .ok_or_else(|| error(line, "an instance needs a \"class\""))?;
    let class = ClassId::from_name(class_name)
        .ok_or_else(|| error(at("class"), format!("no such class: {class_name}")))?;
    let schema =
        schema(class).ok_or_else(|| error(at("class"), format!("no schema for {class_name}")))?;
    let (id, minted) = match object.get("id") {
        None => (mint(), true),
        Some(Json::String(text)) => (
            decode_id(text)
                .ok_or_else(|| error(at("id"), format!("\"{text}\" is not an instance id")))?,
            false,
        ),
        Some(_) => return Err(error(at("id"), "an id is a string")),
    };
    if let Some(order) = object.get("order")
        && order.as_i64().is_none()
    {
        return Err(error(at("order"), "order is a whole number"));
    }
    let name = match object.get("name") {
        Some(Json::String(name)) => name.clone(),
        Some(_) => return Err(error(at("name"), "a name is a string")),
        None if parent.is_none() || implicit_name.is_some() => {
            implicit_name.unwrap_or(class.name()).to_owned()
        }
        None => return Err(error(line, "an instance inside a file needs a \"name\"")),
    };

    let mut props: PropMap = baseline.unwrap_or(&schema.defaults).clone();
    if let Some(properties) = object.get("properties") {
        let Json::Object(entries) = properties else {
            return Err(error(at("properties"), "properties is an object"));
        };
        for member in entries {
            read_property(schema, class_name, member, &mut props)?;
        }
        let named = |key: &str| entries.iter().any(|member| member.key == key);
        if named(crate::serialize::props::objects::WORLD_TRANSFORM)
            && !named(crate::serialize::props::objects::LOCAL_TRANSFORM)
        {
            props.remove(crate::serialize::props::objects::LOCAL_TRANSFORM);
        }
    }
    props.insert("Name", PropVal::String(name));
    props.insert(UNIQUE_ID_PROP, PropVal::String(encode_unique_id(id)));

    if let Some(attributes) = object.get("attributes") {
        let Json::Object(entries) = attributes else {
            return Err(error(at("attributes"), "attributes is an object"));
        };
        let mut map = AttributeMap::new();
        for member in entries {
            let value = read_attribute(&member.value).map_err(|problem| {
                error(member.line, format!("attribute {}: {problem}", member.key))
            })?;
            map.insert(member.key.clone(), value);
        }
        if !map.is_empty() {
            let json = serde_json::to_string(&map).expect("attributes are always writable");
            props.insert(ATTRIBUTES_PROP, PropVal::String(json));
        }
    }
    if let Some(tags) = object.get("tags") {
        let items = tags
            .as_array()
            .ok_or_else(|| error(at("tags"), "tags is a list of strings"))?;
        let tags: Vec<String> = items
            .iter()
            .map(|tag| tag.as_str().map(str::to_owned))
            .collect::<Option<_>>()
            .ok_or_else(|| error(at("tags"), "tags is a list of strings"))?;
        if let Some(encoded) = encode_tags(&tags) {
            props.insert(TAGS_PROP, PropVal::String(encoded));
        }
    }
    if let Some(components) = object.get("components") {
        let Json::Object(entries) = components else {
            return Err(error(at("components"), "components is an object"));
        };
        let mut map = BTreeMap::new();
        for member in entries {
            if let Some(kind) = ComponentKind::from_saved_key(&member.key) {
                let fits = if kind.on_object() {
                    class == ClassId::Object
                } else if kind.environment() && class == ClassId::Object {
                    kind.info().lives_on(crate::instance::object::Host::Volume)
                        && components.get(ComponentKind::Volume.saved_key()).is_some()
                } else if kind.environment() {
                    environment_host(class).is_some_and(|host| kind.info().lives_on(host))
                } else {
                    hosts_gui_components(class)
                };
                if !fits {
                    return Err(error(
                        member.line,
                        format!("a {} cannot have {}", class.name(), member.key),
                    ));
                }
                read_builtin_component(kind, member, &mut props)?;
                continue;
            }
            let raw = serde_json::value::RawValue::from_string(member.value.to_compact())
                .map_err(|problem| error(member.line, problem.to_string()))?;
            map.insert(member.key.clone(), raw);
        }
        if !map.is_empty() {
            let json = serde_json::to_string(&map).expect("components are always writable");
            props.insert(COMPONENTS_PROP, PropVal::String(json));
        }
    }
    if let Some(link) = object.get("scene") {
        if link.get("source").and_then(Json::as_str).is_none() {
            return Err(error(
                at("scene"),
                "an instance of a scene names its \"source\"",
            ));
        }
        for member in link.members() {
            if !["source", "overrides"].contains(&member.key.as_str()) {
                return Err(error(
                    member.line,
                    format!("unknown scene key \"{}\"", member.key),
                ));
            }
        }
        let mut own = object.clone();
        if let Json::Object(members) = &mut own {
            members.retain(|member| member.key != "children");
        }
        props.insert(SCENE_RAW_PROP, PropVal::String(own.to_compact()));
    }
    match object.get("locked") {
        None | Some(Json::Bool(false)) => {}
        Some(Json::Bool(true)) => {
            props.insert(EDITOR_LOCKED_PROP, PropVal::Bool(true));
        }
        Some(_) => return Err(error(at("locked"), "locked is true or false")),
    }
    Ok(ReadInstance {
        record: PropRecord {
            id,
            class: class.name().to_owned(),
            parent,
            props,
        },
        minted,
    })
}

fn read_property(
    schema: &ClassSchema,
    class_name: &str,
    member: &Member,
    props: &mut PropMap,
) -> Result<(), SceneFileError> {
    let codec = schema.codec_name(&member.key).ok_or_else(|| {
        error(
            member.line,
            format!("{class_name} has no property \"{}\"", member.key),
        )
    })?;
    if member.value == Json::Null {
        props.remove(codec);
        return Ok(());
    }
    let value = match blob_use(codec) {
        Some(BlobUse::Hashed(kind)) => {
            let text = member
                .value
                .as_str()
                .ok_or_else(|| error(member.line, format!("{} is a blob's hash", member.key)))?;
            let hash = BlobHash::parse(text).ok_or_else(|| {
                error(
                    member.line,
                    format!("\"{text}\" is not a blob hash (32 hex digits)"),
                )
            })?;
            PropVal::BlobRef(kind, hash)
        }
        Some(BlobUse::InlineJson) => {
            PropVal::Blob(Arc::from(member.value.to_compact().into_bytes()))
        }
        Some(BlobUse::Data) => {
            return Err(error(
                member.line,
                format!(
                    "{} is kept in the data directory beside the file",
                    member.key
                ),
            ));
        }
        None => {
            let at = |problem: String| error(member.line, format!("{}: {problem}", member.key));
            match schema.own_kind(codec) {
                Some(kind) => read_prop(&member.value, kind, schema.token_enum(codec))
                    .map_err(|problem| at(problem.to_string()))?,
                None => {
                    let guessed = guess_kind(&member.value);
                    let kind = schema.kind(codec).or(guessed).ok_or_else(|| {
                        error(
                            member.line,
                            format!("cannot tell what {} holds", member.key),
                        )
                    })?;
                    match read_prop(&member.value, kind, schema.token_enum(codec)) {
                        Ok(value) => value,
                        Err(problem) => guessed
                            .filter(|guess| *guess != kind)
                            .and_then(|guess| read_prop(&member.value, guess, None).ok())
                            .ok_or_else(|| at(problem.to_string()))?,
                    }
                }
            }
        }
    };
    props.insert(codec, value);
    Ok(())
}

pub(crate) fn hosts_gui_components(class: ClassId) -> bool {
    class.is_a("GuiObject") || class.is_a("GuiLayerCollector")
}

pub(crate) fn environment_host(class: ClassId) -> Option<crate::instance::object::Host> {
    match class {
        ClassId::Environment => Some(crate::instance::object::Host::Environment),
        ClassId::Camera => Some(crate::instance::object::Host::Camera),
        ClassId::LightingScenario => Some(crate::instance::object::Host::LightingScenario),
        _ => None,
    }
}

fn field_kind(value: FieldValue) -> super::schema::Kind {
    use super::schema::Kind;
    match value {
        FieldValue::Bool => Kind::Bool,
        FieldValue::Int => Kind::Int,
        FieldValue::Float => Kind::Float,
        FieldValue::Token => Kind::Token,
        FieldValue::Color => Kind::Color,
        FieldValue::Vector3 => Kind::Vector3,
        FieldValue::Vector2 => Kind::Vector2,
        FieldValue::UDim | FieldValue::UDim2 => Kind::UDim2,
        FieldValue::Transform => Kind::Transform,
        FieldValue::String => Kind::String,
        FieldValue::Content => Kind::Content,
        FieldValue::Ref => Kind::Ref,
        FieldValue::Physical => Kind::Physical,
        FieldValue::Blob(_) | FieldValue::Json => Kind::Blob,
    }
}

fn builtin_components(
    props: &PropMap,
    identity: &dyn Fn(u64) -> Option<u64>,
    blobs: &mut BlobSink<'_>,
    out: &mut Json,
) -> Result<(), SceneFileError> {
    for kind in ComponentKind::ALL {
        if !matches!(
            props.get(objects::presence(kind)),
            Some(PropVal::Bool(true))
        ) {
            continue;
        }
        let defaults = objects::builtin_defaults(kind);
        let mut block = Json::object();
        for spec in objects::FIELDS.iter().filter(|spec| spec.kind == kind) {
            let Some(value) = props.get(spec.prop) else {
                continue;
            };
            if !objects::always_written(spec)
                && defaults
                    .get(spec.prop)
                    .is_some_and(|default| same_bits(default, value))
            {
                continue;
            }
            let json = match (spec.value, value) {
                (FieldValue::Blob(blob), PropVal::Blob(bytes)) => {
                    Json::String(blobs(blob, bytes).to_hex())
                }
                (FieldValue::Blob(_), PropVal::BlobRef(_, hash)) => Json::String(hash.to_hex()),
                (FieldValue::Json, PropVal::Blob(bytes)) => std::str::from_utf8(bytes)
                    .ok()
                    .and_then(|text| parse(text).ok())
                    .ok_or_else(|| error(0, format!("{} is not JSON", spec.prop)))?,
                (_, PropVal::Color(color)) if objects::is_linear_color(spec.prop) => {
                    linear_color_json(*color)
                }
                _ => match prop_json(value, field_token_enum(spec), identity) {
                    Some(json) => json,
                    None => continue,
                },
            };
            block.push(spec.field(), json);
        }
        out.push(kind.saved_key(), block);
    }
    Ok(())
}

fn field_token_enum(spec: &objects::FieldSpec) -> super::values::TokenEnum {
    let enum_name = spec.enum_name?;
    let indexed = match objects::builtin_defaults(spec.kind).get(spec.prop) {
        Some(PropVal::Token(token)) => crate::enums::enum_items(enum_name)
            .is_some_and(|items| !items.iter().any(|(_, value)| value == token)),
        _ => false,
    };
    Some((enum_name, indexed))
}

fn read_builtin_component(
    kind: ComponentKind,
    member: &Member,
    props: &mut PropMap,
) -> Result<(), SceneFileError> {
    let Json::Object(fields) = &member.value else {
        return Err(error(member.line, format!("{} is an object", member.key)));
    };
    props.insert(objects::presence(kind), PropVal::Bool(true));
    for field in fields {
        let Some(prop) = objects::field_prop(kind, &field.key) else {
            return Err(error(
                field.line,
                format!("{} has no field {}", kind.name(), field.key),
            ));
        };
        let spec = objects::field(prop).expect("a field's prop has its spec");
        let value = match spec.value {
            FieldValue::Blob(blob) => {
                let text = field
                    .value
                    .as_str()
                    .ok_or_else(|| error(field.line, format!("{} is a blob hash", field.key)))?;
                let hash = BlobHash::parse(text).ok_or_else(|| {
                    error(
                        field.line,
                        format!("{} is not a blob hash: {text}", field.key),
                    )
                })?;
                PropVal::BlobRef(blob, hash)
            }
            FieldValue::Json => PropVal::Blob(field.value.to_compact().into_bytes().into()),
            other => if objects::is_linear_color(prop) {
                read_linear_color(&field.value).map(PropVal::Color)
            } else {
                read_prop(&field.value, field_kind(other), field_token_enum(spec))
            }
            .map_err(|problem| {
                error(
                    field.line,
                    format!("{}.{}: {problem}", kind.name(), field.key),
                )
            })?,
        };
        props.insert(prop, value);
    }
    Ok(())
}
