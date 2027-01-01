use mlua::{Lua, Value};

use crate::api::Capability;
use crate::devtools;
use crate::scripting::api_dump::types::{ApiClass, ApiMemberKind, ApiSurface};
use crate::scripting::context::Ctx;
use crate::scripting::instances::tree::tree_instance_reference;
use crate::scripting::services::json::{json_to_lua, lua_to_json};
use crate::serialize;

const DEV_API_DUMP: &str = include_str!(concat!(
    env!("CARGO_MANIFEST_DIR"),
    "/../game-core/astra-api.json"
));

fn require_core_identity(ctx: &Ctx, member: &str) -> mlua::Result<()> {
    if ctx.identity().holds(Capability::Internal) {
        return Ok(());
    }
    Err(mlua::Error::runtime(format!(
        "AstDev.{member} is the engine's own developer surface; a place script cannot reach it"
    )))
}

fn dev_api() -> mlua::Result<&'static ApiSurface> {
    static SURFACE: std::sync::OnceLock<Result<ApiSurface, String>> = std::sync::OnceLock::new();
    SURFACE
        .get_or_init(|| serde_json::from_str(DEV_API_DUMP).map_err(|error| error.to_string()))
        .as_ref()
        .map_err(|error| {
            mlua::Error::runtime(format!("the embedded API dump is unreadable: {error}"))
        })
}

fn dev_class<'a>(surface: &'a ApiSurface, name: &str) -> Option<&'a ApiClass> {
    surface.classes.iter().find(|class| class.name == name)
}

fn dev_class_chain<'a>(surface: &'a ApiSurface, name: &str) -> Vec<&'a ApiClass> {
    let mut chain = Vec::new();
    let mut current = dev_class(surface, name);
    while let Some(class) = current {
        chain.push(class);
        if chain.len() > surface.classes.len() {
            break;
        }
        current = class
            .superclass
            .as_deref()
            .and_then(|parent| dev_class(surface, parent));
    }
    chain
}

fn dev_value_kind(value_type: Option<&str>) -> (Option<&str>, Option<&str>) {
    let Some(raw) = value_type else {
        return (None, None);
    };
    let raw = raw.strip_suffix('?').unwrap_or(raw);
    if let Some(enum_type) = raw.strip_prefix("Enum.") {
        return (Some("EnumItem"), Some(enum_type));
    }
    match raw {
        "any" | "" => (None, None),
        other => (Some(other), None),
    }
}

fn dev_save_directory() -> std::path::PathBuf {
    asterune_env::DEV_SAVE_DIR
        .os()
        .map(std::path::PathBuf::from)
        .or_else(|| std::env::current_dir().ok())
        .unwrap_or_else(|| std::path::PathBuf::from("."))
}

pub(crate) fn class_members(class: &str) -> Vec<(String, &'static str)> {
    let Ok(surface) = dev_api() else {
        return Vec::new();
    };
    let mut seen = std::collections::HashSet::new();
    let mut members = Vec::new();
    for owner in dev_class_chain(surface, class) {
        for member in &owner.members {
            if !member.scriptable || member.deprecated || !seen.insert(member.name.as_str()) {
                continue;
            }
            let kind = match member.kind {
                ApiMemberKind::Property | ApiMemberKind::Constant => "property",
                ApiMemberKind::Method | ApiMemberKind::Function => "method",
                ApiMemberKind::Event => "event",
                ApiMemberKind::Callback => "callback",
            };
            members.push((member.name.clone(), kind));
        }
    }
    members
}

