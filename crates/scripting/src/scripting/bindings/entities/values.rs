use std::sync::Arc;

use asterune_entities::glam::{Quat, Vec2, Vec3};
use asterune_entities::{ComponentId, ComponentInfo, Entity, FieldInfo, FieldKind};
use mlua::{IntoLua, Lua, MetaMethod, Table, UserData, UserDataFields, UserDataMethods, Value};

use crate::entities::Entities;
use crate::entities::script::{ScriptValue, decode, encode, kind_expects};
use crate::instance::InstanceArena;
use crate::scripting::components::api::LuaComponentDef;
use crate::scripting::components::values::lua_type_name;
use crate::scripting::values::color::LuaColor;
use crate::scripting::values::dimensions::LuaVec2;
use crate::scripting::values::transform::LuaTransform;

#[derive(Clone)]
pub(crate) struct LuaEntityComponent {
    pub(crate) id: ComponentId,
    pub(crate) name: Arc<str>,
}

impl UserData for LuaEntityComponent {
    fn add_fields<F: UserDataFields<Self>>(fields: &mut F) {
        fields.add_meta_field("__type", "EntityComponent");
        fields.add_field_method_get("Name", |_, this| Ok(this.name.to_string()));
    }

    fn add_methods<M: UserDataMethods<Self>>(methods: &mut M) {
        methods.add_meta_method(MetaMethod::ToString, |_, this, ()| {
            Ok(format!("Entity.{}", this.name))
        });
    }
}

pub(crate) fn builtin_table(lua: &Lua) -> mlua::Result<Table> {
    let table = lua.create_table()?;
    for (index, name) in crate::entities::BUILTIN_NAMES.iter().enumerate() {
        table.set(
            *name,
            LuaEntityComponent {
                id: ComponentId(index as u32),
                name: Arc::from(*name),
            },
        )?;
    }
    table.set_readonly(true);
    Ok(table)
}

pub(crate) fn component_name(value: &Value, what: &str) -> mlua::Result<Arc<str>> {
    match value {
        Value::UserData(data) => {
            if let Ok(builtin) = data.borrow::<LuaEntityComponent>() {
                return Ok(Arc::clone(&builtin.name));
            }
            if let Ok(def) = data.borrow::<LuaComponentDef>() {
                return Ok(Arc::clone(&def.name));
            }
            Err(not_a_component(what, value))
        }
        Value::String(name) => Ok(Arc::from(name.to_str()?.as_ref())),
        _ => Err(not_a_component(what, value)),
    }
}

fn not_a_component(what: &str, value: &Value) -> mlua::Error {
    mlua::Error::runtime(format!(
        "{what} expects an entity component: a built-in (Entity.Transform) or a definition \
         with world = \"Entities\" (require(game.Shared.Components.Boid)), got a {}",
        lua_type_name(value)
    ))
}

pub(crate) fn component_id(
    value: &Value,
    entities: &mut Entities,
    arena: &InstanceArena,
    what: &str,
) -> mlua::Result<ComponentId> {
    if let Value::UserData(data) = value
        && let Ok(builtin) = data.borrow::<LuaEntityComponent>()
    {
        return Ok(builtin.id);
    }
    let name = component_name(value, what)?;
    if let Some(id) = entities.component_named(&name) {
        return Ok(id);
    }
    for problem in entities.sync_definitions(arena) {
        tracing::warn!("{problem}");
    }
    entities.component_named(&name).ok_or_else(|| {
        let instance_component = arena
            .entity_component_definitions()
            .get(name.as_ref())
            .is_none()
            && matches!(value, Value::UserData(_));
        mlua::Error::runtime(if instance_component {
            format!(
                "{what}: {name} is a component of instances. A component of entities says so \
                 in its definition: Component.define({{ ... }}, {{ world = \"Entities\" }})"
            )
        } else {
            format!("{what}: there is no entity component named {name}")
        })
    })
}

pub(crate) fn entity_value(entity: Entity) -> Value {
    Value::LightUserData(mlua::LightUserData(entity.to_bits() as usize as *mut _))
}

pub(crate) fn entity_of(value: &Value) -> Option<Entity> {
    match value {
        Value::LightUserData(data) if !data.0.is_null() => {
            Some(Entity::from_bits(data.0 as usize as u64))
        }
        _ => None,
    }
}

pub(crate) fn expect_entity(value: &Value, what: &str) -> mlua::Result<Entity> {
    entity_of(value).ok_or_else(|| {
        mlua::Error::runtime(format!(
            "{what} expects an entity (what Entities.spawn answers), got a {}",
            lua_type_name(value)
        ))
    })
}

