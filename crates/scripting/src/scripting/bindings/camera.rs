use mlua::{UserDataFields, UserDataMethods};

use crate::scripting::access::not_a_member;
use crate::scripting::instances::tree::LuaTreeInstance;
use crate::scripting::values::{AstraArgs, AstraIn, AstraOut, AstraReturn};
use crate::scripting::view_members::method_error;
use crate::world_api::{CameraMut, CameraRef, Transform, WorldError};

macro_rules! astra_camera_control_member {
    ($methods:ident; property $name:literal, $get:path, $set:path) => {};
    ($methods:ident; method_read $name:literal, $call:expr, ($($arg:ty,)*), $ret:ty) => {
        $methods.add_method($name, |lua, this, astra: <($($arg,)*) as AstraArgs>::Astra| {
            let args = <($($arg,)*) as AstraArgs>::from_astra(astra, &this.ctx)?;
            let mut world = this.ctx.world.borrow_mut();
            let view = CameraMut::unchecked(&mut world, this.id);
            let call: fn(&CameraMut<'_>, ($($arg,)*)) -> Result<$ret, WorldError> = $call;
            let returned: $ret = call(&view, args).map_err(|error| method_error($name, error))?;
            drop(world);
            AstraReturn::to_astra_return(returned, lua, &this.ctx)
        });
    };
    ($methods:ident; method $name:literal, $call:expr, ($($arg:ty,)*), $ret:ty) => {
        $methods.add_method($name, |lua, this, astra: <($($arg,)*) as AstraArgs>::Astra| {
            let args = <($($arg,)*) as AstraArgs>::from_astra(astra, &this.ctx)?;
            let mut world = this.ctx.world.borrow_mut();
            let mut view = CameraMut::unchecked(&mut world, this.id);
            let call: fn(&mut CameraMut<'_>, ($($arg,)*)) -> Result<$ret, WorldError> = $call;
            let returned: $ret = call(&mut view, args).map_err(|error| method_error($name, error))?;
            drop(world);
            AstraReturn::to_astra_return(returned, lua, &this.ctx)
        });
    };
}

macro_rules! astra_camera_reading {
    ($methods:ident; method_read $name:literal, $call:expr, ($($arg:ty,)*), $ret:ty) => {
        $methods.add_method($name, |lua, this, astra: <($($arg,)*) as AstraArgs>::Astra| {
            let args = <($($arg,)*) as AstraArgs>::from_astra(astra, &this.ctx)?;
            let returned: $ret = {
                let world = this.ctx.world.borrow();
                let mut view = CameraRef::of(&world, this.id).map_err(|error| method_error($name, error))?;
                let call: fn(&mut CameraRef<'_>, ($($arg,)*)) -> Result<$ret, WorldError> = $call;
                call(&mut view, args).map_err(|error| method_error($name, error))?
            };
            AstraReturn::to_astra_return(returned, lua, &this.ctx)
        });
    };
}

macro_rules! astra_camera_control_property {
    ($fields:ident; property $name:literal, $get:path, $set:path) => {
        camera_control_property(
            $fields,
            $name,
            |camera| $get(camera),
            |camera, value| $set(camera, value),
        );
    };
    ($fields:ident; method_read $($rest:tt)*) => {};
    ($fields:ident; method $($rest:tt)*) => {};
}

fn camera_control_property<F, V, G, S>(fields: &mut F, name: &'static str, get: G, set: S)
where
    F: UserDataFields<LuaTreeInstance>,
    V: AstraIn + AstraOut + 'static,
    G: for<'a> Fn(&CameraRef<'a>) -> V + Send + Sync + 'static,
    S: for<'a, 'w> Fn(&'a mut CameraMut<'w>, V) -> Result<(), WorldError> + Send + Sync + 'static,
{
    fields.add_field_method_get(name, move |lua, this| {
        let value = {
            let world = this.ctx.world.borrow();
            let camera =
                CameraRef::of(&world, this.id).map_err(|error| camera_error(name, error))?;
            get(&camera)
        };
        value.to_astra_out(lua, &this.ctx)
    });
    fields.add_field_method_set(name, move |_, this, value: V::AstraIn| {
        let value = V::from_astra_in(value, &this.ctx)?;
        let mut world = this.ctx.world.borrow_mut();
        set(&mut CameraMut::unchecked(&mut world, this.id), value)
            .map_err(|error| camera_error(name, error))
    });
}

macro_rules! astra_camera_property {
    ($fields:ident; property $name:literal, $get:path, $set:path) => {
        camera_property(
            $fields,
            $name,
            |camera| $get(camera),
            |camera, value| $set(camera, value),
        );
    };
}

fn camera_property<F, V, G, S>(fields: &mut F, name: &'static str, get: G, set: S)
where
    F: UserDataFields<LuaTreeInstance>,
    V: crate::scripting::values::AstraValue + 'static,
    G: for<'a> Fn(&CameraRef<'a>) -> V + Send + Sync + 'static,
    S: for<'a, 'w> Fn(&'a mut CameraMut<'w>, V) -> Result<(), WorldError> + Send + Sync + 'static,
{
    fields.add_field_method_get(name, move |_, this| {
        let world = this.ctx.world.borrow();
        let camera = CameraRef::of(&world, this.id).map_err(|error| camera_error(name, error))?;
        Ok(get(&camera).to_astra())
    });
    fields.add_field_method_set(name, move |_, this, value: V::Astra| {
        let mut world = this.ctx.world.borrow_mut();
        set(
            &mut CameraMut::unchecked(&mut world, this.id),
            V::from_astra(value),
        )
        .map_err(|error| camera_error(name, error))
    });
}

fn camera_error(name: &str, error: WorldError) -> mlua::Error {
    match error {
        WorldError::Invalid { property, reason } => {
            mlua::Error::runtime(format!("{property} {reason}"))
        }
        WorldError::WrongClass { found, .. } => not_a_member(name, found),
        _ => crate::scripting::access::destroyed(),
    }
}

pub(crate) fn add_fields<F: UserDataFields<LuaTreeInstance>>(fields: &mut F) {
    crate::scripting::instances::class_dispatch::for_class("Camera", || {
        crate::world_api::camera_view!(astra_camera_property, fields);
    });
    {
        use crate::scripting::view_members::astra_view;
        use crate::world_api::CameraRef;
        crate::world_api::camera_signals!(
            astra_view,
            fields,
            CameraRef<'_>,
            crate::world_api::CameraMut<'_>
        );
    }
    crate::scripting::instances::class_dispatch::for_class("Camera", || {
        crate::world_api::camera_control!(astra_camera_control_property, fields);
    });
}

pub(crate) fn add_methods<M: UserDataMethods<LuaTreeInstance>>(methods: &mut M) {
    crate::world_api::camera_control!(astra_camera_control_member, methods);
    crate::world_api::camera_queries!(astra_camera_reading, methods);
}
