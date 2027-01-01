use std::collections::{BTreeMap, BTreeSet};

use super::{
    EnumValue, Mutability, PropertyCategory, ReflectionRegistry, Security, UDimValue, Variant,
};
use crate::enums;
use crate::instance::{ClassId, InstanceArena, InstanceComponent, InstanceId};
use crate::place::{Record, component_from_record, record_for};
use crate::reflection::TransformValue;
use crate::serialize::props::{
    ATTRIBUTES_PROP, PropMap, PropVal, TAGS_PROP, live_component, live_props,
};

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum PropertyLock {
    ReadOnly,
    Restricted,
    Opaque,
    Unbacked,
}

impl PropertyLock {
    pub fn reason(self) -> &'static str {
        match self {
            Self::ReadOnly => "read-only: the engine derives this",
            Self::Restricted => "restricted to the engine",
            Self::Opaque => "stored as binary data",
            Self::Unbacked => "not stored yet",
        }
    }
}

#[derive(Clone, Debug)]
pub struct PropertySlot {
    pub name: &'static str,
    pub label: &'static str,
    pub category: PropertyCategory,
    pub value: Variant,
    pub enum_name: Option<&'static str>,
    pub lock: Option<PropertyLock>,
    pub deprecated: bool,
    pub alias_for: Option<&'static str>,
    pub declared: bool,
}

impl PropertySlot {
    pub fn writable(&self) -> bool {
        self.lock.is_none()
    }
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub enum PropertyError {
    NoInstance,
    Unknown(String),
    Locked {
        name: String,
        lock: PropertyLock,
    },
    Type {
        name: String,
        expected: &'static str,
    },
    Invalid {
        name: String,
        reason: String,
    },
}

impl std::fmt::Display for PropertyError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::NoInstance => f.write_str("the instance no longer exists"),
            Self::Unknown(name) => write!(f, "no property named {name}"),
            Self::Locked { name, lock } => write!(f, "{name} is {}", lock.reason()),
            Self::Type { name, expected } => write!(f, "{name} holds a {expected}"),
            Self::Invalid { name, reason } => write!(f, "{name} {reason}"),
        }
    }
}

impl std::error::Error for PropertyError {}

const NODE_PROPERTIES: [&str; 3] = ["Name", "Parent", "Archivable"];

pub fn builtin_fields(
    kind: crate::instance::object::ComponentKind,
) -> impl Iterator<Item = (&'static str, &'static str, Option<&'static str>)> {
    crate::serialize::props::objects::FIELDS
        .iter()
        .filter(move |spec| spec.kind == kind)
        .map(|spec| (spec.field(), spec.prop, spec.enum_name))
}

pub fn builtin_field_types(
    kind: crate::instance::object::ComponentKind,
) -> impl Iterator<Item = (&'static str, String)> {
    use crate::serialize::props::objects::FieldValue as V;
    crate::serialize::props::objects::FIELDS
        .iter()
        .filter(move |spec| spec.kind == kind)
        .filter_map(|spec| {
            let ty = match spec.value {
                V::Bool => "boolean".to_owned(),
                V::Int | V::Float => "number".to_owned(),
                V::Token => match spec.enum_name {
                    Some(name) => format!("Enum.{name}"),
                    None => "EnumItem".to_owned(),
                },
                V::Color => "Color".to_owned(),
                V::Vector3 => "Vector3".to_owned(),
                V::Vector2 => "Vector2".to_owned(),
                V::UDim => "UDim".to_owned(),
                V::UDim2 => "UDim2".to_owned(),
                V::Transform => "Transform".to_owned(),
                V::String => "string".to_owned(),
                V::Content => "Content".to_owned(),
                V::Ref => format!("{}?", spec.ref_class.unwrap_or("Object")),
                V::Physical => "PhysicalProperties?".to_owned(),
                V::Blob(_) | V::Json => return None,
            };
            Some((spec.field(), ty))
        })
}

pub fn read(arena: &InstanceArena, id: InstanceId, name: &str) -> Result<Variant, PropertyError> {
    let node = arena.get(id).ok_or(PropertyError::NoInstance)?;
    let props = props_of(arena, node);
    let held = props
        .get(name)
        .ok_or_else(|| PropertyError::Unknown(name.to_owned()))?;
    Ok(shown(name, held))
}

fn shown(name: &str, prop: &PropVal) -> Variant {
    use crate::serialize::props::objects;
    let spec = objects::field(name);
    let value = variant_from(prop, spec.and_then(|spec| spec.enum_name));
    match value {
        Variant::Color(linear) if objects::is_linear_color(name) => {
            Variant::Color(linear.map(linear_to_srgb))
        }
        Variant::UDim2([x, _])
            if spec.is_some_and(|spec| spec.value == objects::FieldValue::UDim) =>
        {
            Variant::UDim(x)
        }
        other => other,
    }
}

fn linear_to_srgb(value: f32) -> f32 {
    let value = value.clamp(0.0, 1.0);
    if value >= 1.0 {
        return 1.0;
    }
    if value <= 0.0031308 {
        value * 12.92
    } else {
        1.055 * value.powf(1.0 / 2.4) - 0.055
    }
}

fn props_of(arena: &InstanceArena, node: &crate::instance::InstanceNode) -> PropMap {
    use crate::serialize::props::objects::{LOCAL_TRANSFORM, WORLD_TRANSFORM, transform};
    let mut props = live_props(&record_for(node));
    if node.class == crate::instance::ClassId::Object {
        if let Some(world) = arena.world_pose(node.id) {
            props.insert(WORLD_TRANSFORM, transform(world));
            props.insert(POSITION, PropVal::Vector3(world.position.to_array()));
            let degrees = crate::world_api::degrees_of(world.rotation).to_array();
            props.insert(
                ROTATION,
                PropVal::Vector3(degrees.map(|angle| (angle * 1e4).round() / 1e4)),
            );
        }
        if let Some(local) = arena.local_frame(node.id) {
            props.insert(LOCAL_TRANSFORM, transform(local));
            props.insert(LOCAL_POSITION, PropVal::Vector3(local.position.to_array()));
        }
    }
    props
}

