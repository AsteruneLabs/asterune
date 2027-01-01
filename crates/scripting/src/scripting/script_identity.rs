use mlua::{Function, IntoLua, Lua, Table, Thread};

use crate::scripting::context::{ScriptIdentity, active_identity};

struct IdentityTags(Table);

fn identity_tag_value(identity: ScriptIdentity) -> u8 {
    match identity {
        ScriptIdentity::Server => 1,
        ScriptIdentity::Client => 2,
        ScriptIdentity::EngineInternal => 3,
        ScriptIdentity::Studio => 4,
        ScriptIdentity::GameCore => 5,
        ScriptIdentity::Plugin => 6,
    }
}

fn identity_from_tag(tag: u8) -> Option<ScriptIdentity> {
    match tag {
        1 => Some(ScriptIdentity::Server),
        2 => Some(ScriptIdentity::Client),
        3 => Some(ScriptIdentity::EngineInternal),
        4 => Some(ScriptIdentity::Studio),
        5 => Some(ScriptIdentity::GameCore),
        6 => Some(ScriptIdentity::Plugin),
        _ => None,
    }
}

pub(super) fn install_identity_tags(lua: &Lua) -> mlua::Result<()> {
    let tags = lua.create_table()?;
    let meta = lua.create_table()?;
    meta.set("__mode", "k")?;
    tags.try_set_metatable(Some(meta))?;
    lua.set_app_data(IdentityTags(tags));
    let runs = lua.create_table()?;
    let meta = lua.create_table()?;
    meta.set("__mode", "k")?;
    runs.try_set_metatable(Some(meta))?;
    lua.set_app_data(RunTags(runs));
    Ok(())
}

struct RunTags(Table);

pub(crate) fn tag_run(lua: &Lua, value: impl IntoLua, run: Option<u64>) {
    let (Some(run), Some(tags)) = (run, lua.app_data_ref::<RunTags>()) else {
        return;
    };
    let _ = tags.0.raw_set(value, run as f64);
}

pub(crate) fn tagged_run(lua: &Lua, value: impl IntoLua) -> Option<u64> {
    let tags = lua.app_data_ref::<RunTags>()?;
    tags.0
        .raw_get::<Option<f64>>(value)
        .ok()
        .flatten()
        .map(|run| run as u64)
}

pub(crate) fn function_run(lua: &Lua, function: &Function) -> Option<u64> {
    tagged_run(lua, function.clone()).or_else(|| tagged_run(lua, function.environment()?))
}

pub(crate) fn current_run(lua: &Lua) -> Option<u64> {
    tagged_run(lua, lua.current_thread())
}

pub(crate) fn tag_identity(lua: &Lua, value: impl IntoLua, identity: Option<ScriptIdentity>) {
    let (Some(identity), Some(tags)) = (identity, lua.app_data_ref::<IdentityTags>()) else {
        return;
    };
    let _ = tags.0.raw_set(value, identity_tag_value(identity));
}

pub(super) fn tagged_identity(lua: &Lua, value: impl IntoLua) -> Option<ScriptIdentity> {
    let tags = lua.app_data_ref::<IdentityTags>()?;
    tags.0
        .raw_get::<Option<u8>>(value)
        .ok()
        .flatten()
        .and_then(identity_from_tag)
}

pub(super) fn current_identity(lua: &Lua) -> Option<ScriptIdentity> {
    tagged_identity(lua, lua.current_thread()).or_else(active_identity)
}

pub(super) fn inherit_identity(lua: &Lua, thread: &Thread, callback: &Function) {
    let identity = tagged_identity(lua, callback.clone()).or_else(|| current_identity(lua));
    tag_identity(lua, thread.clone(), identity);
    let run = function_run(lua, callback).or_else(|| current_run(lua));
    tag_run(lua, thread.clone(), run);
}
