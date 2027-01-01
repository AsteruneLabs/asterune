use std::collections::HashMap;

use mlua::{AnyUserData, Lua, Table, UserData, UserDataFields, UserDataMethods, Value};

use super::{Capability, Shape, bytes_arg, refused, require, runtime, service_of, start_call};
use crate::instance::ClassId;
use crate::providers::sockets::Received;
use crate::scripting::context::Ctx;
use crate::scripting::host::setup::ScriptHost;
use crate::scripting::signals::{Hub, LuaSignal, new_hub};

#[derive(Default)]
pub(crate) struct SocketObjects {
    hubs: HashMap<u64, SocketHubs>,
    cursor: u64,
}

#[derive(Clone)]
struct SocketHubs {
    received: Hub,
    closed: Hub,
}

fn hubs(ctx: &Ctx, socket: u64) -> SocketHubs {
    ctx.system_calls
        .borrow_mut()
        .sockets
        .hubs
        .entry(socket)
        .or_insert_with(|| SocketHubs {
            received: new_hub(),
            closed: new_hub(),
        })
        .clone()
}

fn port_arg(port: f64, member: &str) -> mlua::Result<u16> {
    if port.fract() == 0.0 && (0.0..=65535.0).contains(&port) {
        Ok(port as u16)
    } else {
        Err(runtime(format!(
            "{member}: a port is a whole number from 0 to 65535"
        )))
    }
}

pub(crate) struct LuaUdpSocket {
    ctx: Ctx,
    socket: u64,
    hubs: SocketHubs,
}

pub(crate) struct LuaTcpSocket {
    ctx: Ctx,
    socket: u64,
    hubs: SocketHubs,
}

impl UserData for LuaUdpSocket {
    fn add_fields<F: UserDataFields<Self>>(fields: &mut F) {
        fields.add_meta_field("__type", "UdpSocket");
        fields.add_field_method_get("Port", |_, this| {
            Ok(this.ctx.world.borrow().udp_port(this.socket))
        });
        fields.add_field_method_get("Received", |_, this| {
            Ok(LuaSignal {
                hub: this.hubs.received.clone(),
            })
        });
    }

    fn add_methods<M: UserDataMethods<Self>>(methods: &mut M) {
        methods.add_method(
            "Send",
            |lua, this, (host, port, data): (String, f64, Value)| {
                require(lua, &this.ctx, Capability::Sockets, "UdpSocket:Send")?;
                let port = port_arg(port, "UdpSocket:Send")?;
                let data = bytes_arg(&data, "UdpSocket:Send")?;
                this.ctx
                    .world
                    .borrow_mut()
                    .udp_send(this.socket, &host, port, &data)
                    .map_err(refused)
            },
        );
        methods.add_method("Broadcast", |lua, this, (port, data): (f64, Value)| {
            require(lua, &this.ctx, Capability::Sockets, "UdpSocket:Broadcast")?;
            let port = port_arg(port, "UdpSocket:Broadcast")?;
            let data = bytes_arg(&data, "UdpSocket:Broadcast")?;
            this.ctx
                .world
                .borrow_mut()
                .udp_broadcast(this.socket, port, &data)
                .map_err(refused)
        });
        methods.add_method("Close", |_, this, ()| {
            this.ctx
                .system_calls
                .borrow_mut()
                .sockets
                .hubs
                .remove(&this.socket);
            Ok(this.ctx.world.borrow_mut().close_socket(this.socket))
        });
    }
}

impl UserData for LuaTcpSocket {
    fn add_fields<F: UserDataFields<Self>>(fields: &mut F) {
        fields.add_meta_field("__type", "TcpSocket");
        fields.add_field_method_get("Peer", |_, this| {
            Ok(this.ctx.world.borrow().tcp_peer(this.socket))
        });
        fields.add_field_method_get("Connected", |_, this| {
            Ok(this.ctx.world.borrow().socket_open(this.socket))
        });
        fields.add_field_method_get("Received", |_, this| {
            Ok(LuaSignal {
                hub: this.hubs.received.clone(),
            })
        });
        fields.add_field_method_get("Closed", |_, this| {
            Ok(LuaSignal {
                hub: this.hubs.closed.clone(),
            })
        });
    }