const POSITION: &str = "Position";
const ROTATION: &str = "Rotation";
const LOCAL_POSITION: &str = "LocalPosition";

pub fn slots(arena: &InstanceArena, id: InstanceId) -> Vec<PropertySlot> {
    let Some(node) = arena.get(id) else {
        return Vec::new();
    };
    let registry = ReflectionRegistry::standard();
    let stored = props_of(arena, node);
    let mut slots = Vec::new();
    let mut seen = BTreeSet::new();

    slots.push(PropertySlot {
        name: "Name",
        label: "Name",
        category: PropertyCategory::Data,
        value: Variant::String(node.name.clone()),
        enum_name: None,
        lock: None,
        deprecated: false,
        alias_for: None,
        declared: true,
    });
    slots.push(PropertySlot {
        name: "Parent",
        label: "Parent",
        category: PropertyCategory::Data,
        value: Variant::Instance(node.parent),
        enum_name: None,
        lock: Some(PropertyLock::ReadOnly),
        deprecated: false,
        alias_for: None,
        declared: true,
    });
    slots.push(PropertySlot {
        name: "Archivable",
        label: "Archivable",
        category: PropertyCategory::Behavior,
        value: Variant::Bool(node.archivable),
        enum_name: None,
        lock: None,
        deprecated: false,
        alias_for: None,
        declared: true,
    });
    seen.extend(NODE_PROPERTIES);

    if let Some(class) = registry.class(node.class.name()) {
        for member in &class.members {
            if member.kind != super::MemberKind::Property || !seen.insert(member.name) {
                continue;
            }
            let backing = member
                .alias_for
                .filter(|target| stored.contains_key(target))
                .unwrap_or(member.name);
            let node_locked = (member.name == "Locked"
                && node.class == crate::instance::ClassId::Object)
                .then_some(PropVal::Bool(node.editor_locked));
            let held = node_locked.as_ref().or_else(|| stored.get(backing));
            let enum_name = declared_enum(member.default.as_ref());
            let value = match (held, enum_name) {
                (Some(PropVal::Int(value)), Some(enum_name)) => Variant::Enum(EnumValue {
                    enum_name,
                    value: enum_value_from_token(enum_name, (*value).max(0) as u32),
                }),
                (Some(PropVal::UDim2 { x, .. }), _)
                    if matches!(member.default, Some(Variant::UDim(_))) =>
                {
                    Variant::UDim(UDimValue {
                        scale: x.0,
                        offset: x.1,
                    })
                }
                (Some(prop), _) => variant_from(prop, enum_name),
                (None, _) => member.default.clone().unwrap_or(Variant::Nil),
            };
            let lock = if member.mutability == Mutability::ReadOnly {
                Some(PropertyLock::ReadOnly)
            } else if member.security != Security::None {
                Some(PropertyLock::Restricted)
            } else {
                match held {
                    None => Some(PropertyLock::Unbacked),
                    Some(PropVal::Blob(_) | PropVal::BlobRef(..)) => Some(PropertyLock::Opaque),
                    Some(_) => None,
                }
            };
            slots.push(PropertySlot {
                name: member.name,
                label: member.display_name,
                category: member.category,
                value,
                enum_name: enum_name.or_else(|| {
                    matches!(held, Some(PropVal::Token(_)))
                        .then_some("")
                        .filter(|name| !name.is_empty())
                }),
                lock,
                deprecated: member.deprecated,
                alias_for: member.alias_for,
                declared: true,
            });
        }
    }

    for (name, prop) in &stored {
        if !seen.insert(name) || *name == ATTRIBUTES_PROP || *name == TAGS_PROP {
            continue;
        }
        let field = (node.class == crate::instance::ClassId::Object)
            .then(|| crate::serialize::props::objects::field(name))
            .flatten();
        let object_prop = node.class == crate::instance::ClassId::Object
            && (field.is_some()
                || crate::serialize::props::objects::is_builtin_prop(name)
                || *name == crate::serialize::props::objects::LOCAL_TRANSFORM
                || *name == crate::serialize::props::objects::WORLD_TRANSFORM);
        slots.push(PropertySlot {
            name,
            label: field.map_or(name, |spec| spec.field()),
            category: PropertyCategory::Data,
            value: shown(name, prop),
            enum_name: field.and_then(|spec| spec.enum_name),
            lock: if name.starts_with('@') {
                Some(PropertyLock::ReadOnly)
            } else {
                matches!(prop, PropVal::Blob(_) | PropVal::BlobRef(..))
                    .then_some(PropertyLock::Opaque)
            },
            deprecated: false,
            alias_for: None,
            declared: object_prop,
        });
    }

    slots.sort_by(|a, b| {
        category_rank(a.category)
            .cmp(&category_rank(b.category))
            .then_with(|| node_rank(a.name).cmp(&node_rank(b.name)))
            .then_with(|| a.label.cmp(b.label))
    });
    slots
}

#[derive(Clone, Debug, PartialEq)]
pub struct ReferenceSlot {
    pub name: &'static str,
    pub label: &'static str,
    pub value: Variant,
}