pub(crate) fn script_value(field: &FieldInfo, value: &Value) -> Result<ScriptValue, String> {
    let wrong = || {
        format!(
            "{} takes {}, not a {}",
            field.name,
            kind_expects(field.kind),
            lua_type_name(value)
        )
    };
    let number = |v: &Value| match v {
        Value::Number(n) => Some(*n),
        Value::Integer(n) => Some(*n as f64),
        _ => None,
    };
    Ok(match field.kind {
        FieldKind::F32 | FieldKind::I32 | FieldKind::U32 | FieldKind::U16 | FieldKind::U8 => {
            ScriptValue::Number(number(value).ok_or_else(wrong)?)
        }
        FieldKind::Bool => match value {
            Value::Boolean(b) => ScriptValue::Bool(*b),
            _ => return Err(wrong()),
        },
        FieldKind::Enum => match value {
            Value::String(name) => {
                let name = name.to_str().map_err(|e| e.to_string())?;
                let index = field
                    .variants
                    .iter()
                    .position(|v| *v == *name)
                    .ok_or_else(|| {
                        format!(
                            "{} is one of {}, not {:?}",
                            field.name,
                            field.variants.join(", "),
                            &*name
                        )
                    })?;
                ScriptValue::Enum(index as u32)
            }
            _ => {
                let index = number(value).ok_or_else(wrong)?;
                if index < 0.0 || (index as usize) >= field.variants.len().max(1) {
                    return Err(format!(
                        "{} is one of {} (0 to {}), not {index}",
                        field.name,
                        field.variants.join(", "),
                        field.variants.len().saturating_sub(1)
                    ));
                }
                ScriptValue::Enum(index as u32)
            }
        },
        FieldKind::Vec2 => match value {
            Value::UserData(data) => match data.borrow::<LuaVec2>() {
                Ok(v) => ScriptValue::Vec2(v.0.to_array()),
                Err(_) => return Err(wrong()),
            },
            _ => return Err(wrong()),
        },
        FieldKind::Vec3 => match value {
            Value::Vector(v) => ScriptValue::Vec3([v.x(), v.y(), v.z()]),
            _ => return Err(wrong()),
        },
        FieldKind::Color => match value {
            Value::Vector(v) => ScriptValue::Color([v.x(), v.y(), v.z()]),
            Value::UserData(data) => match data.borrow::<LuaColor>() {
                Ok(c) => ScriptValue::Color(c.0),
                Err(_) => return Err(wrong()),
            },
            _ => return Err(wrong()),
        },
        FieldKind::Quat => match value {
            Value::UserData(data) => match data.borrow::<LuaTransform>() {
                Ok(c) => ScriptValue::Quat(c.rotation.to_array()),
                Err(_) => return Err(wrong()),
            },
            _ => return Err(wrong()),
        },
        FieldKind::Entity => match value {
            Value::Nil => ScriptValue::Entity(Entity::NULL.to_bits()),
            _ => ScriptValue::Entity(entity_of(value).ok_or_else(wrong)?.to_bits()),
        },
        FieldKind::Raw { .. } => {
            return Err(format!("{} is not settable from a script", field.name));
        }
    })
}

pub(crate) fn lua_value(lua: &Lua, field: &FieldInfo, value: ScriptValue) -> mlua::Result<Value> {
    Ok(match value {
        ScriptValue::Number(n) => Value::Number(n),
        ScriptValue::Bool(b) => Value::Boolean(b),
        ScriptValue::Vec2(v) => LuaVec2(Vec2::from_array(v)).into_lua(lua)?,
        ScriptValue::Vec3(v) => Value::Vector(mlua::Vector::new(v[0], v[1], v[2])),
        ScriptValue::Color(c) => LuaColor(c).into_lua(lua)?,
        ScriptValue::Quat(q) => LuaTransform {
            position: Vec3::ZERO,
            rotation: Quat::from_array(q),
            ..LuaTransform::IDENTITY
        }
        .into_lua(lua)?,
        ScriptValue::Enum(index) => match field.variants.get(index as usize) {
            Some(name) => Value::String(lua.create_string(name)?),
            None => Value::Number(f64::from(index)),
        },
        ScriptValue::Entity(bits) => {
            let entity = Entity::from_bits(bits);
            if entity.is_null() {
                Value::Nil
            } else {
                entity_value(entity)
            }
        }
    })
}

pub(crate) fn pack_table(
    info: &ComponentInfo,
    values: &Table,
    bytes: &mut [u8],
) -> mlua::Result<()> {
    for pair in values.pairs::<Value, Value>() {
        let (key, value) = pair?;
        let Value::String(key) = &key else {
            return Err(mlua::Error::runtime(format!(
                "{}'s values are named by its fields ({}), and one is keyed by a {}",
                info.name,
                field_names(info),
                lua_type_name(&key)
            )));
        };
        let key = key.to_str()?;
        let Some(index) = info.field_index(&key) else {
            return Err(mlua::Error::runtime(format!(
                "{} has no field {:?}; its fields are {}",
                info.name,
                &*key,
                field_names(info)
            )));
        };
        let field = &info.fields[index];
        let value = script_value(field, &value)
            .map_err(|e| mlua::Error::runtime(format!("{}.{e}", info.name)))?;
        let size = field.kind.size();
        encode(
            field.kind,
            value,
            &mut bytes[field.offset..field.offset + size],
        )
        .map_err(|e| mlua::Error::runtime(format!("{}.{} takes {e}", info.name, field.name)))?;
    }
    Ok(())
}