pub(super) fn install_dev_tools(lua: &Lua, ctx: &Ctx) -> mlua::Result<()> {
    let dev = lua.create_table()?;

    {
        let ctx = ctx.clone();
        dev.set(
            "properties",
            lua.create_function(move |lua, class: String| {
                require_core_identity(&ctx, "properties")?;
                let surface = dev_api()?;
                let result = lua.create_table()?;
                let mut seen: std::collections::HashSet<&str> = std::collections::HashSet::new();
                for owner in dev_class_chain(surface, &class) {
                    for member in &owner.members {
                        if member.kind != ApiMemberKind::Property
                            || member.alias_for.is_some()
                            || !member.scriptable
                            || !seen.insert(member.name.as_str())
                        {
                            continue;
                        }
                        let (kind, enum_type) = dev_value_kind(member.value_type.as_deref());
                        let row = lua.create_table()?;
                        row.set("name", member.name.as_str())?;
                        row.set("owner", owner.name.as_str())?;
                        row.set("readOnly", member.read_only)?;
                        row.set("deprecated", member.deprecated)?;
                        row.set("kind", kind)?;
                        row.set("enum", enum_type)?;
                        row.set("category", member.category.as_deref())?;
                        result.push(row)?;
                    }
                }
                Ok(result)
            })?,
        )?;
    }

    {
        let ctx = ctx.clone();
        dev.set(
            "componentFields",
            lua.create_function(move |lua, kind: String| {
                require_core_identity(&ctx, "componentFields")?;
                let surface = dev_api()?;
                let result = lua.create_table()?;
                let Some(data_type) = surface.data_types.iter().find(|each| each.name == kind)
                else {
                    return Ok(result);
                };
                for member in &data_type.members {
                    if member.kind != ApiMemberKind::Property
                        || member.alias_for.is_some()
                        || !member.scriptable
                    {
                        continue;
                    }
                    let (value_kind, enum_type) = dev_value_kind(member.value_type.as_deref());
                    let row = lua.create_table()?;
                    row.set("name", format!("{kind}.{}", member.name))?;
                    row.set("owner", kind.as_str())?;
                    row.set("readOnly", member.read_only)?;
                    row.set("deprecated", member.deprecated)?;
                    row.set("kind", value_kind)?;
                    row.set("enum", enum_type)?;
                    row.set("category", member.category.as_deref())?;
                    result.push(row)?;
                }
                Ok(result)
            })?,
        )?;
    }

    {
        let ctx = ctx.clone();
        dev.set(
            "classInfo",
            lua.create_function(move |lua, class: String| {
                require_core_identity(&ctx, "classInfo")?;
                let surface = dev_api()?;
                let Some(descriptor) = dev_class(surface, &class) else {
                    return Ok(Value::Nil);
                };
                let row = lua.create_table()?;
                row.set("name", descriptor.name.as_str())?;
                row.set("superclass", descriptor.superclass.as_deref())?;
                row.set("service", descriptor.service)?;
                row.set("creatable", descriptor.creatable)?;
                let chain = lua.create_table()?;
                for ancestor in dev_class_chain(surface, &class) {
                    chain.push(ancestor.name.as_str())?;
                }
                row.set("chain", chain)?;
                Ok(Value::Table(row))
            })?,
        )?;
    }

    {
        let ctx = ctx.clone();
        dev.set(
            "creatableClasses",
            lua.create_function(move |lua, ()| {
                require_core_identity(&ctx, "creatableClasses")?;
                let surface = dev_api()?;
                let mut names: Vec<&str> = surface
                    .classes
                    .iter()
                    .filter(|class| class.creatable && !class.service)
                    .map(|class| class.name.as_str())
                    .collect();
                names.sort_unstable();
                let result = lua.create_table()?;
                for name in names {
                    result.push(name)?;
                }
                Ok(result)
            })?,
        )?;
    }

    {
        let ctx = ctx.clone();
        dev.set(
            "saveInstance",
            lua.create_function(move |_, (target, name): (Value, String)| {
                require_core_identity(&ctx, "saveInstance")?;
                let Some(id) = tree_instance_reference(target)? else {
                    return Err(mlua::Error::runtime(
                        "AstDev.saveInstance expects an Instance",
                    ));
                };
                let bytes = {
                    let world = ctx.world.borrow();
                    serialize::save_astx_subtree(world.instances(), id)
                        .map_err(mlua::Error::runtime)?
                };
                let requested = std::path::Path::new(&name);
                let path = if requested.is_absolute() {
                    requested.to_path_buf()
                } else {
                    dev_save_directory().join(requested)
                };
                if let Some(parent) = path.parent()
                    && !parent.as_os_str().is_empty()
                {
                    asterune_platform::fs::create_dir_all(parent).map_err(|error| {
                        mlua::Error::runtime(format!("cannot create {}: {error}", parent.display()))
                    })?;
                }
                asterune_platform::fs::write(&path, &bytes).map_err(|error| {
                    mlua::Error::runtime(format!("cannot write {}: {error}", path.display()))
                })?;
                Ok((path.display().to_string(), bytes.len()))
            })?,
        )?;
    }

    {
        let ctx = ctx.clone();
        dev.set(
            "saveDirectory",
            lua.create_function(move |_, ()| {
                require_core_identity(&ctx, "saveDirectory")?;
                Ok(dev_save_directory().display().to_string())
            })?,
        )?;
    }

    {
        let ctx = ctx.clone();
        dev.set(
            "devTools",
            lua.create_function(move |lua, since: Option<u64>| {
                require_core_identity(&ctx, "devTools")?;
                let (tools, revision) = devtools::snapshot();
                if since == Some(revision) {
                    return Ok(Value::Nil);
                }
                let mut state = tools.to_json();
                state["revision"] = revision.into();
                state["views"] = devtools::DEBUG_VIEWS
                    .iter()
                    .map(|(id, label)| serde_json::json!({ "id": id, "label": label }))
                    .collect();
                json_to_lua(lua, state)
            })?,
        )?;
    }

    {
        let ctx = ctx.clone();
        dev.set(
            "setDevTools",
            lua.create_function(move |_, patch: Value| {
                require_core_identity(&ctx, "setDevTools")?;
                let patch = lua_to_json(patch, 0)?;
                devtools::apply(&patch).map_err(mlua::Error::runtime)
            })?,
        )?;
    }

    let globals = lua.globals();
    globals.set_readonly(false);
    globals.set("AstDev", dev)?;
    Ok(())
}