pub fn reference_slots(arena: &InstanceArena, id: InstanceId) -> Vec<ReferenceSlot> {
    let Some(node) = arena.get(id) else {
        return Vec::new();
    };
    let stored = live_props(&record_for(node));
    let pointing = |name: &str, value: &Variant| match value {
        Variant::Instance(_) | Variant::ContentId(_) => true,
        Variant::String(_) => is_material_asset(name),
        _ => false,
    };
    let mut found: Vec<(PropertyCategory, ReferenceSlot)> = Vec::new();
    let mut seen: BTreeSet<&str> = NODE_PROPERTIES.iter().copied().collect();
    if let Some(class) = ReflectionRegistry::standard().class(node.class.name()) {
        for member in &class.members {
            if member.kind != super::MemberKind::Property || !seen.insert(member.name) {
                continue;
            }
            let backing = member
                .alias_for
                .filter(|target| stored.contains_key(target))
                .unwrap_or(member.name);
            let value = match stored.get(backing) {
                Some(prop @ (PropVal::Content(_) | PropVal::Ref(_) | PropVal::String(_))) => {
                    variant_from(prop, None)
                }
                Some(_) => continue,
                None => match &member.default {
                    Some(value) => value.clone(),
                    None => continue,
                },
            };
            if pointing(member.name, &value) {
                found.push((
                    member.category,
                    ReferenceSlot {
                        name: member.name,
                        label: member.display_name,
                        value,
                    },
                ));
            }
        }
    }
    for (name, prop) in &stored {
        if !seen.insert(name) || *name == ATTRIBUTES_PROP || *name == TAGS_PROP {
            continue;
        }
        if !matches!(
            prop,
            PropVal::Content(_) | PropVal::Ref(_) | PropVal::String(_)
        ) {
            continue;
        }
        let value = variant_from(prop, None);
        if pointing(name, &value) {
            found.push((
                PropertyCategory::Data,
                ReferenceSlot {
                    name,
                    label: crate::serialize::props::objects::field(name)
                        .map_or(name, |spec| spec.field()),
                    value,
                },
            ));
        }
    }
    found.sort_by(|(a_category, a), (b_category, b)| {
        category_rank(*a_category)
            .cmp(&category_rank(*b_category))
            .then_with(|| node_rank(a.name).cmp(&node_rank(b.name)))
            .then_with(|| a.label.cmp(b.label))
    });
    found.into_iter().map(|(_, slot)| slot).collect()
}

pub fn is_material_asset(name: &str) -> bool {
    name == "MaterialAsset" || name == crate::serialize::props::objects::RENDER_MATERIAL_ASSET
}

pub fn content_values(arena: &InstanceArena, id: InstanceId) -> Vec<(&'static str, String)> {
    reference_slots(arena, id)
        .into_iter()
        .filter_map(|slot| match slot.value {
            Variant::ContentId(value) | Variant::String(value) => Some((slot.name, value)),
            _ => None,
        })
        .collect()
}

pub fn write(
    arena: &mut InstanceArena,
    id: InstanceId,
    name: &str,
    value: Variant,
) -> Result<(), PropertyError> {
    let node = arena.get(id).ok_or(PropertyError::NoInstance)?;
    let registry = ReflectionRegistry::standard();
    if let Some(member) = registry.member(node.class.name(), name) {
        let lock = if member.mutability == Mutability::ReadOnly {
            Some(PropertyLock::ReadOnly)
        } else if member.security != Security::None {
            Some(PropertyLock::Restricted)
        } else {
            None
        };
        if let Some(lock) = lock {
            return Err(PropertyError::Locked {
                name: name.to_owned(),
                lock,
            });
        }
    }

    match name {
        "Name" => {
            let Variant::String(next) = value else {
                return Err(PropertyError::Type {
                    name: name.to_owned(),
                    expected: "string",
                });
            };
            arena
                .set_name(id, next)
                .map_err(|_| PropertyError::NoInstance)?;
            return Ok(());
        }
        "Archivable" => {
            let Variant::Bool(next) = value else {
                return Err(PropertyError::Type {
                    name: name.to_owned(),
                    expected: "bool",
                });
            };
            arena
                .get_mut(id)
                .ok_or(PropertyError::NoInstance)?
                .archivable = next;
            return Ok(());
        }
        "Locked" if node.class == ClassId::Object => {
            let Variant::Bool(next) = value else {
                return Err(PropertyError::Type {
                    name: name.to_owned(),
                    expected: "bool",
                });
            };
            arena
                .set_editor_locked(id, next)
                .map_err(|_| PropertyError::NoInstance)?;
            return Ok(());
        }
        "Parent" => {
            return Err(PropertyError::Locked {
                name: name.to_owned(),
                lock: PropertyLock::ReadOnly,
            });
        }
        _ => {}
    }

    let class = node.class;
    if class == ClassId::Object {
        return write_object(arena, id, name, value);
    }
    match write_gui_component_field(arena, id, name, value) {
        Ok(written) => written,
        Err(value) => write_through_record(arena, id, name, value),
    }
}

