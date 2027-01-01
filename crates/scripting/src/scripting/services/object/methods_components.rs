use mlua::{Lua, UserDataMethods, Value};

use crate::scripting::components::api::definition_value;
use crate::scripting::context::Ctx;
use crate::scripting::services::object::LuaServiceObject;

impl crate::scripting::values::AstraOut
    for Option<std::sync::Arc<crate::world_api::ComponentSchema>>
{
    type Out = Value;

    fn to_astra_out(self, lua: &Lua, ctx: &Ctx) -> mlua::Result<Value> {
        match self {
            Some(schema) => definition_value(lua, ctx, &schema.name),
            None => Ok(Value::Nil),
        }
    }
}

impl crate::scripting::values::AstraOut for Vec<std::sync::Arc<crate::world_api::ComponentSchema>> {
    type Out = Value;

    fn to_astra_out(self, lua: &Lua, ctx: &Ctx) -> mlua::Result<Value> {
        let list = lua.create_table_with_capacity(self.len(), 0)?;
        for schema in self {
            list.push(definition_value(lua, ctx, &schema.name)?)?;
        }
        Ok(Value::Table(list))
    }
}

pub(super) fn add_service_methods_components<M: UserDataMethods<LuaServiceObject>>(
    methods: &mut M,
) {
    use crate::scripting::view_members::astra_view_method;
    use crate::world_api::ComponentsRef;
    crate::world_api::component_service_definitions!(
        astra_view_method,
        methods,
        ComponentsRef<'_>,
        crate::world_api::ComponentsMut<'_>
    );
}