pub(crate) fn field_names(info: &ComponentInfo) -> String {
    if info.fields.is_empty() {
        "none (it is a tag)".to_owned()
    } else {
        info.fields
            .iter()
            .map(|f| f.name.as_str())
            .collect::<Vec<_>>()
            .join(", ")
    }
}

pub(crate) struct ComponentPlan {
    pub(crate) info: ComponentInfo,
    pub(crate) keys: Vec<mlua::String>,
}

/// The plans of one Astra state, by component (checked against the schema hash: a
/// state can outlive the world its components were registered in).
#[derive(Default)]
struct ComponentPlans(rustc_hash::FxHashMap<ComponentId, std::rc::Rc<ComponentPlan>>);

// SAFETY: app data lives in its Astra state, which one thread uses at a time; the `Rc`s
// handed out live for one call on that thread, so the counts are never shared.
unsafe impl Send for ComponentPlans {}

pub(crate) enum PlanLookup {
    Cached(std::rc::Rc<ComponentPlan>),
    Missing(Box<ComponentInfo>),
}

pub(crate) fn cached_plan(lua: &Lua, info: &ComponentInfo) -> PlanLookup {
    if let Some(plans) = lua.app_data_ref::<ComponentPlans>()
        && let Some(plan) = plans.0.get(&info.id)
        && plan.info.schema_hash == info.schema_hash
        && plan.info.fields.len() == info.fields.len()
    {
        return PlanLookup::Cached(plan.clone());
    }
    PlanLookup::Missing(Box::new(info.clone()))
}

pub(crate) fn plan_of(lua: &Lua, lookup: PlanLookup) -> mlua::Result<std::rc::Rc<ComponentPlan>> {
    let info = match lookup {
        PlanLookup::Cached(plan) => return Ok(plan),
        PlanLookup::Missing(info) => *info,
    };
    let keys = info
        .fields
        .iter()
        .map(|field| lua.create_string(&field.name))
        .collect::<mlua::Result<Vec<_>>>()?;
    let plan = std::rc::Rc::new(ComponentPlan { info, keys });
    if lua.app_data_ref::<ComponentPlans>().is_none() {
        lua.set_app_data(ComponentPlans::default());
    }
    if let Some(mut plans) = lua.app_data_mut::<ComponentPlans>() {
        plans.0.insert(plan.info.id, plan.clone());
    }
    Ok(plan)
}

pub(crate) fn unpack_plan(lua: &Lua, plan: &ComponentPlan, bytes: &[u8]) -> mlua::Result<Table> {
    let table = lua.create_table_with_capacity(0, plan.info.fields.len())?;
    for (field, key) in plan.info.fields.iter().zip(&plan.keys) {
        let size = field.kind.size();
        let value = decode(field.kind, &bytes[field.offset..field.offset + size]);
        table.raw_set(key, lua_value(lua, field, value)?)?;
    }
    Ok(table)
}

pub(crate) fn pack_plan(
    plan: &ComponentPlan,
    values: &Table,
    bytes: &mut [u8],
) -> mlua::Result<u64> {
    let info = &plan.info;
    let mut given = 0u64;
    for pair in values.pairs::<Value, Value>() {
        let (key, value) = pair?;
        let Value::String(key) = &key else {
            return Err(mlua::Error::runtime(format!(
                "{}'s values are named by its fields ({}), and one is keyed by a {}",
                info.name,
                field_names(info),
                lua_type_name(&key)
            )));
        };
        let name = key.as_bytes();
        let Some(index) = info
            .fields
            .iter()
            .position(|f| f.name.as_bytes() == &name[..])
        else {
            let key = key.to_str()?;
            return Err(mlua::Error::runtime(format!(
                "{} has no field {:?}; its fields are {}",
                info.name,
                &*key,
                field_names(info)
            )));
        };
        let field = &info.fields[index];
        let value = script_value(field, &value)
            .map_err(|e| mlua::Error::runtime(format!("{}.{e}", info.name)))?;
        let size = field.kind.size();
        encode(
            field.kind,
            value,
            &mut bytes[field.offset..field.offset + size],
        )
        .map_err(|e| mlua::Error::runtime(format!("{}.{} takes {e}", info.name, field.name)))?;
        given |= 1 << index;
    }
    Ok(given)
}
