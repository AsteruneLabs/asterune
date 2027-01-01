use mlua::{Function, Table, UserDataMethods};

use super::LuaServiceObject;
use crate::instance::ClassId;
use crate::world::engine_ui::MenuEntry;

const CALLBACKS: &str = "asterune_menu_callbacks";

fn callbacks(lua: &mlua::Lua) -> mlua::Result<Table> {
    match lua.named_registry_value::<Option<Table>>(CALLBACKS)? {
        Some(table) => Ok(table),
        None => {
            let table = lua.create_table()?;
            lua.set_named_registry_value(CALLBACKS, &table)?;
            Ok(table)
        }
    }
}

pub(crate) fn run_pressed_menu_entries(lua: &mlua::Lua, ctx: &crate::scripting::context::Ctx) {
    let pressed = ctx.world.borrow_mut().take_pressed_menu_entries();
    if pressed.is_empty() {
        return;
    }
    let Ok(table) = callbacks(lua) else { return };
    for id in pressed {
        if let Ok(Some(callback)) = table.get::<Option<Function>>(id.as_str())
            && let Err(error) = callback.call::<()>(())
        {
            ctx.push_error_log(format!("menu entry {id}: {error}"));
        }
    }
}

pub(super) fn add_engine_ui_methods<M: UserDataMethods<LuaServiceObject>>(methods: &mut M) {
    methods.add_method("AddMenuEntry", |lua, this, spec: Table| {
        this.only(ClassId::UI, "AddMenuEntry")?;
        let id: String = spec
            .get::<Option<String>>("Id")?
            .filter(|id| !id.is_empty())
            .ok_or_else(|| mlua::Error::runtime("AddMenuEntry needs an Id"))?;
        let text: String = spec
            .get::<Option<String>>("Text")?
            .unwrap_or_else(|| id.clone());
        let order: f64 = spec.get::<Option<f64>>("Order")?.unwrap_or(0.0);
        let activated: Option<Function> = spec.get("Activated")?;
        let owner =
            crate::scripting::packages::calling_owner(lua).filter(|owner| owner.contains(':'));
        callbacks(lua)?.set(id.as_str(), activated)?;
        this.ctx.world.borrow_mut().add_menu_entry(MenuEntry {
            id,
            text,
            order,
            owner,
        });
        Ok(())
    });
    methods.add_method("RemoveMenuEntry", |lua, this, id: String| {
        this.only(ClassId::UI, "RemoveMenuEntry")?;
        callbacks(lua)?.set(id.as_str(), mlua::Value::Nil)?;
        Ok(this.ctx.world.borrow_mut().remove_menu_entry(&id))
    });
    methods.add_method("GetMenuEntries", |lua, this, ()| {
        this.only(ClassId::UI, "GetMenuEntries")?;
        let entries = this.ctx.world.borrow_mut().menu_entries();
        let out = lua.create_table()?;
        for entry in entries {
            let row = lua.create_table()?;
            row.set("Id", entry.id)?;
            row.set("Text", entry.text)?;
            row.set("Order", entry.order)?;
            out.push(row)?;
        }
        Ok(out)
    });
    methods.add_method("SetLoadingScreen", |_, this, scene: Option<String>| {
        this.only(ClassId::UI, "SetLoadingScreen")?;
        this.ctx
            .world
            .borrow_mut()
            .set_loading_screen(scene.filter(|scene| !scene.is_empty()));
        Ok(())
    });
    methods.add_method("GetLoadingScreen", |_, this, ()| {
        this.only(ClassId::UI, "GetLoadingScreen")?;
        Ok(this.ctx.world.borrow().loading_screen().map(str::to_owned))
    });
    methods.add_method("Notify", |lua, this, spec: Table| {
        this.only(ClassId::UI, "Notify")?;
        let message: String = spec
            .get::<Option<String>>("Message")?
            .ok_or_else(|| mlua::Error::runtime("Notify needs a Message"))?;
        let severity = spec
            .get::<Option<String>>("Severity")?
            .unwrap_or_else(|| "info".into());
        if !["info", "success", "warning", "error"].contains(&severity.as_str()) {
            return Err(mlua::Error::runtime(format!(
                "Notify's Severity is info, success, warning or error, not {severity}"
            )));
        }
        let category = crate::scripting::packages::calling_owner(lua)
            .map(|owner| owner.split(':').next().unwrap_or_default().to_owned())
            .unwrap_or_else(|| "game".into());
        this.ctx.world.borrow_mut().notify(crate::world::Notice {
            category,
            severity,
            title: spec.get::<Option<String>>("Title")?,
            message,
            duration: spec.get::<Option<f32>>("Duration")?,
        });
        Ok(())
    });
    methods.add_method("PressMenuEntry", |_, this, id: String| {
        this.only(ClassId::UI, "PressMenuEntry")?;
        this.ctx.world.borrow_mut().press_menu_entry(&id);
        Ok(())
    });
}
