use std::collections::{BTreeMap, BTreeSet};

use anyhow::Result;
use mlua::{Lua, Value};

use crate::WorldRef;
use crate::scripting::context::ScriptIdentity;
use crate::scripting::host::runtime::loading::reachable_globals;
use crate::scripting::host::setup::{ScriptHost, lua_err};
use crate::scripting::services::game::LuaGame;
use crate::scripting::values::identity::LuaEnumItem;
use crate::world::World;

#[derive(Clone, Debug, Default)]
pub struct VmGlobal {
    pub lua_type: String,
    pub fields: BTreeSet<String>,
    pub server: bool,
    pub client: bool,
}

#[derive(Debug, Default)]
pub struct VmSurface {
    pub globals: BTreeMap<String, VmGlobal>,
    pub enums: BTreeMap<String, Vec<(String, u32)>>,
    pub services: BTreeSet<String>,
}

pub fn walk() -> Result<VmSurface> {
    let baseline = baseline_globals()?;
    let mut surface = VmSurface::default();

    for identity in [ScriptIdentity::Server, ScriptIdentity::Client] {
        let world: WorldRef = WorldRef::new(World::new());
        let host = match identity {
            ScriptIdentity::Server => ScriptHost::new(world, "ApiDump")?,
            ScriptIdentity::Client
            | ScriptIdentity::EngineInternal
            | ScriptIdentity::GameCore
            | ScriptIdentity::Studio
            | ScriptIdentity::Plugin => ScriptHost::new_client(world, "ApiDump")?,
        };
        let lua = &host.lua;

        for (name, value) in reachable_globals(lua)? {
            if baseline.contains(&name) || ENGINE_GLOBALS.contains(&name.as_str()) {
                continue;
            }
            let entry = surface.globals.entry(name).or_default();
            entry.lua_type = value.type_name().to_owned();
            if let Value::Table(table) = &value {
                for (field, _) in string_keyed(table)? {
                    entry.fields.insert(field);
                }
            }
            match identity {
                ScriptIdentity::Server => entry.server = true,
                ScriptIdentity::Client
                | ScriptIdentity::EngineInternal
                | ScriptIdentity::GameCore
                | ScriptIdentity::Studio
                | ScriptIdentity::Plugin => entry.client = true,
            }
        }

        if matches!(identity, ScriptIdentity::Server) {
            surface.enums = walk_enums(lua)?;
            surface.services = walk_services(lua)?;
        }
    }

    Ok(surface)
}

const ENGINE_GLOBALS: &[&str] = &["AstDev", "AstConsole"];

fn baseline_globals() -> Result<BTreeSet<String>> {
    let lua = Lua::new();
    Ok(reachable_globals(&lua)?
        .into_iter()
        .map(|(name, _)| name)
        .collect())
}

fn string_keyed(table: &mlua::Table) -> Result<Vec<(String, Value)>> {
    let mut out = Vec::new();
    for pair in table.pairs::<Value, Value>() {
        let (key, value) = pair.map_err(lua_err)?;
        if let Value::String(name) = key {
            out.push((name.to_str().map_err(lua_err)?.to_owned(), value));
        }
    }
    out.sort_by(|a, b| a.0.cmp(&b.0));
    Ok(out)
}

fn walk_enums(lua: &Lua) -> Result<BTreeMap<String, Vec<(String, u32)>>> {
    let mut enums = BTreeMap::new();
    let Ok(Value::Table(root)) = lua.globals().get::<Value>("Enum") else {
        return Ok(enums);
    };

    for (type_name, value) in string_keyed(&root)? {
        let Value::Table(enum_table) = value else {
            continue;
        };
        let Ok(getter) = enum_table.get::<mlua::Function>("GetEnumItems") else {
            continue;
        };
        let items: mlua::Table = getter.call(enum_table.clone()).map_err(lua_err)?;
        let mut collected = Vec::new();
        for item in items.sequence_values::<Value>() {
            if let Ok(Value::UserData(data)) = item
                && let Ok(item) = data.borrow::<LuaEnumItem>()
            {
                collected.push((item.name.to_owned(), item.value));
            }
        }
        enums.insert(type_name, collected);
    }

    Ok(enums)
}

fn walk_services(lua: &Lua) -> Result<BTreeSet<String>> {
    let mut services = BTreeSet::new();
    let Ok(Value::UserData(game)) = lua.globals().get::<Value>("game") else {
        return Ok(services);
    };
    let Ok(game) = game.borrow::<LuaGame>() else {
        return Ok(services);
    };
    for name in game.services.borrow().keys() {
        services.insert(name.clone());
    }
    Ok(services)
}
