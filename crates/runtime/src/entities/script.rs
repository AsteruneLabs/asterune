use asterune_entities::glam::{Quat, Vec3};
use asterune_entities::{ComponentId, ComponentInfo, FieldKind};
use rustc_hash::FxHashMap;

use super::host::Entities;
use crate::instance::InstanceArena;
use crate::instance::ecs::{ComponentDef, FieldType, FieldValue};

thread_local! {
    static SCRIPT_WORK: std::cell::Cell<u32> = const { std::cell::Cell::new(0) };
}

pub fn script_work_running() -> bool {
    SCRIPT_WORK.with(|depth| depth.get() > 0)
}

#[doc(hidden)]
pub struct ScriptWork(());

impl ScriptWork {
    #[doc(hidden)]
    pub fn begin() -> Self {
        SCRIPT_WORK.with(|depth| depth.set(depth.get() + 1));
        ScriptWork(())
    }
}

impl Drop for ScriptWork {
    fn drop(&mut self) {
        SCRIPT_WORK.with(|depth| depth.set(depth.get() - 1));
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum ScriptValue {
    Number(f64),
    Bool(bool),
    Vec2([f32; 2]),
    Vec3([f32; 3]),
    Quat([f32; 4]),
    Color([f32; 3]),
    Enum(u32),
    Entity(u64),
}

pub fn entity_fields(def: &ComponentDef) -> Result<Vec<(String, FieldKind, Vec<String>)>, String> {
    if !crate::instance::ecs::is_valid_name(&def.name) {
        return Err(format!("{} is not a name a component can have", def.name));
    }
    if super::BUILTIN_NAMES.contains(&def.name.as_str()) {
        return Err(format!(
            "{} is a built-in entity component (Entity.{}): give this one another name",
            def.name, def.name
        ));
    }
    let mut out = Vec::with_capacity(def.fields.len());
    for field in &def.fields {
        if !crate::instance::ecs::is_valid_name(&field.name) {
            return Err(format!("{} is not a name a field can have", field.name));
        }
        if out.iter().any(|(name, _, _)| *name == field.name) {
            return Err(format!("{} is declared twice", field.name));
        }
        let (kind, variants) = match &field.ty {
            FieldType::Number { .. } => (FieldKind::F32, Vec::new()),
            FieldType::Integer { .. } => (FieldKind::I32, Vec::new()),
            FieldType::Boolean => (FieldKind::Bool, Vec::new()),
            FieldType::Enum(members) => (
                FieldKind::Enum,
                members.names().into_iter().map(str::to_owned).collect(),
            ),
            FieldType::Vector2 => (FieldKind::Vec2, Vec::new()),
            FieldType::Vector3 => (FieldKind::Vec3, Vec::new()),
            FieldType::Color => (FieldKind::Color, Vec::new()),
            _ => {
                return Err(format!(
                    "field {} is a {}, and a component of entities holds plain fixed-size \
                     values only: Component.number, integer, boolean, enum, vector2, vector3 \
                     and color. Keep the rest on an instance (world = \"Instances\")",
                    field.name,
                    field.ty.name()
                ));
            }
        };
        out.push((field.name.clone(), kind, variants));
    }
    if out.len() > asterune_entities::MAX_FIELDS {
        return Err(format!(
            "{} fields are too many for a component of entities, which holds at most {}",
            out.len(),
            asterune_entities::MAX_FIELDS
        ));
    }
    Ok(out)
}

fn field_default(value: &FieldValue, kind: FieldKind, variants: &[String]) -> ScriptValue {
    match (value, kind) {
        (FieldValue::Float(v), _) => ScriptValue::Number(*v),
        (FieldValue::Int(v), _) => ScriptValue::Number(*v as f64),
        (FieldValue::Bool(v), _) => ScriptValue::Bool(*v),
        (FieldValue::Vector2(v), _) => ScriptValue::Vec2(*v),
        (FieldValue::Vector3(v), _) => ScriptValue::Vec3(*v),
        (FieldValue::Color(v), _) => ScriptValue::Color(*v),
        (FieldValue::Enum(name), _) => {
            ScriptValue::Enum(variants.iter().position(|v| v == name).unwrap_or(0) as u32)
        }
        _ => zero(kind),
    }
}

fn zero(kind: FieldKind) -> ScriptValue {
    match kind {
        FieldKind::Bool => ScriptValue::Bool(false),
        FieldKind::Vec2 => ScriptValue::Vec2([0.0; 2]),
        FieldKind::Vec3 => ScriptValue::Vec3([0.0; 3]),
        FieldKind::Quat => ScriptValue::Quat([0.0, 0.0, 0.0, 1.0]),
        FieldKind::Color => ScriptValue::Color([1.0; 3]),
        FieldKind::Enum => ScriptValue::Enum(0),
        FieldKind::Entity => ScriptValue::Entity(u64::MAX),
        _ => ScriptValue::Number(0.0),
    }
}

pub fn encode(kind: FieldKind, value: ScriptValue, out: &mut [u8]) -> Result<(), &'static str> {
    let f32s = |out: &mut [u8], values: &[f32]| {
        for (i, v) in values.iter().enumerate() {
            out[i * 4..i * 4 + 4].copy_from_slice(&v.to_le_bytes());
        }
    };
    match (kind, value) {
        (FieldKind::F32, ScriptValue::Number(v)) => f32s(out, &[v as f32]),
        (FieldKind::I32, ScriptValue::Number(v)) => {
            out[..4].copy_from_slice(&(v as i32).to_le_bytes())
        }
        (FieldKind::U32, ScriptValue::Number(v)) => {
            out[..4].copy_from_slice(&(v.max(0.0) as u32).to_le_bytes())
        }
        (FieldKind::U16, ScriptValue::Number(v)) => {
            out[..2].copy_from_slice(&(v.max(0.0) as u16).to_le_bytes())
        }
        (FieldKind::U8, ScriptValue::Number(v)) => out[0] = v.max(0.0) as u8,
        (FieldKind::Bool, ScriptValue::Bool(v)) => out[0] = u8::from(v),
        (FieldKind::Enum, ScriptValue::Enum(v)) => out[..4].copy_from_slice(&v.to_le_bytes()),
        (FieldKind::Enum, ScriptValue::Number(v)) => {
            out[..4].copy_from_slice(&(v.max(0.0) as u32).to_le_bytes())
        }
        (FieldKind::Vec2, ScriptValue::Vec2(v)) => f32s(out, &v),
        (FieldKind::Vec3, ScriptValue::Vec3(v)) => f32s(out, &v),
        (FieldKind::Color, ScriptValue::Color(v) | ScriptValue::Vec3(v)) => f32s(out, &v),
        (FieldKind::Quat, ScriptValue::Quat(v)) => {
            let q = Quat::from_array(v);
            let q = if q.length_squared() > 1e-12 {
                q.normalize()
            } else {
                Quat::IDENTITY
            };
            f32s(out, &q.to_array())
        }
        (FieldKind::Entity, ScriptValue::Entity(bits)) => {
            out[..8].copy_from_slice(&bits.to_le_bytes())
        }
        _ => return Err(kind_expects(kind)),
    }
    Ok(())
}

pub fn kind_expects(kind: FieldKind) -> &'static str {
    match kind {
        FieldKind::F32 | FieldKind::I32 | FieldKind::U32 | FieldKind::U16 | FieldKind::U8 => {
            "a number"
        }
        FieldKind::Bool => "a boolean",
        FieldKind::Enum => "one of its enum's names, or its index from 0",
        FieldKind::Vec2 => "a Vector2",
        FieldKind::Vec3 => "a Vector3",
        FieldKind::Quat => "a Transform (its rotation is kept)",
        FieldKind::Color => "a Color",
        FieldKind::Entity => "an entity",
        FieldKind::Raw { .. } => "raw bytes (not settable from a script)",
    }
}

