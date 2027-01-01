use crate::world_api::WorldError;

pub(crate) fn refused(name: &str, error: WorldError) -> mlua::Error {
    match error {
        WorldError::Invalid { property, reason } => {
            mlua::Error::runtime(format!("{property} {reason}"))
        }
        WorldError::WrongClass { found, .. } => crate::scripting::access::not_a_member(name, found),
        WorldError::Gone { .. } | WorldError::OtherScene => crate::scripting::access::destroyed(),
        other => mlua::Error::runtime(other.to_string()),
    }
}

pub(crate) fn method_refused(name: &str, error: WorldError) -> mlua::Error {
    method_error(name, error)
}

macro_rules! astra_view {
    ($fields:ident, $read:ty, $write:ty; method $($rest:tt)*) => {};
    ($fields:ident, $read:ty, $write:ty; method_read $($rest:tt)*) => {};
    ($fields:ident, $read:ty, $write:ty; property $name:literal, $get:path, $set:path) => {
        $fields.add_field_method_get($name, move |lua, this| {
            let value = {
                let world = this.ctx.world.borrow();
                let view = <$read>::of(&world, this.id)
                    .map_err(|error| $crate::scripting::view_members::refused($name, error))?;
                $get(&view)
            };
            $crate::scripting::values::AstraOut::to_astra_out(value, lua, &this.ctx)
        });
        $fields.add_field_method_set($name, move |_, this, value| {
            let value = $crate::scripting::values::AstraIn::from_astra_in(value, &this.ctx)?;
            let mut world = this.ctx.world.borrow_mut();
            let mut view = <$write>::unchecked(&mut world, this.id);
            $set(&mut view, value)
                .map_err(|error| $crate::scripting::view_members::refused($name, error))
        });
    };
    ($fields:ident, $read:ty, $write:ty; property_read $name:literal, $get:path) => {
        $fields.add_field_method_get($name, move |lua, this| {
            let value = {
                let world = this.ctx.world.borrow();
                let view = <$read>::of(&world, this.id)
                    .map_err(|error| $crate::scripting::view_members::refused($name, error))?;
                $get(&view)
            };
            $crate::scripting::values::AstraOut::to_astra_out(value, lua, &this.ctx)
        });
    };
    ($fields:ident, $read:ty, $write:ty; event $name:literal, $decode:path, $event:ty, ($($arg:ty,)*)) => {
        $fields.add_field_method_get($name, move |_, this| {
            <$read>::of(&this.ctx.world.borrow(), this.id)
                .map_err(|error| $crate::scripting::view_members::refused($name, error))?;
            Ok($crate::scripting::signals::LuaSignal {
                hub: $crate::scripting::instances::tree::instance_hub(&this.ctx, this.id, $name),
            })
        });
    };
}
pub(crate) use astra_view;

macro_rules! astra_view_method {
    ($methods:ident, $read:ty, $write:ty; property $($rest:tt)*) => {};
    ($methods:ident, $read:ty, $write:ty; property_read $($rest:tt)*) => {};
    ($methods:ident, $read:ty, $write:ty; event $($rest:tt)*) => {};
    ($methods:ident, $read:ty, $write:ty; method $name:literal, $call:expr, ($($arg:ty,)*), $ret:ty) => {
        $methods.add_method($name, |lua, this, astra: <($($arg,)*) as $crate::scripting::values::AstraArgs>::Astra| {
            let args = <($($arg,)*) as $crate::scripting::values::AstraArgs>::from_astra(astra, &this.ctx)?;
            let call: fn(&mut $write, ($($arg,)*)) -> Result<$ret, $crate::world_api::WorldError> = $call;
            let returned: $ret = {
                let mut world = this.ctx.world.borrow_mut();
                call(&mut <$write>::unchecked(&mut world, this.id), args)
                    .map_err(|error| $crate::scripting::view_members::method_refused($name, error))?
            };
            $crate::scripting::values::AstraReturn::to_astra_return(returned, lua, &this.ctx)
        });
    };
    ($methods:ident, $read:ty, $write:ty; method_read $name:literal, $call:expr, ($($arg:ty,)*), $ret:ty) => {
        $methods.add_method($name, |lua, this, astra: <($($arg,)*) as $crate::scripting::values::AstraArgs>::Astra| {
            let args = <($($arg,)*) as $crate::scripting::values::AstraArgs>::from_astra(astra, &this.ctx)?;
            let call: fn(&mut $read, ($($arg,)*)) -> Result<$ret, $crate::world_api::WorldError> = $call;
            let returned: $ret = {
                let world = this.ctx.world.borrow();
                let mut view = <$read>::of(&world, this.id)
                    .map_err(|error| $crate::scripting::view_members::method_refused($name, error))?;
                call(&mut view, args)
                    .map_err(|error| $crate::scripting::view_members::method_refused($name, error))?
            };
            $crate::scripting::values::AstraReturn::to_astra_return(returned, lua, &this.ctx)
        });
    };
}
pub(crate) use astra_view_method;

