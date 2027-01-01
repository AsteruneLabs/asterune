use mlua::{Lua, UserDataFields, UserDataMethods, Value};

use crate::instance::ClassId;
use crate::scripting::host::setup::ScriptHost;
use crate::scripting::instances::tree::{fire_hub, instance_hub};
use crate::scripting::services::object::LuaServiceObject;
use crate::scripting::signals::LuaSignal;

pub trait HistoryBackend: Send {
    fn can_undo(&self) -> bool;
    fn can_redo(&self) -> bool;
    fn undo_label(&self) -> Option<String>;
    fn redo_label(&self) -> Option<String>;
    fn undo(&mut self) -> std::result::Result<Option<String>, String>;
    fn redo(&mut self) -> std::result::Result<Option<String>, String>;
}

fn history_guard(this: &LuaServiceObject, member: &str) -> mlua::Result<()> {
    this.only(ClassId::History, member)?;
    Ok(())
}

pub(super) fn add_history_service_fields<F: UserDataFields<LuaServiceObject>>(fields: &mut F) {
    fields.add_field_method_get("CanUndo", |_, this| {
        history_guard(this, "CanUndo")?;
        Ok(this
            .ctx
            .history
            .borrow()
            .as_ref()
            .is_some_and(|backend| backend.can_undo()))
    });
    fields.add_field_method_get("CanRedo", |_, this| {
        history_guard(this, "CanRedo")?;
        Ok(this
            .ctx
            .history
            .borrow()
            .as_ref()
            .is_some_and(|backend| backend.can_redo()))
    });
    fields.add_field_method_get("UndoLabel", |_, this| {
        history_guard(this, "UndoLabel")?;
        Ok(this
            .ctx
            .history
            .borrow()
            .as_ref()
            .and_then(|backend| backend.undo_label()))
    });
    fields.add_field_method_get("RedoLabel", |_, this| {
        history_guard(this, "RedoLabel")?;
        Ok(this
            .ctx
            .history
            .borrow()
            .as_ref()
            .and_then(|backend| backend.redo_label()))
    });
    for name in ["Undone", "Redone"] {
        fields.add_field_method_get(name, move |_, this| {
            history_guard(this, name)?;
            let id = this.id;
            Ok(LuaSignal {
                hub: instance_hub(&this.ctx, id, name),
            })
        });
    }
}

fn walk_history(lua: &Lua, this: &LuaServiceObject, undo: bool) -> mlua::Result<bool> {
    let id = this.id;
    let walked = {
        let mut history = this.ctx.history.borrow_mut();
        let Some(backend) = history.as_mut() else {
            return Ok(false);
        };
        if undo { backend.undo() } else { backend.redo() }
    }
    .map_err(mlua::Error::RuntimeError)?;
    let Some(label) = walked else {
        return Ok(false);
    };
    let signal = if undo { "Undone" } else { "Redone" };
    if let Some(hub) = this
        .ctx
        .instance_events
        .borrow()
        .get(&(id, signal))
        .cloned()
    {
        let label = Value::String(lua.create_string(&label)?);
        this.ctx
            .queue_parallel_listeners(&hub, std::slice::from_ref(&label));
        fire_hub(lua, &this.ctx, &hub, &[label]);
    }
    Ok(true)
}

pub(super) fn add_history_service_methods<M: UserDataMethods<LuaServiceObject>>(methods: &mut M) {
    methods.add_method("Undo", |lua, this, ()| {
        history_guard(this, "Undo")?;
        walk_history(lua, this, true)
    });
    methods.add_method("Redo", |lua, this, ()| {
        history_guard(this, "Redo")?;
        walk_history(lua, this, false)
    });
}

impl ScriptHost {
    pub fn set_history_backend(&self, backend: Option<Box<dyn HistoryBackend>>) {
        *self.ctx.history.borrow_mut() = backend;
    }
}
