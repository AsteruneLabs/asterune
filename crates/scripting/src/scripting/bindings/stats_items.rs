use mlua::{UserDataFields, UserDataMethods};

use crate::scripting::instances::class_dispatch::for_class;
use crate::scripting::instances::tree::LuaTreeInstance;

pub(crate) fn add_fields<F: UserDataFields<LuaTreeInstance>>(fields: &mut F) {
    for_class("StatsItem", || {
        use crate::scripting::view_members::astra_view;
        use crate::world_api::{StatsItemMut, StatsItemRef};
        crate::world_api::stats_item_value!(astra_view, fields, StatsItemRef<'_>, StatsItemMut<'_>);
    });
}

pub(crate) fn add_methods<M: UserDataMethods<LuaTreeInstance>>(methods: &mut M) {
    use crate::world_api::StatsItemRef;
    crate::world_api::stats_item_queries!(
        crate::scripting::services::stats::astra_stats_method,
        methods,
        StatsItemRef<'_>,
        crate::world_api::StatsItemMut<'_>
    );
}
