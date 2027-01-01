use mlua::Value;

use crate::scripting::context::Ctx;
use crate::scripting::services::json::lua_to_json;

pub(crate) fn refresh_stats(ctx: &Ctx) {
    let timings = ctx.step_timings.get();
    let barrier = ctx.parallel.last_barrier.get();
    let inputs = crate::world::stats::StatsInputs {
        script_memory_bytes: ctx.lua_memory_used(),
        active_scripts: ctx.auto_started_scripts.borrow().len(),
        pending_requests: ctx.pending_invocations.borrow().len()
            + ctx.pending_data_stores.borrow().len()
            + ctx.pending_content_preloads.borrow().len()
            + ctx.pending_http.borrow().len(),
        physics_ms: timings.physics_ms,
        script_ms: timings.script_ms,
        total_ms: timings.total_ms,
        delta_seconds: timings.delta_seconds,
        parallel_groups: barrier.groups,
        parallel_items: barrier.items,
    };
    ctx.world.borrow_mut().refresh_stats(inputs);
}

macro_rules! astra_stats_method {
    ($methods:ident, $read:ty, $write:ty; method_read $name:literal, $call:expr, ($($arg:ty,)*), $ret:ty) => {
        $methods.add_method($name, |lua, this, astra: <($($arg,)*) as crate::scripting::values::AstraArgs>::Astra| {
            let args = <($($arg,)*) as crate::scripting::values::AstraArgs>::from_astra(astra, &this.ctx)?;
            crate::scripting::services::stats::refresh_stats(&this.ctx);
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
            crate::scripting::values::AstraReturn::to_astra_return(returned, lua, &this.ctx)
        });
    };
    ($methods:ident, $read:ty, $write:ty; $($rest:tt)*) => {};
}

pub(crate) use astra_stats_method;

impl crate::scripting::values::AstraIn for Option<serde_json::Value> {
    type AstraIn = Value;

    fn from_astra_in(value: Value, _: &Ctx) -> mlua::Result<Self> {
        match value {
            Value::Nil => Ok(None),
            value => lua_to_json(value, 0).map(Some),
        }
    }
}
