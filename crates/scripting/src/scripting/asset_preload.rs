use mlua::{Function, Lua, MultiValue, Value};

use crate::scripting::context::Ctx;
use crate::scripting::host::setup::ScriptHost;
use crate::scripting::instances::tree::{InstanceRef, instance_ref};
use crate::scripting::values::identity::LuaEnumItem;
use crate::scripting::values::{AstraArgs, AstraValue};
use crate::world_api::{AssetsMut, ContentItem, WaitKind, Waits, WorldError};

pub(crate) struct LuaContentItem(ContentItem);

impl mlua::FromLua for LuaContentItem {
    fn from_lua(value: Value, _: &Lua) -> mlua::Result<Self> {
        if let Value::String(text) = &value {
            return Ok(Self(ContentItem::Id(text.to_str()?.to_owned())));
        }
        match instance_ref(&value) {
            InstanceRef::Id(id) => Ok(Self(ContentItem::Instance(id))),
            InstanceRef::Missing(why) => Err(mlua::Error::runtime(why)),
            InstanceRef::Other => Err(mlua::Error::runtime(
                "Preload: each item is a content ID or an Instance",
            )),
        }
    }
}

impl AstraValue for Vec<ContentItem> {
    type Astra = Vec<LuaContentItem>;
    type Out = Value;

    fn to_astra(self) -> Value {
        Value::Nil
    }

    fn from_astra(items: Vec<LuaContentItem>) -> Self {
        items.into_iter().map(|item| item.0).collect()
    }
}

fn yield_tag(kind: WaitKind) -> &'static str {
    match kind {
        WaitKind::ContentBatch => "__asterune_content_preload",
        WaitKind::Http => "__asterune_http_request",
    }
}

macro_rules! astra_asset_member {
    ($lua:ident, $ctx:ident; method_yields $name:literal, $call:expr, ($($arg:ty,)*), $ret:ty) => {{
        let start_ctx = $ctx.clone();
        let start = $lua.create_function(
            move |lua, (_service, astra): (Value, <($($arg,)*) as AstraArgs>::Astra)| {
                let args = <($($arg,)*) as AstraArgs>::from_astra(astra, &start_ctx)?;
                let call: fn(&mut AssetsMut<'_>, ($($arg,)*)) -> Result<Waits<$ret>, WorldError> =
                    $call;
                let waits = {
                    let mut world = start_ctx.world.borrow_mut();
                    call(&mut AssetsMut::new(&mut world), args)
                        .map_err(|error| mlua::Error::runtime(error.to_string()))?
                };
                let ids = lua.create_sequence_from(waits.value)?;
                Ok(match waits.until {
                    Some(wait) => (Some(yield_tag(wait.kind)), wait.id, ids),
                    None => (None, 0, ids),
                })
            },
        )?;
        let status_ctx = $ctx.clone();
        let status = $lua.create_function(move |_, id: String| {
            let status = AssetsMut::new(&mut status_ctx.world.borrow_mut())
                .status(&id)
                .name();
            let (name, value) = crate::enums::ASSET_STATUSES
                .iter()
                .copied()
                .find(|(candidate, _)| *candidate == status)
                .expect("every status is an AssetStatus");
            Ok(LuaEnumItem {
                enum_type: "AssetStatus",
                name,
                value,
            })
        })?;
        let function: Function = $lua
            .load(
                r#"
                local start, status = ...
                return function(service, contentIds, callback)
                    local tag, id, ids = start(service, contentIds)
                    if tag then
                        coroutine.yield(tag, id)
                    end
                    if callback ~= nil then
                        for _, contentId in ids do
                            callback(contentId, status(contentId))
                        end
                    end
                end
                "#,
            )
            .set_name(concat!("=", $name))
            .into_function()?
            .call::<Function>((start, status))?;
        $lua.set_named_registry_value("asterune_asset_preload", function)?;
    }};
}

pub(super) fn install_asset_preload(lua: &Lua, ctx: &Ctx) -> mlua::Result<()> {
    crate::world_api::asset_service_preload!(astra_asset_member, lua, ctx);
    Ok(())
}

pub(crate) fn once_made(lua: &Lua, name: &str, method: Function) -> mlua::Result<Function> {
    let making = lua.create_function(|_, arguments: MultiValue| {
        Ok(arguments.iter().any(|argument| {
            matches!(argument, Value::String(text)
                if text.to_str().is_ok_and(|text| crate::assets::still_making(&text)))
        }))
    })?;
    lua.load(
        r#"
        local method, making = ...
        return function(...)
            while coroutine.isyieldable() and making(...) do
                coroutine.yield("__asterune_wait", 0)
            end
            return method(...)
        end
        "#,
    )
    .set_name(format!("={name}"))
    .into_function()?
    .call((method, making))
}

impl ScriptHost {
    pub fn resume_content_preloads(&self) {
        let batches: Vec<u64> = {
            let world = self.ctx.world.borrow();
            let log = world.content_events();
            let batches = log
                .since(self.ctx.content_cursor.get())
                .map(|event| event.batch)
                .collect();
            self.ctx.content_cursor.set(log.end());
            batches
        };
        for batch in batches {
            let thread = self
                .ctx
                .pending_content_preloads
                .borrow_mut()
                .remove(&batch);
            if let Some(thread) = thread {
                self.resume_thread(thread, MultiValue::new());
            }
        }
    }
}
