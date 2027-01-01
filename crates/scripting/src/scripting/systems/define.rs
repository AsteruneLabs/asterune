use mlua::{Function, Lua, MultiValue, Table, UserData, UserDataFields, UserDataMethods, Value};

use super::runtime::{SystemEntry, Target};
use crate::instance::InstanceId;
use crate::scripting::components::values::lua_type_name;
use crate::scripting::context::Ctx;
use crate::scripting::instances::tree::{InstanceRef, instance_ref};
use crate::scripting::parallel::groups::require_parallel_group;
use crate::scripting::signals::VmFunction;
use crate::system_phase::SystemPhase;

const OPTIONS: [&str; 6] = ["phase", "after", "before", "sets", "parallel", "interval"];

#[derive(Clone)]
pub(crate) struct LuaSystemDefinition {
    pub(crate) phase: SystemPhase,
    pub(crate) phase_given: bool,
    pub(crate) after: Vec<Target>,
    pub(crate) before: Vec<Target>,
    pub(crate) sets: Vec<String>,
    pub(crate) interval: f64,
    pub(crate) run: Function,
}

impl UserData for LuaSystemDefinition {
    fn add_fields<F: UserDataFields<Self>>(fields: &mut F) {
        fields.add_meta_field("__type", "SystemDefinition");
    }

    fn add_methods<M: UserDataMethods<Self>>(methods: &mut M) {
        methods.add_meta_method(mlua::MetaMethod::ToString, |_, this, ()| {
            Ok(format!("SystemDefinition ({})", this.phase.name()))
        });
    }
}

fn targets(option: &str, value: Value) -> mlua::Result<Vec<Target>> {
    let Value::Table(list) = value else {
        return Err(mlua::Error::runtime(format!(
            "{option} is a list: {option} = {{ script.Parent.Damage, \"Combat\" }}, got a {}",
            lua_type_name(&value)
        )));
    };
    let mut targets = Vec::new();
    for entry in list.sequence_values::<Value>() {
        let entry = entry?;
        match &entry {
            Value::String(name) => targets.push(Target::Set(name.to_str()?.to_string())),
            _ => match instance_ref(&entry) {
                InstanceRef::Id(id) => targets.push(Target::System(id)),
                _ => {
                    return Err(mlua::Error::runtime(format!(
                        "{option} lists a {}: list System instances (script.Parent.Damage) or \
                         set names (\"Combat\")",
                        lua_type_name(&entry)
                    )));
                }
            },
        }
    }
    Ok(targets)
}