pub fn decode(kind: FieldKind, bytes: &[u8]) -> ScriptValue {
    let f = |i: usize| f32::from_le_bytes(bytes[i * 4..i * 4 + 4].try_into().expect("4 bytes"));
    let u = |i: usize| u32::from_le_bytes(bytes[i * 4..i * 4 + 4].try_into().expect("4 bytes"));
    match kind {
        FieldKind::F32 => ScriptValue::Number(f64::from(f(0))),
        FieldKind::I32 => ScriptValue::Number(f64::from(u(0) as i32)),
        FieldKind::U32 => ScriptValue::Number(f64::from(u(0))),
        FieldKind::U16 => ScriptValue::Number(f64::from(u16::from_le_bytes([bytes[0], bytes[1]]))),
        FieldKind::U8 => ScriptValue::Number(f64::from(bytes[0])),
        FieldKind::Bool => ScriptValue::Bool(bytes[0] != 0),
        FieldKind::Enum => ScriptValue::Enum(u(0)),
        FieldKind::Vec2 => ScriptValue::Vec2([f(0), f(1)]),
        FieldKind::Vec3 => ScriptValue::Vec3([f(0), f(1), f(2)]),
        FieldKind::Color => ScriptValue::Color([f(0), f(1), f(2)]),
        FieldKind::Quat => ScriptValue::Quat([f(0), f(1), f(2), f(3)]),
        FieldKind::Entity => {
            ScriptValue::Entity(u64::from_le_bytes(bytes[..8].try_into().expect("8 bytes")))
        }
        FieldKind::Raw { .. } => ScriptValue::Number(0.0),
    }
}

#[derive(Default)]
pub(crate) struct ScriptComponents {
    seen: Option<u64>,
    by_name: FxHashMap<String, ComponentId>,
    defaults: FxHashMap<ComponentId, Vec<u8>>,
    problems: Vec<String>,
}

fn pack(info: &ComponentInfo, value: impl Fn(&str) -> ScriptValue) -> Vec<u8> {
    let mut out = vec![0u8; info.size];
    for field in &info.fields {
        let size = field.kind.size();
        let _ = encode(
            field.kind,
            value(&field.name),
            &mut out[field.offset..field.offset + size],
        );
    }
    out
}

