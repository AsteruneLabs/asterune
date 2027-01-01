use mlua::UserDataFields;

use crate::scripting::instances::tree::LuaTreeInstance;

pub(crate) fn add_environment_fields<F: UserDataFields<LuaTreeInstance>>(fields: &mut F) {
    use crate::scripting::instances::class_dispatch::for_class;
    use crate::scripting::view_members::astra_view;
    {
        use crate::world_api::{EnvironmentMut, EnvironmentRef};
        for_class("Environment", || {
            crate::world_api::lighting_environment!(
                astra_view,
                fields,
                EnvironmentRef<'_>,
                EnvironmentMut<'_>
            );
            crate::world_api::lighting_exposure!(
                astra_view,
                fields,
                EnvironmentRef<'_>,
                EnvironmentMut<'_>
            );
        });
    }
    {
        use crate::world_api::{LightingScenarioMut, LightingScenarioRef};
        for_class("LightingScenario", || {
            crate::world_api::lighting_scenario_blend!(
                astra_view,
                fields,
                LightingScenarioRef<'_>,
                LightingScenarioMut<'_>
            );
        });
    }
}

pub(crate) fn add_environment_methods<M: mlua::UserDataMethods<LuaTreeInstance>>(methods: &mut M) {
    use crate::scripting::instances::class_dispatch::for_class;
    use crate::scripting::view_members::astra_view_method;
    {
        use crate::world_api::EnvironmentRef;
        for_class("Environment", || {
            crate::world_api::lighting_queries!(
                astra_view_method,
                methods,
                EnvironmentRef<'_>,
                crate::world_api::EnvironmentMut<'_>
            );
        });
    }
}
