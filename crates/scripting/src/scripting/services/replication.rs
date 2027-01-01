use mlua::UserDataMethods;

use crate::scripting::services::object::LuaServiceObject;

pub(super) fn add_replication_service_methods<M: UserDataMethods<LuaServiceObject>>(
    methods: &mut M,
) {
    use crate::scripting::view_members::astra_view_method;
    use crate::world_api::{ReplicationMut, ReplicationRef};
    crate::world_api::replication_service_rules!(
        astra_view_method,
        methods,
        ReplicationRef<'_>,
        ReplicationMut<'_>
    );
    crate::world_api::replication_service_queries!(
        astra_view_method,
        methods,
        ReplicationRef<'_>,
        ReplicationMut<'_>
    );
}

impl crate::scripting::values::AstraIn for crate::world::SimulationSettings {
    type AstraIn = mlua::Table;

    fn from_astra_in(
        table: mlua::Table,
        ctx: &crate::scripting::context::Ctx,
    ) -> mlua::Result<Self> {
        let current = ctx.world.borrow().simulation_settings();
        let mut settings = serde_json::to_value(current).map_err(mlua::Error::external)?;
        for pair in table.pairs::<String, mlua::Value>() {
            let (key, value) = pair?;
            settings[key] = match value {
                mlua::Value::Number(n) if n.fract() == 0.0 && (0.0..=65535.0).contains(&n) => {
                    (n as u16).into()
                }
                mlua::Value::Boolean(_) | mlua::Value::Integer(_) | mlua::Value::String(_) => {
                    super::json::lua_to_json(value, 0)?
                }
                _ => {
                    return Err(mlua::Error::runtime(
                        "Expected a boolean, string or whole number",
                    ));
                }
            };
        }
        serde_json::from_value(settings)
            .map_err(|error| mlua::Error::runtime(format!("SetSimulationSettings: {error}")))
    }
}

impl crate::scripting::values::AstraOut for crate::world::SimulationSettings {
    type Out = mlua::Value;

    fn to_astra_out(
        self,
        lua: &mlua::Lua,
        _: &crate::scripting::context::Ctx,
    ) -> mlua::Result<Self::Out> {
        super::json::json_to_lua(
            lua,
            serde_json::to_value(self).map_err(mlua::Error::external)?,
        )
    }
}
