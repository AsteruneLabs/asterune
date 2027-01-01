use mlua::{UserDataMethods, Value};

use crate::scripting::instances::tree::instance_value;
use crate::scripting::services::object::LuaServiceObject;

pub(super) fn add_service_methods_core<M: UserDataMethods<LuaServiceObject>>(methods: &mut M) {
    methods.add_method("IsA", |_, this, wanted: String| {
        Ok(wanted == this.class_name() || wanted == "Instance")
    });
    methods.add_method("GetChildren", |lua, this, ()| {
        let ids = this.ctx.world.borrow().instances().children(this.id);
        let result = lua.create_table()?;
        for id in ids {
            result.push(instance_value(lua, &this.ctx, id)?)?;
        }
        Ok(result)
    });
    methods.add_method("GetDescendants", |lua, this, ()| {
        let ids = this.ctx.world.borrow().instances().descendants(this.id);
        let result = lua.create_table()?;
        for id in ids {
            result.push(instance_value(lua, &this.ctx, id)?)?;
        }
        Ok(result)
    });
    methods.add_method(
        "FindFirstChild",
        |lua, this, (name, recursive): (String, Option<bool>)| {
            let id = this.ctx.world.borrow().instances().find_first_child(
                this.id,
                &name,
                recursive.unwrap_or(false),
            );
            match id {
                Some(id) => instance_value(lua, &this.ctx, id),
                None => Ok(Value::Nil),
            }
        },
    );
    {
        use crate::scripting::view_members::astra_view_method;
        use crate::world_api::TextRef;
        crate::world_api::text_service_metrics!(
            astra_view_method,
            methods,
            TextRef<'_>,
            TextMut<'_>
        );
    }
    {
        use crate::world_api::{StatsMut, StatsRef};
        crate::world_api::stats_memory!(
            crate::scripting::services::stats::astra_stats_method,
            methods,
            StatsRef<'_>,
            StatsMut<'_>
        );
        crate::world_api::stats_reports!(
            crate::scripting::services::stats::astra_stats_method,
            methods,
            StatsRef<'_>,
            StatsMut<'_>
        );
    }
    {
        use crate::scripting::view_members::astra_view_method;
        use crate::world_api::{AnimationsMut, AnimationsRef};
        crate::world_api::animation_service_clips!(
            astra_view_method,
            methods,
            AnimationsRef<'_>,
            AnimationsMut<'_>
        );
        crate::world_api::animation_service_queries!(
            astra_view_method,
            methods,
            AnimationsRef<'_>,
            AnimationsMut<'_>
        );
    }
}