fn write_through_record(
    arena: &mut InstanceArena,
    id: InstanceId,
    name: &str,
    value: Variant,
) -> Result<(), PropertyError> {
    let registry = ReflectionRegistry::standard();
    let node = arena.get(id).ok_or(PropertyError::NoInstance)?;
    let class = node.class;
    let record = record_for(node);
    let mut props = live_props(&record);
    let name = registry
        .member(class.name(), name)
        .and_then(|member| member.alias_for)
        .filter(|target| props.contains_key(target))
        .unwrap_or(name);
    let Some((key, held)) = props.get_key_value(name) else {
        return Err(PropertyError::Unknown(name.to_owned()));
    };
    let key = *key;
    if matches!(held, PropVal::Blob(_)) {
        return Err(PropertyError::Locked {
            name: name.to_owned(),
            lock: PropertyLock::Opaque,
        });
    }
    let next = prop_from(held, value).ok_or_else(|| PropertyError::Type {
        name: name.to_owned(),
        expected: prop_type_name(held),
    })?;
    if !finite(&next) {
        return Err(PropertyError::Invalid {
            name: name.to_owned(),
            reason: "must be a number".to_owned(),
        });
    }
    if let (PropVal::Token(previous), PropVal::Token(token)) = (held, &next)
        && let Some(enum_name) = registry
            .member(class.name(), name)
            .and_then(|member| declared_enum(member.default.as_ref()))
        && !in_enum(enum_name, *previous, *token)
    {
        return Err(PropertyError::Invalid {
            name: name.to_owned(),
            reason: format!("is an {enum_name}, and {token} is not one"),
        });
    }
    for sibling in views_of(key) {
        props.remove(sibling);
    }
    props.insert(key, next);

    let rebuilt = Record {
        component: live_component(class, &props),
        ..record
    };
    let mut component = component_from_record(&rebuilt);
    carry_runtime_state(
        &arena.get(id).ok_or(PropertyError::NoInstance)?.component,
        &mut component,
    );
    arena
        .get_mut(id)
        .ok_or(PropertyError::NoInstance)?
        .component = component;
    Ok(())
}

fn write_gui_component_field(
    arena: &mut InstanceArena,
    id: InstanceId,
    name: &str,
    value: Variant,
) -> Result<Result<(), PropertyError>, Variant> {
    use crate::instance::object::ComponentKind;
    use crate::serialize::props::{gui_component_fields, gui_component_from_fields};
    let Some((kind, field)) = name.split_once('.') else {
        return Err(value);
    };
    let Some(gui) = ComponentKind::from_name(kind).and_then(ComponentKind::gui) else {
        return Err(value);
    };
    let Some(node) = arena.get(id) else {
        return Err(value);
    };
    let registry = ReflectionRegistry::standard();
    let member = registry.member(node.class.name(), name);
    if member.is_some_and(|member| member.alias_for.is_some()) || views_of(name).next().is_some() {
        return Err(value);
    }
    let components = match &node.component {
        InstanceComponent::GuiObject(object) => &object.components,
        InstanceComponent::GuiLayer(layer) => &layer.components,
        _ => return Err(value),
    };
    let Some(component) = components.get(gui) else {
        return Err(value);
    };
    let mut fields = gui_component_fields(component);
    let Some((key, held)) = fields.get_key_value(field) else {
        return Err(value);
    };
    let key = *key;
    if matches!(held, PropVal::Blob(_)) {
        return Err(value);
    }
    let Some(next) = prop_from(held, value) else {
        return Ok(Err(PropertyError::Type {
            name: name.to_owned(),
            expected: prop_type_name(held),
        }));
    };
    if !finite(&next) {
        return Ok(Err(PropertyError::Invalid {
            name: name.to_owned(),
            reason: "must be a number".to_owned(),
        }));
    }
    if let PropVal::Ref(Some(target)) = next
        && let Some(class) = crate::serialize::props::objects::FIELDS
            .iter()
            .find(|spec| spec.prop == name)
            .and_then(|spec| spec.ref_class)
        && arena
            .get(target)
            .is_none_or(|node| node.class.name() != class)
    {
        return Ok(Err(PropertyError::Invalid {
            name: name.to_owned(),
            reason: format!("must be a {class}"),
        }));
    }
    if let (PropVal::Token(previous), PropVal::Token(token)) = (held, &next)
        && let Some(enum_name) = member.and_then(|member| declared_enum(member.default.as_ref()))
        && !in_enum(enum_name, *previous, *token)
    {
        return Ok(Err(PropertyError::Invalid {
            name: name.to_owned(),
            reason: format!("is an {enum_name}, and {token} is not one"),
        }));
    }
    let next = match (crate::reflection::number_range(node.class, name), next) {
        (Some((min, max)), PropVal::Float(v)) => PropVal::Float(v.clamp(min, max)),
        (Some((min, max)), PropVal::Double(v)) => {
            PropVal::Double(v.clamp(f64::from(min), f64::from(max)))
        }
        (Some((min, max)), PropVal::Int(v)) => {
            PropVal::Int((v as f32).clamp(min, max.min(i32::MAX as f32)).round() as i32)
        }
        (_, next) => next,
    };
    let stamp = component.stamp;
    fields.insert(key, next);
    let mut rebuilt = crate::place::read::gui_component(
        &crate::place::write::gui_component_record(&gui_component_from_fields(gui, &fields)),
    );
    rebuilt.stamp = stamp;
    let Some(node) = arena.get_mut(id) else {
        return Ok(Err(PropertyError::NoInstance));
    };
    match &mut node.component {
        InstanceComponent::GuiObject(object) => object.components.insert(rebuilt),
        InstanceComponent::GuiLayer(layer) => layer.components.insert(rebuilt),
        _ => None,
    };
    Ok(Ok(()))
}