    fn add_methods<M: UserDataMethods<Self>>(methods: &mut M) {
        methods.add_method("Send", |lua, this, data: Value| {
            require(lua, &this.ctx, Capability::Sockets, "TcpSocket:Send")?;
            let data = bytes_arg(&data, "TcpSocket:Send")?;
            this.ctx
                .world
                .borrow_mut()
                .tcp_send(this.socket, &data)
                .map_err(refused)
        });
        methods.add_method("Close", |_, this, ()| {
            this.ctx
                .system_calls
                .borrow_mut()
                .sockets
                .hubs
                .remove(&this.socket);
            Ok(this.ctx.world.borrow_mut().close_socket(this.socket))
        });
    }
}

pub(super) fn tcp_socket(ctx: &Ctx, socket: u64) -> LuaTcpSocket {
    LuaTcpSocket {
        ctx: ctx.clone(),
        socket,
        hubs: hubs(ctx, socket),
    }
}

pub(super) fn bind_udp(
    lua: &Lua,
    ctx: &Ctx,
    port: Option<f64>,
    options: Option<Table>,
) -> mlua::Result<LuaUdpSocket> {
    let ctx = ctx.clone();
    require(lua, &ctx, Capability::Sockets, "Sockets:BindUdp")?;
    let port = port_arg(port.unwrap_or(0.0), "Sockets:BindUdp")?;
    let broadcast = match options {
        Some(options) => options.get::<Option<bool>>("Broadcast")?.unwrap_or(false),
        None => false,
    };
    let socket = ctx
        .world
        .borrow_mut()
        .bind_udp(port, broadcast)
        .map_err(refused)?;
    Ok(LuaUdpSocket {
        hubs: hubs(&ctx, socket),
        ctx,
        socket,
    })
}

pub(super) fn connect_tcp(
    lua: &Lua,
    service: &AnyUserData,
    host: String,
    port: f64,
    options: Option<Table>,
) -> mlua::Result<u64> {
    let (ctx, _) = service_of(service, ClassId::Sockets, "Sockets:ConnectTcpAsync")?;
    require(lua, &ctx, Capability::Sockets, "Sockets:ConnectTcpAsync")?;
    let port = port_arg(port, "Sockets:ConnectTcpAsync")?;
    let timeout = match options {
        Some(options) => options.get::<Option<f64>>("Timeout")?.unwrap_or(10.0),
        None => 10.0,
    };
    if !(timeout.is_finite() && timeout > 0.0) {
        return Err(runtime(
            "Sockets:ConnectTcpAsync: Timeout is a number of seconds above 0",
        ));
    }
    let call = ctx
        .world
        .borrow_mut()
        .connect_tcp(
            &host,
            port,
            asterune_platform::time::Duration::from_secs_f64(timeout.min(600.0)),
        )
        .map_err(refused)?;
    Ok(start_call(&ctx, call, Shape::Plain))
}

impl ScriptHost {
    pub(super) fn dispatch_socket_events(&self) {
        let ctx = &self.ctx;
        let lua = &self.lua;
        let events: Vec<crate::world::SocketEvent> = {
            let world = ctx.world.borrow();
            let log = world.socket_events();
            let mut calls = ctx.system_calls.borrow_mut();
            let events = log.since(calls.sockets.cursor).cloned().collect();
            calls.sockets.cursor = log.end();
            events
        };
        for event in events {
            let Some(hubs) = ctx
                .system_calls
                .borrow()
                .sockets
                .hubs
                .get(&event.socket)
                .cloned()
            else {
                continue;
            };
            let fired: mlua::Result<()> = (|| {
                match event.received {
                    Received::Datagram(data, host, port) => ctx.fire_from(
                        lua,
                        &hubs.received,
                        &[
                            Value::String(lua.create_string(&data)?),
                            Value::String(lua.create_string(&host)?),
                            Value::Number(f64::from(port)),
                        ],
                    ),
                    Received::Data(data) => {
                        ctx.fire_from(
                            lua,
                            &hubs.received,
                            &[Value::String(lua.create_string(&data)?)],
                        );
                    }
                    Received::Closed(error) => {
                        ctx.system_calls
                            .borrow_mut()
                            .sockets
                            .hubs
                            .remove(&event.socket);
                        let error = match error {
                            Some(why) => Value::String(lua.create_string(&why)?),
                            None => Value::Nil,
                        };
                        ctx.fire_from(lua, &hubs.closed, &[error]);
                    }
                }
                Ok(())
            })();
            if let Err(error) = fired {
                tracing::warn!("A socket's event could not reach its script: {error}");
            }
        }
    }
}
