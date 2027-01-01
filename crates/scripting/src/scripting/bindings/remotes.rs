use mlua::{UserDataFields, UserDataMethods, Value, Variadic};

use crate::instance::ClassId;
use crate::scripting::instances::tree;
use crate::scripting::instances::tree::{LuaTreeInstance, instance_hub};
use crate::scripting::signals::{LuaSignal, VmFunction};

pub(crate) fn add_fields<F: UserDataFields<LuaTreeInstance>>(fields: &mut F) {
    {
        use crate::scripting::instances::class_dispatch::for_class;
        use crate::scripting::view_members::astra_view;
        use crate::world_api::{
            RemoteEventMut, RemoteEventRef, RemoteFunctionMut, RemoteFunctionRef,
        };
        for_class("RemoteEvent", || {
            crate::world_api::remote_event_transport!(
                astra_view,
                fields,
                RemoteEventRef<'_>,
                RemoteEventMut<'_>
            );
        });
        for_class("RemoteFunction", || {
            crate::world_api::remote_function_transport!(
                astra_view,
                fields,
                RemoteFunctionRef<'_>,
                RemoteFunctionMut<'_>
            );
        });
        crate::world_api::remote_event_firing!(
            astra_view,
            fields,
            RemoteEventRef<'_>,
            RemoteEventMut<'_>
        );
    }
    fields.add_field_method_get("OnServerInvoke", |_, this| {
        let class = this.ctx.world.borrow().node(this.id).map(|node| node.class);
        if class != Some(ClassId::RemoteFunction) {
            return Err(mlua::Error::runtime(
                "OnServerInvoke is only valid on RemoteFunction",
            ));
        }
        Ok(this
            .ctx
            .remote_callbacks
            .borrow()
            .get(&this.id)
            .map(|callback| callback.function.clone()))
    });
    fields.add_field_method_set("OnServerInvoke", |lua, this, value: Value| {
        let class = this.ctx.world.borrow().node(this.id).map(|node| node.class);
        if class != Some(ClassId::RemoteFunction) {
            return Err(mlua::Error::runtime(
                "OnServerInvoke is only valid on RemoteFunction",
            ));
        }
        match value {
            Value::Function(callback) => {
                this.ctx.note_scripted(this.id);
                this.ctx
                    .remote_callbacks
                    .borrow_mut()
                    .insert(this.id, VmFunction::from_caller(lua, callback));
            }
            Value::Nil => {
                this.ctx.remote_callbacks.borrow_mut().remove(&this.id);
            }
            _ => {
                return Err(mlua::Error::runtime(
                    "OnServerInvoke must be a function or nil",
                ));
            }
        }
        Ok(())
    });
    fields.add_field_method_get("OnClientInvoke", |_, this| {
        let class = this.ctx.world.borrow().node(this.id).map(|node| node.class);
        if class != Some(ClassId::RemoteFunction) {
            return Err(mlua::Error::runtime(
                "OnClientInvoke is only valid on RemoteFunction",
            ));
        }
        Ok(this
            .ctx
            .remote_callbacks
            .borrow()
            .get(&this.id)
            .map(|callback| callback.function.clone()))
    });
    fields.add_field_method_set("OnClientInvoke", |lua, this, value: Value| {
        let class = this.ctx.world.borrow().node(this.id).map(|node| node.class);
        if class != Some(ClassId::RemoteFunction) {
            return Err(mlua::Error::runtime(
                "OnClientInvoke is only valid on RemoteFunction",
            ));
        }
        match value {
            Value::Function(callback) => {
                this.ctx.note_scripted(this.id);
                this.ctx
                    .remote_callbacks
                    .borrow_mut()
                    .insert(this.id, VmFunction::from_caller(lua, callback));
            }
            Value::Nil => {
                this.ctx.remote_callbacks.borrow_mut().remove(&this.id);
            }
            _ => {
                return Err(mlua::Error::runtime(
                    "OnClientInvoke must be a function or nil",
                ));
            }
        }
        Ok(())
    });
    fields.add_field_method_get("OnInvoke", |_, this| {
        let class = this.ctx.world.borrow().node(this.id).map(|node| node.class);
        if class != Some(ClassId::BindableFunction) {
            return Err(mlua::Error::runtime(
                "OnInvoke is only valid on BindableFunction",
            ));
        }
        Ok(this
            .ctx
            .remote_callbacks
            .borrow()
            .get(&this.id)
            .map(|callback| callback.function.clone()))
    });
    fields.add_field_method_set("OnInvoke", |lua, this, value: Value| {
        let class = this.ctx.world.borrow().node(this.id).map(|node| node.class);
        if class != Some(ClassId::BindableFunction) {
            return Err(mlua::Error::runtime(
                "OnInvoke is only valid on BindableFunction",
            ));
        }
        match value {
            Value::Function(callback) => {
                this.ctx.note_scripted(this.id);
                this.ctx
                    .remote_callbacks
                    .borrow_mut()
                    .insert(this.id, VmFunction::from_caller(lua, callback));
                this.ctx
                    .world
                    .borrow_mut()
                    .set_bindable_handler(this.id, true);
            }
            Value::Nil => {
                this.ctx.remote_callbacks.borrow_mut().remove(&this.id);
                this.ctx
                    .world
                    .borrow_mut()
                    .set_bindable_handler(this.id, false);
            }
            _ => {
                return Err(mlua::Error::runtime("OnInvoke must be a function or nil"));
            }
        }
        Ok(())
    });
    fields.add_field_method_get("Event", |_, this| {
        let class = this.ctx.world.borrow().node(this.id).map(|node| node.class);
        if class != Some(ClassId::BindableEvent) {
            return Err(mlua::Error::runtime("Event is only valid on BindableEvent"));
        }
        Ok(LuaSignal {
            hub: instance_hub(&this.ctx, this.id, "Event"),
        })
    });
}

