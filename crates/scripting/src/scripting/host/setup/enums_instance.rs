use mlua::{Lua, Value, Variadic};

use crate::phase;
use crate::scripting::constraints::base::install_constraint_enums;
use crate::scripting::context::Ctx;
use crate::scripting::gui_instances::fields_ui::install_ui_component_enums;
use crate::scripting::instances::tree::{instance_value, parent_id};
use crate::scripting::values::identity::LuaEnumItem;
use crate::scripting::values::misc::register_misc_value_types;
use crate::{api, enums};

pub(super) fn install_enums_and_instance(
    lua: &Lua,
    globals: &mlua::Table,
    ctx: &Ctx,
) -> mlua::Result<()> {
    globals.set("Enum", enum_root(lua)?)?;
    register_misc_value_types(lua, globals)?;
    install_instance(lua, globals, ctx)
}

struct EnumRoot(mlua::Table);

pub(crate) fn enum_root(lua: &Lua) -> mlua::Result<mlua::Table> {
    if let Some(root) = lua.app_data_ref::<EnumRoot>() {
        return Ok(root.0.clone());
    }
    let root = build_enum_root(lua)?;
    lua.set_app_data(EnumRoot(root.clone()));
    Ok(root)
}

pub(crate) fn enum_type_table(lua: &Lua, enum_type: &str) -> mlua::Result<Option<mlua::Table>> {
    enum_root(lua)?.raw_get(enum_type)
}

fn build_enum_root(lua: &Lua) -> mlua::Result<mlua::Table> {
    let enum_root = lua.create_table()?;
    let enum_tables = lua.create_table()?;
    let mut enum_index = 1;
    for (enum_type, items) in enums::CORE_ENUMS.iter().copied() {
        let table = lua.create_table()?;
        for (name, value) in items {
            table.set(
                *name,
                LuaEnumItem {
                    enum_type,
                    name,
                    value: *value,
                },
            )?;
        }
        let enum_items: Vec<LuaEnumItem> = items
            .iter()
            .map(|(name, value)| LuaEnumItem {
                enum_type,
                name,
                value: *value,
            })
            .collect();
        let by_value = enum_items.clone();
        let by_name = enum_items.clone();
        table.set(
            "GetEnumItems",
            lua.create_function(move |lua, _: Variadic<Value>| {
                let result = lua.create_table()?;
                for item in &enum_items {
                    result.push(item.clone())?;
                }
                Ok(result)
            })?,
        )?;
        table.set(
            "FromValue",
            lua.create_function(move |_, (_, value): (Value, f64)| {
                Ok(by_value
                    .iter()
                    .find(|item| f64::from(item.value) == value)
                    .cloned())
            })?,
        )?;
        table.set(
            "FromName",
            lua.create_function(move |_, (_, name): (Value, String)| {
                Ok(by_name.iter().find(|item| item.name == name).cloned())
            })?,
        )?;
        let metatable = lua.create_table()?;
        metatable.set(
            "__tostring",
            lua.create_function(move |_, _: Value| Ok(enum_type))?,
        )?;
        table.try_set_metatable(Some(metatable))?;
        enum_tables.set(enum_index, table.clone())?;
        enum_index += 1;
        enum_root.set(enum_type, table)?;
    }
    install_constraint_enums(lua, &enum_root, &enum_tables, &mut enum_index)?;
    install_ui_component_enums(lua, &enum_root, &enum_tables, &mut enum_index)?;
    for pair in enum_root.clone().pairs::<Value, Value>() {
        if let (_, Value::Table(table)) = pair? {
            table.set_readonly(true);
        }
    }
    enum_root.set(
        "GetEnums",
        lua.create_function(move |_, _: Variadic<Value>| Ok(enum_tables.clone()))?,
    )?;
    enum_root.set_readonly(true);
    Ok(enum_root)
}

fn install_instance(lua: &Lua, globals: &mlua::Table, ctx: &Ctx) -> mlua::Result<()> {
    let instance = lua.create_table()?;
    let instance_ctx = ctx.clone();
    instance.set(
        "new",
        lua.create_function(move |lua, (class, parent): (String, Option<Value>)| {
            if phase::in_parallel() {
                return Err(mlua::Error::runtime(format!(
                    "Instance.new('{class}') cannot run in the parallel phase: making an \
                             instance writes the DataModel, which the phase holds frozen. Build \
                             what you need in serial and hand it to the parallel code, or call \
                             task.synchronize() first."
                )));
            }
            let class_id = instance_ctx
                .world
                .borrow()
                .data_model
                .reflection
                .class(&class)
                .filter(|descriptor| descriptor.creatable)
                .map(|descriptor| descriptor.id)
                .ok_or_else(|| {
                    mlua::Error::runtime(format!("Instance.new: class '{class}' is not creatable"))
                })?;
            let capability = api::class_by_id(class_id).capability;
            let identity = instance_ctx.identity();
            if !identity.holds(capability) {
                return Err(mlua::Error::runtime(format!(
                    "Instance.new: '{class}' needs the {} capability, which {} code \
                             does not hold",
                    capability.name(),
                    identity.execution().name(),
                )));
            }
            if let Some(Value::Table(table)) = parent {
                return crate::scripting::objects::spec::construct(
                    lua,
                    &instance_ctx,
                    &format!("Instance.new(\"{class}\")"),
                    crate::scripting::objects::spec::Base::Class(class_id),
                    table,
                );
            }
            let parent = match parent.filter(|value| !value.is_nil()) {
                Some(parent) => Some(parent_id(&instance_ctx, &parent)?),
                None => None,
            };
            let mut world = instance_ctx.world.borrow_mut();
            let checkpoint = world.instances().checkpoint();
            let id = world.create_instance(class_id).ok_or_else(|| {
                mlua::Error::runtime(format!("Instance.new: unsupported class '{class}'"))
            })?;
            if let Some(parent) = parent
                && let Err(refusal) = world.try_set_instance_parent(id, parent)
            {
                world.instances_mut().roll_back(checkpoint);
                return Err(mlua::Error::runtime(format!(
                    "cannot set Parent: {}",
                    refusal.reason()
                )));
            }
            drop(world);
            instance_value(lua, &instance_ctx, id)
        })?,
    )?;
    globals.set("Instance", instance)?;
    crate::scripting::objects::builtin::install_globals(lua, ctx)?;
    crate::scripting::characters::modes::install(lua)?;
    crate::scripting::camera_behaviours::install(lua)?;

    Ok(())
}