fn define(options: Value, run: Value) -> mlua::Result<LuaSystemDefinition> {
    let Value::Table(options) = options else {
        return Err(mlua::Error::runtime(format!(
            "System.define expects an options table first, then the function to run: \
             System.define({{ phase = \"Update\" }}, function(dt) ... end). It got a {}",
            lua_type_name(&options)
        )));
    };
    let Value::Function(run) = run else {
        return Err(mlua::Error::runtime(format!(
            "System.define expects the function to run as its second argument: \
             System.define({{ ... }}, function(dt) ... end). It got a {}",
            lua_type_name(&run)
        )));
    };
    let mut definition = LuaSystemDefinition {
        phase: SystemPhase::Update,
        phase_given: false,
        after: Vec::new(),
        before: Vec::new(),
        sets: Vec::new(),
        interval: 0.0,
        run,
    };
    let mut parallel = false;
    for pair in options.pairs::<Value, Value>() {
        let (key, value) = pair?;
        let Value::String(key) = &key else {
            return Err(mlua::Error::runtime(format!(
                "System.define's options are named ({}), and one is keyed by a {}",
                OPTIONS.join(", "),
                lua_type_name(&key)
            )));
        };
        let key = key.to_str()?.to_string();
        match key.as_str() {
            "phase" => {
                let name = match &value {
                    Value::String(name) => name.to_str()?.to_string(),
                    other => lua_type_name(other),
                };
                definition.phase = SystemPhase::from_option(&name).ok_or_else(|| {
                    mlua::Error::runtime(format!(
                        "phase must be \"BeforeAnimation\", \"BeforeSimulation\", \"Update\", \
                         \"Render\", \"PhysicsStep\" or \"AfterPhysicsStep\", and \
                         {name:?} is none of them. Heartbeat is Update and Stepped is \
                         BeforeSimulation"
                    ))
                })?;
                definition.phase_given = true;
            }
            "after" => definition.after = targets("after", value)?,
            "before" => definition.before = targets("before", value)?,
            "sets" => {
                let Value::Table(list) = value else {
                    return Err(mlua::Error::runtime(format!(
                        "sets is a list of names: sets = {{ \"Combat\" }}, got a {}",
                        lua_type_name(&value)
                    )));
                };
                for entry in list.sequence_values::<Value>() {
                    match entry? {
                        Value::String(name) => definition.sets.push(name.to_str()?.to_string()),
                        other => {
                            return Err(mlua::Error::runtime(format!(
                                "sets lists a {}: a set is named by a string, sets = {{ \"Combat\" }}",
                                lua_type_name(&other)
                            )));
                        }
                    }
                }
            }
            "parallel" => match value {
                Value::Boolean(value) => parallel = value,
                other => {
                    return Err(mlua::Error::runtime(format!(
                        "parallel is true or false, got a {}",
                        lua_type_name(&other)
                    )));
                }
            },
            "interval" => {
                let seconds = match value {
                    Value::Integer(value) => f64::from(value),
                    Value::Number(value) => value,
                    other => {
                        return Err(mlua::Error::runtime(format!(
                            "interval is the number of seconds between runs, got a {}",
                            lua_type_name(&other)
                        )));
                    }
                };
                if !seconds.is_finite() || seconds < 0.0 {
                    return Err(mlua::Error::runtime(format!(
                        "interval is the number of seconds between runs, and {seconds} is not \
                         one: use 0 to run every frame, or more"
                    )));
                }
                definition.interval = seconds;
            }
            other => {
                return Err(mlua::Error::runtime(format!(
                    "System.define has no option {other:?}. Its options are {}",
                    OPTIONS.join(", ")
                )));
            }
        }
    }
    if parallel {
        if definition.phase_given {
            return Err(mlua::Error::runtime(
                "a parallel System runs at the parallel barrier, after BeforeSimulation and before \
                 physics, so it takes no phase: leave phase out, or set parallel = false",
            ));
        }
        definition.phase = SystemPhase::Parallel;
    }
    Ok(definition)
}

pub(crate) fn install_system_global(lua: &Lua, globals: &Table) -> mlua::Result<()> {
    let system = lua.create_table()?;
    system.set(
        "define",
        lua.create_function(|_, (options, run): (Value, Value)| define(options, run))?,
    )?;
    system.set_readonly(true);
    globals.set("System", system)
}

pub(crate) fn starter(lua: &Lua) -> mlua::Result<Function> {
    const KEY: &str = "asterune_system_starter";
    if let Ok(existing) = lua.named_registry_value::<Function>(KEY) {
        return Ok(existing);
    }
    let starter = lua
        .load("local chunk, register = ...\nreturn register(chunk())")
        .set_name("=System")
        .into_function()?;
    lua.set_named_registry_value(KEY, &starter)?;
    Ok(starter)
}

pub(crate) fn register(
    lua: &Lua,
    ctx: &Ctx,
    id: InstanceId,
    server: bool,
    returned: MultiValue,
) -> mlua::Result<()> {
    let path = {
        let world = ctx.world.borrow();
        world
            .instances()
            .full_name(id)
            .unwrap_or_else(|| "a destroyed System".to_owned())
    };
    let first = returned.into_iter().next().unwrap_or(Value::Nil);
    let definition = match &first {
        Value::UserData(data) => data.borrow::<LuaSystemDefinition>().ok().map(|d| d.clone()),
        _ => None,
    };
    let Some(definition) = definition else {
        return Err(mlua::Error::runtime(format!(
            "a System's source must return System.define(options, run), and {path} returned a {}. \
             End it with: return System.define({{ phase = \"Update\" }}, function(dt) ... end)",
            lua_type_name(&first)
        )));
    };
    if server && definition.phase == SystemPhase::Render {
        return Err(mlua::Error::runtime(format!(
            "{path} asks for phase \"Render\", which runs only on clients, and a System in \
             Server runs on the server. Use Update, or move the System to Client"
        )));
    }
    let group = if definition.phase == SystemPhase::Parallel {
        Some(require_parallel_group(
            lua,
            "A System with parallel = true",
        )?)
    } else {
        ctx.owning_group(id)
    };
    let run = VmFunction::from_caller(lua, definition.run.clone());
    ctx.systems
        .borrow_mut()
        .register(SystemEntry::new(id, run, definition, server, group));
    Ok(())
}