fn write_object(
    arena: &mut InstanceArena,
    id: InstanceId,
    name: &str,
    value: Variant,
) -> Result<(), PropertyError> {
    use crate::instance::object::{ComponentKind, Pose};
    use crate::serialize::props::objects;
    let frame = |value: &Variant| match value {
        Variant::Transform(transform) => {
            Some(Pose::from_arrays(transform.position, transform.rotation))
        }
        _ => None,
    };
    match name {
        objects::WORLD_TRANSFORM | objects::LOCAL_TRANSFORM => {
            let pose = frame(&value).ok_or_else(|| PropertyError::Type {
                name: name.to_owned(),
                expected: "Transform",
            })?;
            if !pose.is_finite() {
                return Err(PropertyError::Invalid {
                    name: name.to_owned(),
                    reason: "must be finite".to_owned(),
                });
            }
            let pose = pose.settled();
            let done = if name == objects::WORLD_TRANSFORM {
                arena.set_world_frame(id, pose)
            } else {
                arena.set_local_frame(id, pose)
            };
            return done.then_some(()).ok_or(PropertyError::NoInstance);
        }
        POSITION | ROTATION | LOCAL_POSITION => {
            let Variant::Vector3(vector) = value else {
                return Err(PropertyError::Type {
                    name: name.to_owned(),
                    expected: "Vector3",
                });
            };
            let vector = glam::Vec3::from_array(vector);
            if !vector.is_finite() {
                return Err(PropertyError::Invalid {
                    name: name.to_owned(),
                    reason: "must be finite".to_owned(),
                });
            }
            let local = name == LOCAL_POSITION;
            let current = if local {
                arena.local_frame(id)
            } else {
                arena.world_pose(id)
            }
            .ok_or(PropertyError::NoInstance)?;
            let pose = match name {
                ROTATION => Pose::new(current.position, crate::world_api::rotation_of(vector)),
                _ => Pose::new(vector, current.rotation),
            }
            .settled();
            let done = if local {
                arena.set_local_frame(id, pose)
            } else {
                arena.set_world_frame(id, pose)
            };
            return done.then_some(()).ok_or(PropertyError::NoInstance);
        }
        objects::SCALE => {
            let Variant::Float(scale) = value else {
                return Err(PropertyError::Type {
                    name: name.to_owned(),
                    expected: "number",
                });
            };
            return arena
                .scale_object_to(id, scale as f32)
                .then_some(())
                .ok_or(PropertyError::NoInstance);
        }
        _ => {}
    }
    let spec = objects::field(name).ok_or_else(|| PropertyError::Unknown(name.to_owned()))?;
    let kind: ComponentKind = spec.kind;
    let object = arena.object(id).ok_or(PropertyError::NoInstance)?;
    if !object.has(kind) {
        return Err(PropertyError::Invalid {
            name: name.to_owned(),
            reason: format!("needs a {} on the Object", kind.name()),
        });
    }
    let mut props = PropMap::new();
    if spec.prop == objects::GEOMETRY_SIZE {
        props.insert(
            spec.prop,
            PropVal::Vector3(object.geometry.as_ref().unwrap().size.to_array()),
        );
    } else {
        objects::builtin_props(object, None, kind, &mut props);
    }
    if kind.environment() {
        props.insert(
            objects::presence(ComponentKind::Volume),
            PropVal::Bool(true),
        );
    }
    let held_before = props.contains_key(spec.prop);
    let Some(held) = props
        .get(spec.prop)
        .cloned()
        .or_else(|| objects::placeholder(spec.value))
    else {
        return Err(PropertyError::Unknown(name.to_owned()));
    };
    if matches!(held, PropVal::Blob(_) | PropVal::BlobRef(..)) {
        return Err(PropertyError::Locked {
            name: name.to_owned(),
            lock: PropertyLock::Opaque,
        });
    }
    let value = match value {
        Variant::Color(srgb) if objects::is_linear_color(spec.prop) => Variant::Color(
            srgb.map(|channel| crate::color::srgb_channel_to_linear(channel.clamp(0.0, 1.0))),
        ),
        other => other,
    };
    let next = prop_from(&held, value).ok_or_else(|| PropertyError::Type {
        name: name.to_owned(),
        expected: prop_type_name(&held),
    })?;
    if !finite(&next) {
        return Err(PropertyError::Invalid {
            name: name.to_owned(),
            reason: "must be a number".to_owned(),
        });
    }
    let next = settle_field(name, spec.prop, next)?;
    if let (PropVal::Token(previous), PropVal::Token(token), Some(enum_name)) =
        (&held, &next, spec.enum_name)
        && !in_enum(enum_name, *previous, *token)
    {
        return Err(PropertyError::Invalid {
            name: name.to_owned(),
            reason: format!("is an {enum_name}, and {token} is not one"),
        });
    }
    if let (objects::GEOMETRY_SIZE, PropVal::Vector3(size)) = (spec.prop, &next) {
        return arena
            .edit_builtin(id, kind, |object| {
                object.geometry.as_mut().unwrap().size = glam::Vec3::from_array(*size);
            })
            .ok_or(PropertyError::NoInstance);
    }
    if spec.prop == objects::GEOMETRY_SHAPE
        && arena
            .object(id)
            .and_then(|object| object.geometry.as_ref())
            .is_some_and(|geometry| geometry.source.mesh().is_some())
    {
        return Err(PropertyError::Invalid {
            name: name.to_owned(),
            reason: crate::instance::object::MESH_SHAPE_REFUSAL.to_owned(),
        });
    }
    if spec.prop == objects::RIG_SKELETON_ROOT
        && let PropVal::Ref(Some(target)) = next
        && arena
            .get(target)
            .is_none_or(|node| node.class != ClassId::Object)
    {
        return Err(PropertyError::Invalid {
            name: name.to_owned(),
            reason: "must be an Object".to_owned(),
        });
    }
    props.insert(spec.prop, next);
    let rebuilt = objects::object_record_from_props(&props);
    if !held_before {
        let mut after = PropMap::new();
        objects::object_props(&rebuilt, &mut after);
        if !after.contains_key(spec.prop) {
            return Err(PropertyError::Invalid {
                name: name.to_owned(),
                reason: format!("does not apply to this {}'s form", kind.name()),
            });
        }
    }
    let Some(builtin) = rebuilt.to_object().take(kind) else {
        return Err(PropertyError::Unknown(name.to_owned()));
    };
    if let Some(needs) = builtin
        .needs()
        .find(|needs| arena.object(id).is_none_or(|object| !object.has(*needs)))
    {
        return Err(PropertyError::Invalid {
            name: name.to_owned(),
            reason: format!("needs a {} on the Object first", needs.name()),
        });
    }
    arena
        .edit_builtin(id, kind, move |object| {
            let stamp = object.stamp(kind).unwrap_or(0);
            let runtime = object.take(kind);
            let mut builtin = builtin;
            carry_builtin_runtime(runtime.as_ref(), &mut builtin);
            object.insert(builtin, stamp);
        })
        .ok_or(PropertyError::NoInstance)
}