fn builtin_default(name: &str, field: &str) -> Option<ScriptValue> {
    let one = ScriptValue::Number(1.0);
    Some(match (name, field) {
        ("Transform", "Rotation") | ("AttachedTo", "OffsetRotation") => {
            ScriptValue::Quat(Quat::IDENTITY.to_array())
        }
        ("Transform", "Scale") | ("AttachedTo", "OffsetScale") => one,
        ("NonUniformScale", "Scale") => ScriptValue::Vec3(Vec3::ONE.to_array()),
        ("Renderable", "Color") => ScriptValue::Color([1.0; 3]),
        ("Gravity", "Scale") => one,
        ("Lifetime", "Remaining") => one,
        ("Collider", "Size") => ScriptValue::Vec3(Vec3::ONE.to_array()),
        ("Projectile", "Radius") => ScriptValue::Number(0.1),
        ("Projectile", "IgnoreOwner") => ScriptValue::Bool(true),
        ("Wind", "Stiffness") => ScriptValue::Number(0.05),
        ("AttachedTo", "Instance") => ScriptValue::Number(f64::from(u32::MAX)),
        _ => return None,
    })
}

impl Entities {
    pub fn sync_definitions(&mut self, arena: &InstanceArena) -> Vec<String> {
        let revision = arena.entity_definitions_revision();
        if self.scripts.seen == Some(revision) {
            return Vec::new();
        }
        self.scripts.seen = Some(revision);
        let mut said = Vec::new();
        let mut problems = Vec::new();
        for (name, def) in arena.entity_component_definitions() {
            let Ok(fields) = entity_fields(def) else {
                continue;
            };
            let defaults: Vec<ScriptValue> = def
                .fields
                .iter()
                .zip(&fields)
                .map(|(field, (_, kind, variants))| field_default(&field.default, *kind, variants))
                .collect();
            let world = self.world_mut();
            let id = match world.registry().by_name(name) {
                Some(id) => {
                    let info = world.registry().info(id);
                    let same = info.fields.len() == fields.len()
                        && info
                            .fields
                            .iter()
                            .zip(&fields)
                            .all(|(a, (name, kind, _))| a.name == *name && a.kind == *kind);
                    if !same {
                        problems.push(format!(
                            "the entity component {name} changed its fields while entities hold \
                             it: they keep the old ones until the place starts again"
                        ));
                    }
                    id
                }
                None => match world.register_dynamic(name, &fields) {
                    Ok(id) => id,
                    Err(error) => {
                        problems.push(format!("the entity component {name}: {error}"));
                        continue;
                    }
                },
            };
            let info = self.world().registry().info(id).clone();
            let packed = pack(&info, |field| {
                info.field_index(field)
                    .and_then(|i| defaults.get(i).copied())
                    .unwrap_or_else(|| zero(info.fields[info.field_index(field).unwrap_or(0)].kind))
            });
            self.scripts.defaults.insert(id, packed);
            self.scripts.by_name.insert(name.clone(), id);
        }
        for problem in &problems {
            if !self.scripts.problems.contains(problem) {
                said.push(problem.clone());
            }
        }
        self.scripts.problems = problems;
        said
    }

    pub fn component_named(&self, name: &str) -> Option<ComponentId> {
        if let Some(index) = super::BUILTIN_NAMES.iter().position(|n| *n == name) {
            return Some(ComponentId(index as u32));
        }
        self.scripts.by_name.get(name).copied()
    }

    pub fn default_bytes(&mut self, component: ComponentId) -> &[u8] {
        if !self.scripts.defaults.contains_key(&component) {
            let info = self.world().registry().info(component).clone();
            let packed = pack(&info, |field| {
                builtin_default(&info.name, field)
                    .unwrap_or_else(|| zero(info.fields[info.field_index(field).unwrap_or(0)].kind))
            });
            self.scripts.defaults.insert(component, packed);
        }
        &self.scripts.defaults[&component]
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn values_round_trip_through_bytes() {
        for (kind, value) in [
            (FieldKind::F32, ScriptValue::Number(2.5)),
            (FieldKind::I32, ScriptValue::Number(-7.0)),
            (FieldKind::Bool, ScriptValue::Bool(true)),
            (FieldKind::Vec3, ScriptValue::Vec3([1.0, 2.0, 3.0])),
            (FieldKind::Color, ScriptValue::Color([0.5, 0.25, 1.0])),
            (FieldKind::Enum, ScriptValue::Enum(2)),
            (
                FieldKind::Entity,
                ScriptValue::Entity(0x0000_0003_0000_0009),
            ),
        ] {
            let mut bytes = vec![0u8; kind.size()];
            encode(kind, value, &mut bytes).unwrap();
            assert_eq!(decode(kind, &bytes), value);
        }
        let mut bytes = [0u8; 4];
        assert!(encode(FieldKind::F32, ScriptValue::Bool(true), &mut bytes).is_err());
    }
}
