use crate::world_api::{WorldSettingsMut, WorldSettingsRef};
use mlua::{Lua, MetaMethod, UserData, UserDataFields, UserDataMethods, Value};

use crate::scripting;
use crate::scripting::access;
use crate::scripting::context::Ctx;
use crate::scripting::instances::universal::{
    add_universal_instance_fields, add_universal_instance_methods,
};
use crate::scripting::parallel::gate::PhaseGate;

pub(crate) struct LuaWorld {
    pub(crate) ctx: Ctx,
}

impl LuaWorld {
    fn find_first_child(&self, lua: &Lua, name: &str, recursive: bool) -> mlua::Result<Value> {
        let world = self.ctx.world.borrow();
        let id = world
            .instances()
            .find_first_child(world.world_root_id(), name, recursive);
        drop(world);
        match id {
            Some(id) => scripting::instance_value(lua, &self.ctx, id),
            None => Ok(Value::Nil),
        }
    }
}

macro_rules! astra_world_member {
    ($fields:ident; property $name:literal, $get:path, $set:path) => {
        astra_world_member!($fields; property_read $name, $get);
        $fields.add_field_method_set($name, move |_, this, value| {
            let value = crate::scripting::values::AstraIn::from_astra_in(value, &this.ctx)?;
            let mut world = this.ctx.world.borrow_mut();
            $set(&mut WorldSettingsMut::of(&mut world), value)
                .map_err(|error| crate::scripting::view_members::refused($name, error))
        });
    };
    ($fields:ident; property_read $name:literal, $get:path) => {
        $fields.add_field_method_get($name, move |lua, this| {
            let value = {
                let world = this.ctx.world.borrow();
                $get(&WorldSettingsRef::of(&world))
            };
            crate::scripting::values::AstraOut::to_astra_out(value, lua, &this.ctx)
        });
    };
}

macro_rules! astra_world_query {
    ($methods:ident; method_read $name:literal, $call:expr, ($($arg:ty,)*), $ret:ty) => {
        $methods.add_method($name, |lua, this, astra: <($($arg,)*) as crate::scripting::values::AstraArgs>::Astra| {
            let args = <($($arg,)*) as crate::scripting::values::AstraArgs>::from_astra(astra, &this.ctx)?;
            let call: fn(&mut WorldSettingsRef<'_>, ($($arg,)*)) -> Result<$ret, crate::world_api::WorldError> = $call;
            let returned: $ret = {
                let world = this.ctx.world.borrow();
                call(&mut WorldSettingsRef::of(&world), args)
                    .map_err(|error| crate::scripting::view_members::method_refused($name, error))?
            };
            crate::scripting::values::AstraReturn::to_astra_return(returned, lua, &this.ctx)
        });
    };
}

impl UserData for LuaWorld {
    fn add_fields<F: UserDataFields<Self>>(fields: &mut F) {
        let fields = &mut PhaseGate::new(fields);
        add_universal_instance_fields(fields);
        fields.add_field_method_get("Name", |_, this| {
            let _ = this;
            Ok("World")
        });
        fields.add_field_method_get("ClassName", |_, this| {
            let _ = this;
            Ok("World")
        });
        crate::world_api::world_environment!(astra_world_member, fields);
        crate::world_api::world_clock!(astra_world_member, fields);
        crate::world_api::world_ground!(astra_world_member, fields);
    }

    fn add_methods<M: UserDataMethods<Self>>(methods: &mut M) {
        let methods = &mut PhaseGate::new(methods);
        add_universal_instance_methods(methods);
        methods.add_method("GetChildren", |lua, this, ()| {
            let children = lua.create_table()?;
            let ids = {
                let world = this.ctx.world.borrow();
                world.instances().children(world.world_root_id())
            };
            for id in ids {
                children.push(scripting::instance_value(lua, &this.ctx, id)?)?;
            }
            Ok(children)
        });
        methods.add_method(
            "FindFirstChild",
            |lua, this, (name, recursive): (String, Option<bool>)| {
                this.find_first_child(lua, &name, recursive.unwrap_or(false))
            },
        );
        crate::world_api::world_queries!(astra_world_query, methods);
        methods.add_method("IsA", |_, this, wanted: String| {
            let _ = this;
            Ok(matches!(wanted.as_str(), "Instance" | "World"))
        });
        methods.add_meta_method(MetaMethod::Index, |lua, this, key: String| {
            if key == "WaitForChild" {
                return lua.named_registry_value::<Value>("asterune_wait_for_child");
            }
            // A misspelt member must not read as a missing child.
            match this.find_first_child(lua, &key, false)? {
                Value::Nil => Err(access::not_a_member(&key, "World")),
                found => Ok(found),
            }
        });
        methods.add_meta_method(MetaMethod::ToString, |_, this, ()| {
            let _ = this;
            Ok("World")
        });
    }
}