pub fn raised_size(name: &str, value: &Variant) -> Option<String> {
    use crate::serialize::props::objects;
    let Variant::Vector3(size) = value else {
        return None;
    };
    let small = size.iter().any(|axis| axis.abs() < crate::world::MIN_SIZE);
    (matches!(name, objects::GEOMETRY_SIZE | objects::COLLIDER_SIZE) && small).then(|| {
        format!(
            "{name} is at least {} m on every axis: {}, {}, {} was raised to it",
            crate::world::MIN_SIZE,
            size[0],
            size[1],
            size[2]
        )
    })
}

fn settle_field(_name: &str, prop: &str, value: PropVal) -> Result<PropVal, PropertyError> {
    use crate::serialize::props::objects as o;
    Ok(match (prop, value) {
        (o::BODY_LINEAR_VELOCITY | o::BODY_ANGULAR_VELOCITY, PropVal::Vector3(velocity))
            if !velocity.iter().all(|axis| axis.is_finite()) =>
        {
            return Err(PropertyError::Invalid {
                name: prop.to_owned(),
                reason: "must be finite".to_owned(),
            });
        }
        (_, value) if infinite(&value) && o::takes_only_finite(prop) => {
            return Err(PropertyError::Invalid {
                name: prop.to_owned(),
                reason: "must be finite".to_owned(),
            });
        }
        (o::GEOMETRY_SIZE | o::COLLIDER_SIZE, PropVal::Vector3(size)) => {
            PropVal::Vector3(size.map(|axis| axis.abs().max(crate::world::MIN_SIZE)))
        }
        (o::LOD_RANGE, PropVal::Float(value)) => PropVal::Float(value.max(0.0)),
        (o::RENDER_TRANSPARENCY | o::RENDER_REFLECTANCE, PropVal::Float(value)) => {
            PropVal::Float(value.clamp(0.0, 1.0))
        }
        (
            o::CLICKABLE_MAXACTIVATIONDISTANCE
            | o::PROXIMITY_PROMPT_HOLDDURATION
            | o::PROXIMITY_PROMPT_MAXACTIVATIONDISTANCE
            | o::HIGHLIGHT_LINETHICKNESS,
            PropVal::Float(value),
        ) => PropVal::Float(value.max(0.0)),
        (o::HIGHLIGHT_TRANSPARENCY | o::HIGHLIGHT_FILLTRANSPARENCY, PropVal::Float(value)) => {
            PropVal::Float(value.clamp(0.0, 1.0))
        }
        (o::GRAVITY_FIELD_STRENGTH, PropVal::Float(value)) => {
            PropVal::Float(value.clamp(-1.0e4, 1.0e4))
        }
        (o::GRAVITY_FIELD_RADIUS, PropVal::Float(value)) => PropVal::Float(value.clamp(0.0, 2.8e5)),
        (o::GRAVITY_FIELD_PRIORITY, PropVal::Int(value)) => {
            PropVal::Int(value.clamp(-1_000_000, 1_000_000))
        }
        (o::GRAVITY_FIELD_DIRECTION, PropVal::Vector3(direction)) => {
            let direction = glam::Vec3::from_array(direction);
            if direction.length_squared() <= 1e-8 {
                return Err(PropertyError::Invalid {
                    name: _name.to_owned(),
                    reason: "must not be zero".to_owned(),
                });
            }
            PropVal::Vector3(direction.normalize().to_array())
        }
        (_, value) => value,
    })
}

fn carry_builtin_runtime(
    previous: Option<&crate::instance::object::BuiltinComponent>,
    next: &mut crate::instance::object::BuiltinComponent,
) {
    use crate::instance::object::BuiltinComponent;
    match (previous, next) {
        (Some(BuiltinComponent::RigidBody(old)), BuiltinComponent::RigidBody(new)) => {
            new.network_owner = old.network_owner;
            new.ownership_rule = old.ownership_rule;
            new.owner_cooldown = old.owner_cooldown;
            new.authority_epoch = old.authority_epoch;
        }
        (Some(BuiltinComponent::Movement(old)), BuiltinComponent::Movement(new)) => {
            new.input = old.input;
            new.runtime = old.runtime.clone();
        }
        (Some(BuiltinComponent::ReflectionProbe(old)), BuiltinComponent::ReflectionProbe(new)) => {
            new.bake_state = old.bake_state;
        }
        (
            Some(BuiltinComponent::LightProbeVolume(old)),
            BuiltinComponent::LightProbeVolume(new),
        ) => new.bake_state = old.bake_state,
        _ => {}
    }
}

const VIEWS: &[&[&str]] = &[&["Transform", "Position", "Axis", "SecondaryAxis"]];

fn carry_video(old: &crate::gui::VideoProperties, new: &mut crate::gui::VideoProperties) {
    new.duration = old.duration;
    new.resolution = old.resolution;
    new.frame_rate = old.frame_rate;
    new.status = old.status;
    new.failure.clone_from(&old.failure);
    new.announced = old.announced;
    new.probed.clone_from(&old.probed);
    new.autoplayed = old.autoplayed;
    if new.cue == old.cue && new.cue_serial == old.cue_serial {
        new.position = old.position;
        new.laps = old.laps;
    }
}

fn views_of(written: &str) -> impl Iterator<Item = &'static str> {
    VIEWS
        .iter()
        .filter(move |group| group.contains(&written))
        .flat_map(|group| group.iter().copied())
        .filter(move |name| *name != written)
}

