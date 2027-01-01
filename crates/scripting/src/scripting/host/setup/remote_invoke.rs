use mlua::{Function, Lua, Value, Variadic};

use crate::instance::ClassId;
use crate::scripting::characters::player::LuaPlayer;
use crate::scripting::context::Ctx;
use crate::scripting::instances::tree;
use crate::scripting::instances::tree::LuaTreeInstance;
use crate::session::RemoteScriptMessage;

pub(super) fn install_remote_invoke(lua: &Lua, ctx: &Ctx) -> mlua::Result<()> {
    let server_ctx = ctx.clone();
    let enqueue_server = lua.create_function(
        move |lua, (instance, args): (mlua::AnyUserData, Variadic<Value>)| {
            if let Some(error) = crate::scripting::packages::package_permission_error(
                lua,
                &server_ctx,
                "network-remotes",
            ) {
                return Err(error);
            }
            if !server_ctx.is_client() && !server_ctx.run_local_scripts.get() {
                return Err(mlua::Error::runtime(
                    "InvokeServer can only be called from the client",
                ));
            }
            enqueue_remote_invoke(&server_ctx, &instance, None, args)
        },
    )?;
    let client_ctx = ctx.clone();
    let enqueue_client = lua.create_function(
        move |lua, (instance, player, args): (mlua::AnyUserData, Value, Variadic<Value>)| {
            if let Some(error) = crate::scripting::packages::package_permission_error(
                lua,
                &client_ctx,
                "network-remotes",
            ) {
                return Err(error);
            }
            if !client_ctx.is_server() {
                return Err(mlua::Error::runtime(
                    "InvokeClient can only be called from the server",
                ));
            }
            let player_id = match &player {
                Value::UserData(data) => data
                    .borrow::<LuaPlayer>()
                    .map(|p| p.player_id)
                    .map_err(|_| mlua::Error::runtime("InvokeClient requires a Player"))?,
                _ => {
                    return Err(mlua::Error::runtime("InvokeClient requires a Player"));
                }
            };
            enqueue_remote_invoke(&client_ctx, &instance, Some(player_id), args)
        },
    )?;
    let template = r#"
        local enqueue = ...
        return function(self, ...)
            local callId = enqueue(self, ...)
            local reply = table.pack(coroutine.yield("__asterune_remote_invoke", callId))
            if reply[1] then
                return table.unpack(reply, 2, reply.n)
            end
            error(reply[2] or "RemoteFunction: the invocation target could not be reached", 0)
        end
    "#;
    let invoke_server: Function = lua
        .load(template)
        .set_name("=remote_invoke_server")
        .into_function()?
        .call(enqueue_server)?;
    let invoke_client: Function = lua
        .load(template)
        .set_name("=remote_invoke_client")
        .into_function()?
        .call(enqueue_client)?;
    lua.set_named_registry_value("asterune_invoke_server", invoke_server)?;
    lua.set_named_registry_value("asterune_invoke_client", invoke_client)?;
    Ok(())
}

fn enqueue_remote_invoke(
    ctx: &Ctx,
    instance: &mlua::AnyUserData,
    player_id: Option<i64>,
    args: Variadic<Value>,
) -> mlua::Result<u64> {
    let method = if player_id.is_some() {
        "InvokeClient"
    } else {
        "InvokeServer"
    };
    let this = instance
        .borrow::<LuaTreeInstance>()
        .map_err(|_| mlua::Error::runtime(format!("{method} is only valid on RemoteFunction")))?;
    let is_remote_function = ctx
        .world
        .borrow()
        .node(this.id)
        .is_some_and(|node| node.class == ClassId::RemoteFunction);
    if !is_remote_function {
        return Err(mlua::Error::runtime(format!(
            "{method} is only valid on RemoteFunction"
        )));
    }
    let call_id = ctx.next_call_id();
    ctx.remote_outbox.borrow_mut().push(RemoteScriptMessage {
        instance_id: this.id,
        player_id,
        to_server: player_id.is_none(),
        function: true,
        call_id,
        arguments: tree::checked_remote_arguments(ctx, this.id, args)?,
    });
    Ok(call_id)
}