macro_rules! astra_service {
    ($fields:ident, $read:ty, $write:ty; property $name:literal, $get:path, $set:path) => {
        $fields.add_field_method_get($name, move |lua, this| {
            let value = {
                let world = this.ctx.world.borrow();
                let view = <$read>::of(&world)
                    .map_err(|error| $crate::scripting::view_members::refused($name, error))?;
                $get(&view)
            };
            $crate::scripting::values::AstraOut::to_astra_out(value, lua, &this.ctx)
        });
        $fields.add_field_method_set($name, move |_, this, value| {
            let value = $crate::scripting::values::AstraIn::from_astra_in(value, &this.ctx)?;
            let mut world = this.ctx.world.borrow_mut();
            $set(&mut <$write>::of(&mut world), value)
                .map_err(|error| $crate::scripting::view_members::refused($name, error))
        });
    };
    ($fields:ident, $read:ty, $write:ty; property_read $name:literal, $get:path) => {
        $fields.add_field_method_get($name, move |lua, this| {
            let value = {
                let world = this.ctx.world.borrow();
                let view = <$read>::of(&world)
                    .map_err(|error| $crate::scripting::view_members::refused($name, error))?;
                $get(&view)
            };
            $crate::scripting::values::AstraOut::to_astra_out(value, lua, &this.ctx)
        });
    };
    ($fields:ident, $read:ty, $write:ty; method $($rest:tt)*) => {};
    ($fields:ident, $read:ty, $write:ty; method_read $($rest:tt)*) => {};
    ($fields:ident, $read:ty, $write:ty; event $($rest:tt)*) => {};
}
pub(crate) use astra_service;

macro_rules! astra_service_method {
    ($methods:ident, $read:ty, $write:ty; property $($rest:tt)*) => {};
    ($methods:ident, $read:ty, $write:ty; property_read $($rest:tt)*) => {};
    ($methods:ident, $read:ty, $write:ty; event $($rest:tt)*) => {};
    ($methods:ident, $read:ty, $write:ty; method $name:literal, $call:expr, ($($arg:ty,)*), $ret:ty) => {
        $methods.add_method($name, |lua, this, astra: <($($arg,)*) as $crate::scripting::values::AstraArgs>::Astra| {
            let args = <($($arg,)*) as $crate::scripting::values::AstraArgs>::from_astra(astra, &this.ctx)?;
            let call: fn(&mut $write, ($($arg,)*)) -> Result<$ret, $crate::world_api::WorldError> = $call;
            let returned: $ret = {
                let mut world = this.ctx.world.borrow_mut();
                call(&mut <$write>::of(&mut world), args)
                    .map_err(|error| $crate::scripting::view_members::method_refused($name, error))?
            };
            $crate::scripting::values::AstraReturn::to_astra_return(returned, lua, &this.ctx)
        });
    };
    ($methods:ident, $read:ty, $write:ty; method_read $name:literal, $call:expr, ($($arg:ty,)*), $ret:ty) => {
        $methods.add_method($name, |lua, this, astra: <($($arg,)*) as $crate::scripting::values::AstraArgs>::Astra| {
            let args = <($($arg,)*) as $crate::scripting::values::AstraArgs>::from_astra(astra, &this.ctx)?;
            let call: fn(&mut $read, ($($arg,)*)) -> Result<$ret, $crate::world_api::WorldError> = $call;
            let returned: $ret = {
                let world = this.ctx.world.borrow();
                let mut view = <$read>::of(&world)
                    .map_err(|error| $crate::scripting::view_members::method_refused($name, error))?;
                call(&mut view, args)
                    .map_err(|error| $crate::scripting::view_members::method_refused($name, error))?
            };
            $crate::scripting::values::AstraReturn::to_astra_return(returned, lua, &this.ctx)
        });
    };
}
pub(crate) use astra_service_method;

pub(crate) fn method_error(name: &str, error: WorldError) -> mlua::Error {
    match error {
        WorldError::WrongClass { expected, .. } => {
            mlua::Error::runtime(format!("{name} is only valid on {expected}"))
        }
        WorldError::Invalid { property, reason } => {
            mlua::Error::runtime(format!("{property} {reason}"))
        }
        WorldError::Refused { reason, .. } => mlua::Error::runtime(format!("{name} {reason}")),
        WorldError::Gone { .. } | WorldError::OtherScene => crate::scripting::access::destroyed(),
    }
}