fn carry_gui_stamps(old: &crate::gui::GuiComponents, new: &mut crate::gui::GuiComponents) {
    for held in old.iter() {
        if let Some(component) = new.get_mut(held.kind) {
            component.stamp = held.stamp;
        }
    }
}

pub(crate) fn carry_runtime_state(
    previous: &crate::instance::InstanceComponent,
    next: &mut crate::instance::InstanceComponent,
) {
    use crate::instance::InstanceComponent;
    match (previous, next) {
        (InstanceComponent::Object(old), InstanceComponent::Object(new)) => {
            new.in_world = old.in_world;
            for kind in crate::instance::object::ComponentKind::ALL {
                let Some(stamp) = old.stamp(kind) else {
                    continue;
                };
                if let Some(mut builtin) = new.take(kind) {
                    carry_builtin_runtime(old.get(kind).as_ref(), &mut builtin);
                    new.insert(builtin, stamp);
                }
            }
        }
        (InstanceComponent::PhysicsSettings(old), InstanceComponent::PhysicsSettings(new)) => {
            let moved = (&old.collision_groups, &old.apart) != (&new.collision_groups, &new.apart);
            new.groups_stamp = old.groups_stamp + u64::from(moved);
        }
        (InstanceComponent::Camera(old), InstanceComponent::Camera(new)) => {
            new.interpolation = old.interpolation;
            new.components.carry_stamps(&old.components);
        }
        (InstanceComponent::Environment(old), InstanceComponent::Environment(new)) => {
            new.components.carry_stamps(&old.components);
        }
        (InstanceComponent::LightingScenario(old), InstanceComponent::LightingScenario(new)) => {
            new.components.carry_stamps(&old.components);
        }
        (InstanceComponent::GuiObject(old), InstanceComponent::GuiObject(new)) => {
            if let (Some(old), Some(new)) = (old.video.as_deref(), new.video.as_deref_mut()) {
                carry_video(old, new);
            }
            carry_gui_stamps(&old.components, &mut new.components);
        }
        (InstanceComponent::GuiLayer(old), InstanceComponent::GuiLayer(new)) => {
            carry_gui_stamps(&old.components, &mut new.components);
        }
        (InstanceComponent::Sound(old), InstanceComponent::Sound(new)) => {
            new.transient = old.transient;
            new.play_count = old.play_count;
            new.playback_generation = old.playback_generation;
            new.pause_generation = old.pause_generation;
            new.stop_generation = old.stop_generation;
        }
        (InstanceComponent::Joint(old), InstanceComponent::Joint(new)) => {
            new.enabled = old.enabled;
        }
        (InstanceComponent::StatsItem(old), InstanceComponent::StatsItem(new)) => {
            new.metric = old.metric;
        }
        _ => {}
    }
}

fn enum_value_from_token(enum_name: &str, token: u32) -> u32 {
    let Some(items) = enums::enum_items(enum_name) else {
        return token;
    };
    if items.iter().any(|(_, value)| *value == token) {
        return token;
    }
    items.get(token as usize).map_or(token, |(_, value)| *value)
}

fn infinite(prop: &PropVal) -> bool {
    match prop {
        PropVal::Float(value) => value.is_infinite(),
        PropVal::Color(value) | PropVal::Vector3(value) => value.iter().any(|v| v.is_infinite()),
        _ => false,
    }
}

fn finite(prop: &PropVal) -> bool {
    match prop {
        PropVal::Float(value) => !value.is_nan(),
        PropVal::Double(value) => !value.is_nan(),
        PropVal::Color(value) | PropVal::Vector3(value) => !value.iter().any(|v| v.is_nan()),
        PropVal::Vector2(value) => !value.iter().any(|v| v.is_nan()),
        PropVal::UDim2 { x, y } => !x.0.is_nan() && !y.0.is_nan(),
        PropVal::Transform { position, rotation } => {
            position.iter().chain(rotation).all(|v| v.is_finite())
        }
        PropVal::PhysicalProperties(Some(values)) => !values.iter().any(|v| v.is_nan()),
        _ => true,
    }
}

fn in_enum(enum_name: &str, previous: u32, token: u32) -> bool {
    let Some(items) = enums::enum_items(enum_name) else {
        return true;
    };
    if items.iter().any(|(_, candidate)| *candidate == previous) {
        items.iter().any(|(_, candidate)| *candidate == token)
    } else {
        (token as usize) < items.len()
    }
}

fn token_from_enum_value(enum_name: &str, previous: u32, value: u32) -> u32 {
    let Some(items) = enums::enum_items(enum_name) else {
        return value;
    };
    if items.iter().any(|(_, candidate)| *candidate == previous) {
        return value;
    }
    items
        .iter()
        .position(|(_, candidate)| *candidate == value)
        .map_or(value, |index| index as u32)
}

fn declared_enum(default: Option<&Variant>) -> Option<&'static str> {
    match default {
        Some(Variant::Enum(EnumValue { enum_name, .. })) => Some(enum_name),
        _ => None,
    }
}

fn category_rank(category: PropertyCategory) -> u8 {
    match category {
        PropertyCategory::Data => 0,
        PropertyCategory::Appearance => 1,
        PropertyCategory::Behavior => 2,
        PropertyCategory::State => 3,
    }
}

fn node_rank(name: &str) -> u8 {
    match name {
        "Name" => 0,
        "Parent" => 1,
        "Archivable" => 2,
        _ => 3,
    }
}

