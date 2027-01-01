use mlua::{Lua, UserDataFields, UserDataMethods, Value};

use crate::materials::MaterialManifest;
use crate::scripting::context::Ctx;
use crate::scripting::services::object::LuaServiceObject;

fn credit_table(lua: &Lua, pack: &MaterialManifest) -> mlua::Result<Value> {
    let table = lua.create_table()?;
    table.set("Id", pack.id.clone())?;
    table.set("Name", pack.name.clone())?;
    table.set("Author", pack.attribution.author.clone())?;
    table.set("License", pack.attribution.license.clone())?;
    table.set("LicenseUrl", pack.attribution.license_url.clone())?;
    table.set("SourceUrl", pack.attribution.source_url.clone())?;
    table.set("Notice", pack.attribution.notice.clone())?;
    let materials = lua.create_table()?;
    for entry in &pack.materials {
        materials.push(entry.material.clone())?;
    }
    table.set("Materials", materials)?;
    Ok(Value::Table(table))
}

impl crate::scripting::values::AstraOut for Vec<MaterialManifest> {
    type Out = Value;

    fn to_astra_out(self, lua: &Lua, _: &Ctx) -> mlua::Result<Value> {
        let table = lua.create_table()?;
        for pack in &self {
            table.push(credit_table(lua, pack)?)?;
        }
        Ok(Value::Table(table))
    }
}

pub(super) fn add_material_service_fields<F: UserDataFields<LuaServiceObject>>(fields: &mut F) {
    use crate::scripting::view_members::astra_view;
    use crate::world_api::MaterialsRef;
    crate::world_api::material_service_library!(
        astra_view,
        fields,
        MaterialsRef<'_>,
        crate::world_api::MaterialsMut<'_>
    );
}

pub(super) fn add_material_service_methods<M: UserDataMethods<LuaServiceObject>>(methods: &mut M) {
    use crate::scripting::view_members::astra_view_method;
    use crate::world_api::MaterialsRef;
    crate::world_api::material_service_library!(
        astra_view_method,
        methods,
        MaterialsRef<'_>,
        crate::world_api::MaterialsMut<'_>
    );
}
