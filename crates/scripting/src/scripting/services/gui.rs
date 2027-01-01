use mlua::{UserDataFields, UserDataMethods};

use crate::instance::{ClassId, InstanceComponent};
use crate::scripting::host::setup::ScriptHost;
use crate::scripting::instances::tree::instance_hub;
use crate::scripting::services::object::LuaServiceObject;
use crate::scripting::signals::LuaSignal;

impl ScriptHost {
    pub fn set_gui_viewport(&self, viewport: (u32, u32)) {
        self.ctx.world.borrow_mut().set_gui_viewport(viewport);
    }

    pub fn gui_inset(&self) -> (f32, f32, f32, f32) {
        let world = self.ctx.world.borrow();
        world
            .data_model
            .get_service(ClassId::UI)
            .and_then(|id| world.node(id))
            .and_then(|node| match &node.component {
                InstanceComponent::UI(gui) => Some((
                    gui.gui_inset[0],
                    gui.gui_inset[1],
                    gui.gui_inset[2],
                    gui.gui_inset[3],
                )),
                _ => None,
            })
            .unwrap_or((0.0, 0.0, 0.0, 0.0))
    }
}

pub(super) fn add_gui_service_fields<F: UserDataFields<LuaServiceObject>>(fields: &mut F) {
    use crate::world_api::{UiMut, UiRef};
    crate::world_api::gui_service_focus!(astra_gui_service_field, fields);
    crate::world_api::gui_service_screen!(astra_gui_service_field, fields);
    crate::world_api::gui_service_queries!(astra_gui_service_field, fields);
    crate::world_api::gui_service_signals!(astra_gui_service_field, fields);
}

pub(super) fn add_gui_service_methods<M: UserDataMethods<LuaServiceObject>>(methods: &mut M) {
    use crate::world_api::{UiMut, UiRef};
    crate::world_api::gui_service_focus!(astra_gui_service_method, methods);
    crate::world_api::gui_service_screen!(astra_gui_service_method, methods);
    crate::world_api::gui_service_queries!(astra_gui_service_method, methods);
    crate::world_api::gui_service_core!(astra_gui_service_method, methods);
}

macro_rules! astra_gui_service_field {
    ($fields:ident; method $($rest:tt)*) => {};
    ($fields:ident; method_read $($rest:tt)*) => {};
    ($fields:ident; property $name:literal, $get:path, $set:path) => {
        $fields.add_field_method_get($name, move |lua, this| {
            let value = {
                let world = this.ctx.world.borrow();
                let view = UiRef::of(&world, this.id)
                    .map_err(|error| crate::scripting::view_members::refused($name, error))?;
                $get(&view)
            };
            crate::scripting::values::AstraOut::to_astra_out(value, lua, &this.ctx)
        });
        $fields.add_field_function_set($name, move |lua, service: mlua::AnyUserData, value| {
            let (ctx, id) = {
                let this = service.borrow::<LuaServiceObject>()?;
                (this.ctx.clone(), this.id)
            };
            let value = crate::scripting::values::AstraIn::from_astra_in(value, &ctx)?;
            {
                let mut world = ctx.world.borrow_mut();
                UiRef::of(&world, id)
                    .map_err(|error| crate::scripting::view_members::refused($name, error))?;
                $set(&mut UiMut::unchecked(&mut world, id), value)
                    .map_err(|error| crate::scripting::view_members::refused($name, error))?;
            }
            ctx.dispatch_gui_service_events(lua);
            ctx.dispatch_gui_input(lua);
            Ok(())
        });
    };
    ($fields:ident; property_read $name:literal, $get:path) => {
        $fields.add_field_method_get($name, move |lua, this| {
            let value = {
                let world = this.ctx.world.borrow();
                let view = UiRef::of(&world, this.id)
                    .map_err(|error| crate::scripting::view_members::refused($name, error))?;
                $get(&view)
            };
            crate::scripting::values::AstraOut::to_astra_out(value, lua, &this.ctx)
        });
    };
    ($fields:ident; event $name:literal, $decode:path, $event:ty, ($($arg:ty,)*)) => {
        $fields.add_field_method_get($name, move |_, this| {
            UiRef::of(&this.ctx.world.borrow(), this.id)
                .map_err(|error| crate::scripting::view_members::refused($name, error))?;
            Ok(LuaSignal {
                hub: instance_hub(&this.ctx, this.id, $name),
            })
        });
    };
}
use astra_gui_service_field;