fn prop_type_name(prop: &PropVal) -> &'static str {
    match prop {
        PropVal::String(_) => "string",
        PropVal::Blob(_) | PropVal::BlobRef(..) => "binary blob",
        PropVal::Content(_) => "content id",
        PropVal::Bool(_) => "bool",
        PropVal::Int(_) => "integer",
        PropVal::Float(_) | PropVal::Double(_) => "number",
        PropVal::Token(_) => "enum item",
        PropVal::Color(_) => "Color",
        PropVal::Vector2(_) => "Vector2",
        PropVal::Vector3(_) => "Vector3",
        PropVal::UDim2 { .. } => "UDim2",
        PropVal::Transform { .. } => "Transform",
        PropVal::Ref(_) => "instance reference",
        PropVal::PhysicalProperties(_) => "PhysicalProperties",
    }
}

fn variant_from(prop: &PropVal, enum_name: Option<&'static str>) -> Variant {
    match prop {
        PropVal::String(value) => Variant::String(value.clone()),
        PropVal::Blob(bytes) => Variant::String(format!("<{} bytes>", bytes.len())),
        PropVal::BlobRef(kind, hash) => Variant::String(format!("<{} {hash}>", kind.extension())),
        PropVal::Content(value) => Variant::ContentId(value.clone()),
        PropVal::Bool(value) => Variant::Bool(*value),
        PropVal::Int(value) => Variant::Int(i64::from(*value)),
        PropVal::Float(value) => Variant::Float(f64::from(*value)),
        PropVal::Double(value) => Variant::Float(*value),
        PropVal::Token(value) => match enum_name {
            Some(enum_name) => Variant::Enum(EnumValue {
                enum_name,
                value: enum_value_from_token(enum_name, *value),
            }),
            None => Variant::Int(i64::from(*value)),
        },
        PropVal::Color(value) => Variant::Color(*value),
        PropVal::Vector2(value) => Variant::Vector2(*value),
        PropVal::Vector3(value) => Variant::Vector3(*value),
        PropVal::UDim2 { x, y } => Variant::UDim2([
            UDimValue {
                scale: x.0,
                offset: x.1,
            },
            UDimValue {
                scale: y.0,
                offset: y.1,
            },
        ]),
        PropVal::Transform { position, rotation } => Variant::Transform(TransformValue {
            position: *position,
            rotation: *rotation,
        }),
        PropVal::Ref(value) => Variant::Instance(*value),
        PropVal::PhysicalProperties(Some(values)) => {
            Variant::PhysicalProperties(crate::PhysicalProperties::custom(
                values[0], values[1], values[2], values[3], values[4],
            ))
        }
        PropVal::PhysicalProperties(None) => Variant::Nil,
    }
}

fn prop_from(held: &PropVal, value: Variant) -> Option<PropVal> {
    Some(match held {
        PropVal::String(_) => PropVal::String(match value {
            Variant::String(value) | Variant::ContentId(value) => value,
            _ => return None,
        }),
        PropVal::Blob(_) | PropVal::BlobRef(..) => return None,
        PropVal::Content(_) => PropVal::Content(match value {
            Variant::String(value) | Variant::ContentId(value) => value,
            _ => return None,
        }),
        PropVal::Bool(_) => PropVal::Bool(match value {
            Variant::Bool(value) => value,
            _ => return None,
        }),
        PropVal::Int(_) => PropVal::Int(match value {
            Variant::Int(value) => value as i32,
            Variant::Float(value) => value.round() as i32,
            Variant::Enum(item) => item.value as i32,
            _ => return None,
        }),
        PropVal::Float(_) => PropVal::Float(number(&value)? as f32),
        PropVal::Double(_) => PropVal::Double(number(&value)?),
        PropVal::Token(previous) => PropVal::Token(match value {
            Variant::Enum(item) => token_from_enum_value(item.enum_name, *previous, item.value),
            Variant::Int(value) if value >= 0 => value as u32,
            _ => return None,
        }),
        PropVal::Color(_) => PropVal::Color(match value {
            Variant::Color(value) => value,
            _ => return None,
        }),
        PropVal::Vector2(_) => PropVal::Vector2(match value {
            Variant::Vector2(value) => value,
            _ => return None,
        }),
        PropVal::Vector3(_) => PropVal::Vector3(match value {
            Variant::Vector3(value) => value,
            _ => return None,
        }),
        PropVal::UDim2 { .. } => match value {
            Variant::UDim2([x, y]) => PropVal::UDim2 {
                x: (x.scale, x.offset),
                y: (y.scale, y.offset),
            },
            Variant::UDim(x) => PropVal::UDim2 {
                x: (x.scale, x.offset),
                y: (0.0, 0),
            },
            _ => return None,
        },
        PropVal::Transform { .. } => match value {
            Variant::Transform(frame) => PropVal::Transform {
                position: frame.position,
                rotation: frame.rotation,
            },
            _ => return None,
        },
        PropVal::Ref(_) => PropVal::Ref(match value {
            Variant::Instance(value) => value,
            Variant::Nil => None,
            _ => return None,
        }),
        PropVal::PhysicalProperties(_) => PropVal::PhysicalProperties(match value {
            Variant::PhysicalProperties(properties) => Some([
                properties.density,
                properties.friction,
                properties.elasticity,
                properties.friction_weight,
                properties.elasticity_weight,
            ]),
            Variant::Nil => None,
            _ => return None,
        }),
    })
}

fn number(value: &Variant) -> Option<f64> {
    match value {
        Variant::Float(value) => Some(*value),
        Variant::Int(value) => Some(*value as f64),
        _ => None,
    }
}

pub fn enum_choices(slot: &PropertySlot) -> Vec<&'static str> {
    let Some(enum_name) = slot.enum_name else {
        return Vec::new();
    };
    let Some(items) = enums::enum_items(enum_name) else {
        return Vec::new();
    };
    let mut names = Vec::new();
    let mut values = BTreeMap::new();
    for (name, value) in items {
        if values.insert(*value, *name).is_none() {
            names.push(*name);
        }
    }
    names
}

#[cfg(test)]
mod tests;
