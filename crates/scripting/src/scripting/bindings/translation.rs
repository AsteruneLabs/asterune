use mlua::{UserDataMethods, Value};

use crate::scripting::context::Ctx;
use crate::scripting::instances::tree::LuaTreeInstance;

pub(crate) fn add_translation_table_methods<M: UserDataMethods<LuaTreeInstance>>(methods: &mut M) {
    use crate::scripting::view_members::astra_view_method;
    use crate::world_api::{TranslationTableMut, TranslationTableRef};
    crate::world_api::translation_table_entries!(
        astra_view_method,
        methods,
        TranslationTableRef<'_>,
        TranslationTableMut<'_>
    );
    crate::world_api::translation_table_lookup!(
        astra_view_method,
        methods,
        TranslationTableRef<'_>,
        TranslationTableMut<'_>
    );
}

impl crate::scripting::values::AstraIn for crate::world_api::TranslationRow {
    type AstraIn = Value;

    fn from_astra_in(value: Value, _: &Ctx) -> mlua::Result<Self> {
        match value {
            Value::String(locale) => Ok(Self::Locale(locale.to_str()?.to_owned())),
            Value::Table(row) => row
                .pairs::<String, String>()
                .collect::<mlua::Result<_>>()
                .map(Self::Row),
            _ => Err(mlua::Error::runtime(
                "Set takes (key, locale, text) or (key, { locale = text })",
            )),
        }
    }
}
