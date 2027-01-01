use mlua::{MetaMethod, Table, UserData, UserDataFields, UserDataMethods, Value};

use crate::scripting::context::Ctx;
use crate::scripting::instances::tree::is_player_value;
use crate::scripting::services::object::LuaServiceObject;

pub(crate) struct LuaTranslator {
    locale: String,
    ctx: Ctx,
}

fn interpolate(text: &str, args: Option<&Table>) -> mlua::Result<String> {
    let Some(args) = args else {
        return Ok(text.to_owned());
    };
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    while let Some(open) = rest.find('{') {
        out.push_str(&rest[..open]);
        let after = &rest[open + 1..];
        let Some(close) = after.find('}') else {
            out.push_str(&rest[open..]);
            return Ok(out);
        };
        let name = &after[..close];
        let value: Value = if let Ok(index) = name.parse::<i64>() {
            args.get(index)?
        } else {
            args.get(name)?
        };
        match value {
            Value::Nil => {
                out.push('{');
                out.push_str(name);
                out.push('}');
            }
            Value::String(text) => out.push_str(&text.to_str()?),
            Value::Integer(number) => out.push_str(&number.to_string()),
            Value::Number(number) => out.push_str(&number.to_string()),
            Value::Boolean(flag) => out.push_str(if flag { "true" } else { "false" }),
            other => {
                return Err(mlua::Error::runtime(format!(
                    "Text: {{{name}}} was given a {}, which has no text form",
                    other.type_name()
                )));
            }
        }
        rest = &after[close + 1..];
    }
    out.push_str(rest);
    Ok(out)
}

impl LuaTranslator {
    fn lookup(&self, key: &str) -> Option<String> {
        self.ctx.world.borrow().translate(&self.locale, key)
    }
}

impl crate::scripting::values::AstraOut for crate::world_api::Translator {
    type Out = LuaTranslator;

    fn to_astra_out(self, _: &mlua::Lua, ctx: &Ctx) -> mlua::Result<LuaTranslator> {
        Ok(LuaTranslator {
            locale: self.locale().to_owned(),
            ctx: ctx.clone(),
        })
    }
}

impl crate::scripting::values::AstraIn for crate::world_api::TranslationSubject {
    type AstraIn = Value;

    fn from_astra_in(value: Value, ctx: &Ctx) -> mlua::Result<Self> {
        match &value {
            Value::String(locale) => Ok(Self::Locale(locale.to_str()?.to_owned())),
            other if is_player_value(ctx, other)? => {
                crate::scripting::values::AstraIn::from_astra_in(value, ctx).map(Self::Player)
            }
            _ => Err(mlua::Error::runtime(
                "TranslatorFor takes a locale or a Player",
            )),
        }
    }
}

impl UserData for LuaTranslator {
    fn add_fields<F: UserDataFields<Self>>(fields: &mut F) {
        fields.add_meta_field("__type", "Instance");
        fields.add_field_method_get("Locale", |_, this| Ok(this.locale.clone()));
        fields.add_field_method_get("ClassName", |_, _| Ok("Translator"));
        fields.add_field_method_get("Name", |_, _| Ok("Translator"));
    }

    fn add_methods<M: UserDataMethods<Self>>(methods: &mut M) {
        methods.add_method("Text", |_, this, (key, args): (String, Option<Table>)| {
            let text = this.lookup(&key).unwrap_or_else(|| key.clone());
            interpolate(&text, args.as_ref())
        });
        methods.add_method(
            "Find",
            |lua, this, (key, args): (String, Option<Table>)| match this.lookup(&key) {
                Some(text) => Ok(Value::String(
                    lua.create_string(&interpolate(&text, args.as_ref())?)?,
                )),
                None => Ok(Value::Nil),
            },
        );
        methods.add_method("IsA", |_, _, wanted: String| {
            Ok(matches!(wanted.as_str(), "Instance" | "Translator"))
        });
        methods.add_meta_method(MetaMethod::ToString, |_, _, ()| Ok("Translator"));
    }
}

pub(super) fn add_localization_service_fields<F: UserDataFields<LuaServiceObject>>(fields: &mut F) {
    use crate::scripting::view_members::astra_view;
    use crate::world_api::LocalizationRef;
    crate::world_api::localization_service_locale!(
        astra_view,
        fields,
        LocalizationRef<'_>,
        crate::world_api::LocalizationMut<'_>
    );
}

pub(super) fn add_localization_service_methods<M: UserDataMethods<LuaServiceObject>>(
    methods: &mut M,
) {
    use crate::scripting::view_members::astra_view_method;
    use crate::world_api::LocalizationRef;
    crate::world_api::localization_service_locale!(
        astra_view_method,
        methods,
        LocalizationRef<'_>,
        crate::world_api::LocalizationMut<'_>
    );
}
