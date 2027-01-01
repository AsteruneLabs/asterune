use mlua::{MetaMethod, UserDataMethods};

use crate::instance::ClassId;
use crate::reflection::Security;
use crate::scripting::context::ScriptIdentity;
use crate::scripting::services::object::LuaServiceObject;

macro_rules! astra_chat_method {
    ($methods:ident, $read:ty, $write:ty; method $name:literal, $call:expr, ($($arg:ty,)*), $ret:ty) => {
        $methods.add_method($name, |lua, this, astra: <($($arg,)*) as crate::scripting::values::AstraArgs>::Astra| {
            let args = <($($arg,)*) as crate::scripting::values::AstraArgs>::from_astra(astra, &this.ctx)?;
            let call: fn(&mut $write, ($($arg,)*)) -> Result<$ret, crate::world_api::WorldError> = $call;
            let returned: $ret = {
                let mut world = this.ctx.world.borrow_mut();
                <$read>::of(&world, this.id)
                    .map_err(|error| crate::scripting::view_members::method_refused($name, error))?;
                call(&mut <$write>::unchecked(&mut world, this.id), args)
                    .map_err(|error| crate::scripting::view_members::method_refused($name, error))?
            };
            this.ctx.dispatch_bubbles(lua);
            crate::scripting::values::AstraReturn::to_astra_return(returned, lua, &this.ctx)
        });
    };
    ($methods:ident, $read:ty, $write:ty; $($rest:tt)*) => {};
}

macro_rules! astra_storage_method {
    ($methods:ident, $read:ty, $write:ty; method_read $name:literal, $call:expr, ($($arg:ty,)*), $ret:ty) => {
        $methods.add_method($name, |lua, this, astra: <($($arg,)*) as crate::scripting::values::AstraArgs>::Astra| {
            if !this.ctx.identity().can_access(Security::Server) {
                return Err(mlua::Error::runtime("storage can't be opened from a client"));
            }
            let args = <($($arg,)*) as crate::scripting::values::AstraArgs>::from_astra(astra, &this.ctx)?;
            let call: fn(&mut $read, ($($arg,)*)) -> Result<$ret, crate::world_api::WorldError> = $call;
            let returned: $ret = {
                let world = this.ctx.world.borrow();
                let mut view = <$read>::of(&world, this.id)
                    .map_err(|error| crate::scripting::view_members::method_refused($name, error))?;
                call(&mut view, args)
                    .map_err(|error| crate::scripting::view_members::method_refused($name, error))?
            };
            crate::scripting::values::AstraReturn::to_astra_return(returned, lua, &this.ctx)
        });
    };
    ($methods:ident, $read:ty, $write:ty; $($rest:tt)*) => {};
}

pub(super) fn add_service_methods_misc<M: UserDataMethods<LuaServiceObject>>(methods: &mut M) {
    {
        use crate::scripting::view_members::astra_view_method;
        use crate::world_api::{AssetsMut, AssetsRef};
        crate::world_api::asset_service_content!(
            astra_view_method,
            methods,
            AssetsRef<'_>,
            AssetsMut<'_>
        );
        crate::world_api::asset_service_queries!(
            astra_view_method,
            methods,
            AssetsRef<'_>,
            AssetsMut<'_>
        );
    }

    {
        use crate::scripting::view_members::astra_view_method;
        use crate::world_api::{HttpMut, HttpRef};
        crate::world_api::http_service_helpers!(
            astra_view_method,
            methods,
            HttpRef<'_>,
            HttpMut<'_>
        );
        crate::world_api::http_service_queries!(
            astra_view_method,
            methods,
            HttpRef<'_>,
            HttpMut<'_>
        );
    }
    #[cfg(feature = "navigation")]
    {
        use crate::scripting::view_members::astra_view_method;
        use crate::world_api::NavigationMut;
        crate::world_api::pathfinding_service_paths!(
            astra_view_method,
            methods,
            crate::world_api::NavigationRef<'_>,
            NavigationMut<'_>
        );
    }
    {
        use crate::scripting::view_members::astra_view_method;
        use crate::world_api::{PhysicsMut, PhysicsRef};
        crate::world_api::physics_service_groups!(
            astra_view_method,
            methods,
            PhysicsRef<'_>,
            PhysicsMut<'_>
        );
        crate::world_api::physics_service_queries!(
            astra_view_method,
            methods,
            PhysicsRef<'_>,
            PhysicsMut<'_>
        );
    }
    {
        use crate::world_api::{ChatMut, ChatRef};
        crate::world_api::chat_bubbles!(astra_chat_method, methods, ChatRef<'_>, ChatMut<'_>);
    }
    {
        use crate::world_api::StorageRef;
        crate::world_api::storage_service_stores!(
            astra_storage_method,
            methods,
            StorageRef<'_>,
            ()
        );
    }
    methods.add_method("GetScriptStats", |lua, this, ()| {
        this.only(ClassId::Scripts, "GetScriptStats")?;
        let table = lua.create_table()?;
        table.set(
            "Identity",
            match this.ctx.identity() {
                ScriptIdentity::Server => "Server",
                ScriptIdentity::Client => "Client",
                ScriptIdentity::EngineInternal => "EngineInternal",
                ScriptIdentity::GameCore => "GameCore",
                ScriptIdentity::Studio => "Studio",
                ScriptIdentity::Plugin => "Plugin",
            },
        )?;
        table.set(
            "StartedScripts",
            this.ctx.auto_started_scripts.borrow().len(),
        )?;
        table.set("CachedModules", this.ctx.module_cache.borrow().len())?;
        table.set(
            "SleepingThreads",
            this.ctx.scheduler.borrow().sleeping.len(),
        )?;
        Ok(table)
    });
    methods.add_method("GetRunningScriptCount", |_, this, ()| {
        this.only(ClassId::Scripts, "GetRunningScriptCount")?;
        Ok(this.ctx.auto_started_scripts.borrow().len() as i64)
    });
    methods.add_meta_method(MetaMethod::ToString, |_, this, ()| Ok(this.class_name()));
}
