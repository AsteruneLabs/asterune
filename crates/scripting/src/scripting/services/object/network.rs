use mlua::{Lua, UserDataFields, UserDataMethods};

use crate::instance::ClassId;
use crate::scripting::services::object::LuaServiceObject;
use crate::world_api::{NetworkConnection, NetworkStats};

pub(super) const ALL: &[ClassId] = &[ClassId::Network];
pub(super) const LISTENING: &[ClassId] = ALL;
pub(super) const JOINING: &[ClassId] = ALL;
pub(super) const SESSION: &[ClassId] = ALL;

macro_rules! astra_network {
    ($fields:ident, $classes:expr; property_read "IsServer", $get:path) => {
        $fields.add_field_method_get("IsServer", move |_, this| Ok(this.ctx.is_server()));
    };
    ($fields:ident, $classes:expr; property_read "IsClient", $get:path) => {
        $fields.add_field_method_get("IsClient", move |_, this| Ok(this.ctx.is_client()));
    };
    ($fields:ident, $classes:expr; property_read $name:literal, $get:path) => {
        $fields.add_field_method_get($name, move |lua, this| {
            this.only_one_of($classes, $name)?;
            let value = {
                let world = this.ctx.world.borrow();
                let view = crate::world_api::NetworkRef::unchecked(&world);
                $get(&view)
            };
            crate::scripting::values::AstraOut::to_astra_out(value, lua, &this.ctx)
        });
    };
    ($fields:ident, $classes:expr; event $name:literal, $decode:path, $event:ty, ($($arg:ty,)*)) => {
        $fields.add_field_method_get($name, move |_, this| {
            this.only_one_of($classes, $name)?;
            Ok(crate::scripting::signals::LuaSignal {
                hub: crate::scripting::instances::tree::instance_hub(&this.ctx, this.id, $name),
            })
        });
    };
    ($fields:ident, $classes:expr; property $($rest:tt)*) => {};
    ($fields:ident, $classes:expr; method $($rest:tt)*) => {};
    ($fields:ident, $classes:expr; method_read $($rest:tt)*) => {};
}

macro_rules! astra_network_method {
    ($methods:ident, $classes:expr; method_read $name:literal, $call:expr, ($($arg:ty,)*), $ret:ty) => {
        $methods.add_method($name, |lua, this, astra: <($($arg,)*) as crate::scripting::values::AstraArgs>::Astra| {
            this.only_one_of($classes, $name)?;
            let args = <($($arg,)*) as crate::scripting::values::AstraArgs>::from_astra(astra, &this.ctx)?;
            let call: fn(&mut crate::world_api::NetworkRef<'_>, ($($arg,)*)) -> Result<$ret, crate::world_api::WorldError> = $call;
            let returned: $ret = {
                let world = this.ctx.world.borrow();
                let mut view = crate::world_api::NetworkRef::unchecked(&world);
                call(&mut view, args)
                    .map_err(|error| crate::scripting::view_members::method_refused($name, error))?
            };
            crate::scripting::values::AstraReturn::to_astra_return(returned, lua, &this.ctx)
        });
    };
    ($methods:ident, $classes:expr; property $($rest:tt)*) => {};
    ($methods:ident, $classes:expr; property_read $($rest:tt)*) => {};
    ($methods:ident, $classes:expr; event $($rest:tt)*) => {};
    ($methods:ident, $classes:expr; method $($rest:tt)*) => {};
}

pub(in crate::scripting::services) fn add_network_service_fields<
    F: UserDataFields<LuaServiceObject>,
>(
    fields: &mut F,
) {
    use crate::world_api::NetworkRef;
    crate::world_api::network_service_traffic!(astra_network, fields, ALL);
    crate::world_api::network_service_listening!(astra_network, fields, LISTENING);
    crate::world_api::network_service_joining!(astra_network, fields, JOINING);
    crate::world_api::network_service_session!(astra_network, fields, SESSION);
}

pub(super) fn add_network_service_methods<M: UserDataMethods<LuaServiceObject>>(methods: &mut M) {
    use crate::world_api::NetworkRef;
    crate::world_api::network_service_traffic!(astra_network_method, methods, ALL);
    crate::world_api::network_service_listening!(astra_network_method, methods, LISTENING);
    crate::world_api::network_service_session!(astra_network_method, methods, SESSION);
}

fn connection_table(lua: &Lua, connection: NetworkConnection) -> mlua::Result<mlua::Table> {
    let table = lua.create_table()?;
    table.set("Peer", connection.peer)?;
    table.set("PlayerId", connection.player.map(|player| player.0))?;
    table.set("SentBytes", connection.sent_bytes)?;
    table.set("ReceivedBytes", connection.received_bytes)?;
    table.set("Ping", connection.ping)?;
    table.set("PacketLoss", connection.packet_loss)?;
    table.set("Jitter", connection.jitter)?;
    table.set("Retransmissions", connection.retransmissions)?;
    Ok(table)
}

impl crate::scripting::values::AstraOut for Vec<NetworkConnection> {
    type Out = mlua::Table;

    fn to_astra_out(
        self,
        lua: &Lua,
        _: &crate::scripting::context::Ctx,
    ) -> mlua::Result<mlua::Table> {
        let list = lua.create_table_with_capacity(self.len(), 0)?;
        for connection in self {
            list.push(connection_table(lua, connection)?)?;
        }
        Ok(list)
    }
}

impl crate::scripting::values::AstraOut for NetworkStats {
    type Out = mlua::Table;

    fn to_astra_out(
        self,
        lua: &Lua,
        _: &crate::scripting::context::Ctx,
    ) -> mlua::Result<mlua::Table> {
        let table = lua.create_table()?;
        table.set("Connected", self.connected)?;
        table.set("ClientCount", self.client_count)?;
        table.set("Port", self.port)?;
        table.set("SentBytes", self.sent_bytes)?;
        table.set("ReceivedBytes", self.received_bytes)?;
        table.set("Ping", self.ping)?;
        table.set("PacketLoss", self.packet_loss)?;
        table.set("Jitter", self.jitter)?;
        table.set("Retransmissions", self.retransmissions)?;
        table.set("Mode", self.mode)?;
        table.set("Transport", self.transport)?;
        table.set("ServerTime", self.server_time)?;
        table.set("ServerTickRate", self.server_tick_rate)?;
        Ok(table)
    }
}