macro_rules! astra_remote_method {
    ($methods:ident, $read:ty, $write:ty; method $name:literal, $call:expr, ($arguments:ty,), $ret:ty) => {
        $methods.add_method($name, |lua, this, arguments: Variadic<Value>| {
            if let Some(error) = crate::scripting::packages::package_permission_error(
                lua,
                &this.ctx,
                "network-remotes",
            ) {
                return Err(error);
            }
            let arguments = crate::world_api::RemoteArguments(tree::remote_arguments(arguments)?);
            let call: fn(&mut $write, ($arguments,)) -> Result<$ret, crate::world_api::WorldError> =
                $call;
            let mut world = this.ctx.world.borrow_mut();
            <$read>::of(&world, this.id)
                .map_err(|error| crate::scripting::view_members::method_refused($name, error))?;
            call(&mut <$write>::unchecked(&mut world, this.id), (arguments,))
                .map_err(|error| crate::scripting::view_members::method_refused($name, error))
        });
    };
    ($methods:ident, $read:ty, $write:ty; method $name:literal, $call:expr, ($player:ty, $arguments:ty,), $ret:ty) => {
        $methods.add_method($name, |lua, this, mut arguments: Variadic<Value>| {
            if let Some(error) = crate::scripting::packages::package_permission_error(
                lua,
                &this.ctx,
                "network-remotes",
            ) {
                return Err(error);
            }
            if arguments.is_empty() {
                return Err(mlua::Error::runtime(concat!($name, " requires a Player")));
            }
            let player =
                <crate::world_api::PlayerId as crate::scripting::values::AstraIn>::from_astra_in(
                    arguments.remove(0),
                    &this.ctx,
                )
                .map_err(|_| mlua::Error::runtime(concat!($name, " requires a Player")))?;
            let arguments = crate::world_api::RemoteArguments(tree::remote_arguments(arguments)?);
            let call: fn(
                &mut $write,
                ($player, $arguments),
            ) -> Result<$ret, crate::world_api::WorldError> = $call;
            let mut world = this.ctx.world.borrow_mut();
            <$read>::of(&world, this.id)
                .map_err(|error| crate::scripting::view_members::method_refused($name, error))?;
            call(
                &mut <$write>::unchecked(&mut world, this.id),
                (player, arguments),
            )
            .map_err(|error| crate::scripting::view_members::method_refused($name, error))
        });
    };
    ($methods:ident, $read:ty, $write:ty; $($rest:tt)*) => {};
}

pub(crate) fn add_methods<M: UserDataMethods<LuaTreeInstance>>(methods: &mut M) {
    {
        use crate::scripting::instances::class_dispatch::for_class;
        use crate::scripting::view_members::astra_view_method;
        use crate::world_api::{
            RemoteEventMut, RemoteEventRef, RemoteFunctionMut, RemoteFunctionRef,
        };
        for_class("RemoteEvent", || {
            crate::world_api::remote_event_transport!(
                astra_view_method,
                methods,
                RemoteEventRef<'_>,
                RemoteEventMut<'_>
            );
            crate::world_api::remote_event_queries!(
                astra_view_method,
                methods,
                RemoteEventRef<'_>,
                RemoteEventMut<'_>
            );
        });
        for_class("RemoteFunction", || {
            crate::world_api::remote_function_transport!(
                astra_view_method,
                methods,
                RemoteFunctionRef<'_>,
                RemoteFunctionMut<'_>
            );
            crate::world_api::remote_function_queries!(
                astra_view_method,
                methods,
                RemoteFunctionRef<'_>,
                RemoteFunctionMut<'_>
            );
        });
        crate::world_api::remote_event_firing!(
            astra_remote_method,
            methods,
            RemoteEventRef<'_>,
            RemoteEventMut<'_>
        );
    }
}

impl crate::scripting::values::AstraSignalArgs
    for (
        crate::world_api::PlayerId,
        crate::world_api::RemoteArguments,
    )
{
    fn to_values(self, lua: &mlua::Lua, ctx: &crate::scripting::context::Ctx) -> Vec<Value> {
        let mut values = vec![
            crate::scripting::host::runtime::loading::lua_player_value(lua, ctx, self.0.0)
                .unwrap_or(Value::Nil),
        ];
        values.extend(self.1.0.iter().map(|value| {
            crate::scripting::host::runtime::loading::protocol_value_to_lua(lua, ctx, value)
                .unwrap_or(Value::Nil)
        }));
        values
    }
}

impl crate::scripting::values::AstraSignalArgs for (crate::world_api::RemoteArguments,) {
    fn to_values(self, lua: &mlua::Lua, ctx: &crate::scripting::context::Ctx) -> Vec<Value> {
        self.0
            .0
            .iter()
            .map(|value| {
                crate::scripting::host::runtime::loading::protocol_value_to_lua(lua, ctx, value)
                    .unwrap_or(Value::Nil)
            })
            .collect()
    }
}