macro_rules! astra_gui_service_method {
    ($methods:ident; property $($rest:tt)*) => {};
    ($methods:ident; property_read $($rest:tt)*) => {};
    ($methods:ident; event $($rest:tt)*) => {};
    ($methods:ident; method "SetCoreSetting", $call:expr, ($($arg:ty,)*), $ret:ty) => {
        $methods.add_method(
            "SetCoreSetting",
            |lua, this, astra: <($($arg,)*) as crate::scripting::values::AstraArgs>::Astra| {
                if !this.ctx.identity().is_interface() {
                    return Err(mlua::Error::runtime(
                        "SetCoreSetting is only available to client core scripts",
                    ));
                }
                let args = <($($arg,)*) as crate::scripting::values::AstraArgs>::from_astra(astra, &this.ctx)?;
                astra_gui_service_method!(@call lua, this, "SetCoreSetting", $call, args, $ret)
            },
        );
    };
    ($methods:ident; method $name:literal, $call:expr, ($($arg:ty,)*), $ret:ty) => {
        $methods.add_method($name, |lua, this, astra: <($($arg,)*) as crate::scripting::values::AstraArgs>::Astra| {
            if matches!($name, "RequestCoreAction" | "SendCoreChatMessage")
                && this.ctx.is_server()
                && !this.ctx.identity().is_interface()
            {
                return Err(mlua::Error::runtime(concat!($name, " is client-only")));
            }
            let args = <($($arg,)*) as crate::scripting::values::AstraArgs>::from_astra(astra, &this.ctx)?;
            astra_gui_service_method!(@call lua, this, $name, $call, args, $ret)
        });
    };
    ($methods:ident; method_read $name:literal, $call:expr, ($($arg:ty,)*), $ret:ty) => {
        $methods.add_method($name, |lua, this, astra: <($($arg,)*) as crate::scripting::values::AstraArgs>::Astra| {
            let args = <($($arg,)*) as crate::scripting::values::AstraArgs>::from_astra(astra, &this.ctx)?;
            let call: fn(&mut UiRef<'_>, ($($arg,)*)) -> Result<$ret, crate::world_api::WorldError> = $call;
            let returned: $ret = {
                let world = this.ctx.world.borrow();
                let mut view = UiRef::of(&world, this.id)
                    .map_err(|error| crate::scripting::view_members::method_refused($name, error))?;
                call(&mut view, args)
                    .map_err(|error| crate::scripting::view_members::method_refused($name, error))?
            };
            crate::scripting::values::AstraReturn::to_astra_return(returned, lua, &this.ctx)
        });
    };
    (@call $lua:ident, $this:ident, $name:literal, $call:expr, $args:expr, $ret:ty) => {{
        let call: fn(&mut UiMut<'_>, _) -> Result<$ret, crate::world_api::WorldError> = $call;
        let returned: $ret = {
            let mut world = $this.ctx.world.borrow_mut();
            UiRef::of(&world, $this.id)
                .map_err(|error| crate::scripting::view_members::method_refused($name, error))?;
            call(&mut UiMut::unchecked(&mut world, $this.id), $args)
                .map_err(|error| crate::scripting::view_members::method_refused($name, error))?
        };
        $this.ctx.dispatch_gui_service_events($lua);
        $this.ctx.dispatch_gui_input($lua);
        crate::scripting::values::AstraReturn::to_astra_return(returned, $lua, &$this.ctx)
    }};
}
use astra_gui_service_method;
