use mlua::{Function, Lua, MetaMethod, UserData, UserDataFields, UserDataMethods, Value};

use crate::instance::InstanceId;
use crate::scripting::context::{ScriptIdentity, VmThread};
use crate::scripting::parallel::groups::{current_group, require_parallel_group, tag_group};
use crate::scripting::script_identity::{current_identity, function_run, tag_identity};
use crate::shared_state::Shared;

#[derive(Clone)]
pub(crate) struct VmFunction {
    lua: mlua::WeakLua,
    pub(super) function: Function,
    pub(super) idle: Shared<Option<IdleThread>>,
    pub(crate) run: Option<u64>,
}

pub(crate) struct IdleThread {
    pub(super) thread: mlua::Thread,
    pub(super) identity: Option<ScriptIdentity>,
    pub(super) identity_from_firer: bool,
    pub(super) group: Option<InstanceId>,
    pub(super) group_from_firer: bool,
}

impl VmFunction {
    pub(super) fn new(lua: &Lua, function: Function) -> Self {
        let run = function_run(lua, &function);
        Self {
            lua: lua.weak(),
            function,
            idle: Shared::new(None),
            run,
        }
    }

    pub(super) fn from_caller(lua: &Lua, function: Function) -> Self {
        tag_identity(lua, function.clone(), current_identity(lua));
        tag_group(lua, function.clone(), current_group(lua));
        Self::new(lua, function)
    }

    pub(super) fn vm(&self) -> Option<Lua> {
        self.lua.try_upgrade()
    }

    pub(super) fn lives_in(&self, lua: &Lua) -> bool {
        self.lua.is(lua)
    }
}

impl std::ops::Deref for VmFunction {
    type Target = Function;

    fn deref(&self) -> &Function {
        &self.function
    }
}

pub(crate) struct HubInner {
    pub(super) next_id: u64,
    pub(super) listeners: Vec<(u64, VmFunction)>,
    pub(super) parallel: Vec<(u64, VmFunction)>,
    pub(super) waiters: Vec<VmThread>,
}

pub(super) type Hub = Shared<HubInner>;

pub(crate) fn signal(hub: Hub) -> LuaSignal {
    LuaSignal { hub }
}

pub(crate) fn hub() -> Hub {
    new_hub()
}

pub(crate) fn hub_of(signal: &mlua::AnyUserData) -> Option<Hub> {
    signal
        .borrow::<LuaSignal>()
        .ok()
        .map(|signal| signal.hub.clone())
}

pub(super) fn new_hub() -> Hub {
    Shared::new(HubInner {
        next_id: 1,
        listeners: Vec::new(),
        parallel: Vec::new(),
        waiters: Vec::new(),
    })
}

#[derive(Clone)]
pub(super) struct LuaSignal {
    pub(super) hub: Hub,
}

impl UserData for LuaSignal {
    fn add_fields<F: mlua::UserDataFields<Self>>(fields: &mut F) {
        fields.add_meta_field("__type", "AstScriptSignal");
    }

    fn add_methods<M: UserDataMethods<Self>>(methods: &mut M) {
        let connect = |lua: &Lua, this: &Self, callback: Function| {
            tag_identity(lua, callback.clone(), current_identity(lua));
            tag_group(lua, callback.clone(), current_group(lua));
            let mut hub = this.hub.borrow_mut();
            let id = hub.next_id;
            hub.next_id += 1;
            hub.listeners.push((id, VmFunction::new(lua, callback)));
            Ok(LuaConnection {
                hub: this.hub.clone(),
                id,
            })
        };
        methods.add_method("Connect", connect);

        methods.add_method(
            "ConnectParallel",
            |lua: &Lua, this: &Self, callback: Function| {
                let group = require_parallel_group(lua, "Signal:ConnectParallel")?;
                tag_identity(lua, callback.clone(), current_identity(lua));
                tag_group(lua, callback.clone(), Some(group));
                let mut hub = this.hub.borrow_mut();
                let id = hub.next_id;
                hub.next_id += 1;
                hub.parallel.push((id, VmFunction::new(lua, callback)));
                Ok(LuaConnection {
                    hub: this.hub.clone(),
                    id,
                })
            },
        );

        methods.add_method("Once", |lua: &Lua, this: &Self, callback: Function| {
            let hub = this.hub.clone();
            let id = {
                let mut inner = hub.borrow_mut();
                let id = inner.next_id;
                inner.next_id += 1;
                id
            };
            let run = function_run(lua, &callback);
            let pending = Shared::new(Some(callback));
            let disconnecting = hub.clone();
            let wrapper = lua.create_function(move |_, args: mlua::MultiValue| {
                disconnecting
                    .borrow_mut()
                    .listeners
                    .retain(|(candidate, _)| *candidate != id);
                let handler = pending.borrow_mut().take();
                match handler {
                    Some(handler) => handler.call::<()>(args),
                    None => Ok(()),
                }
            })?;
            tag_identity(lua, wrapper.clone(), current_identity(lua));
            tag_group(lua, wrapper.clone(), current_group(lua));
            let mut listener = VmFunction::new(lua, wrapper);
            listener.run = run;
            hub.borrow_mut().listeners.push((id, listener));
            Ok(LuaConnection { hub, id })
        });

        methods.add_meta_method(MetaMethod::Index, |lua, _this, key: String| {
            match key.as_str() {
                "Wait" | "wait" => lua.named_registry_value::<Value>("asterune_signal_wait"),
                _ => Err(mlua::Error::runtime(format!(
                    "attempt to get an unknown field '{key}' on a signal"
                ))),
            }
        });
    }
}

pub(super) struct LuaConnection {
    pub(super) hub: Hub,
    pub(super) id: u64,
}

impl UserData for LuaConnection {
    fn add_fields<F: UserDataFields<Self>>(fields: &mut F) {
        fields.add_meta_field("__type", "AstScriptConnection");
        fields.add_field_method_get("Connected", |_, this| {
            let hub = this.hub.borrow();
            Ok(hub
                .listeners
                .iter()
                .chain(hub.parallel.iter())
                .any(|(id, _)| *id == this.id))
        });
    }

    fn add_methods<M: UserDataMethods<Self>>(methods: &mut M) {
        let disconnect = |_: &Lua, this: &Self, ()| {
            let mut hub = this.hub.borrow_mut();
            hub.listeners.retain(|(id, _)| *id != this.id);
            hub.parallel.retain(|(id, _)| *id != this.id);
            Ok(())
        };
        methods.add_method("Disconnect", disconnect);
    }
}
