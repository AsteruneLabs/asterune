use std::collections::HashMap;

use mlua::{Function, Lua, UserData, UserDataFields, UserDataMethods, Value};

use crate::reflection::Security;
use crate::scripting::context::{Ctx, ScriptIdentity};
use crate::scripting::host::runtime::executor::outcome;
use crate::scripting::host::setup::ScriptHost;
use crate::scripting::signals::{Hub, LuaSignal, new_hub};
use crate::scripting::values::AstraArgs;
use crate::session::HttpResponse;
use crate::world::{HttpStreamEventKind, WebSocketEventKind};
use crate::world_api::{
    HttpMut, HttpRequest, HttpStreamId, Waits, WebSocketId, WebSocketRequest, WorldError,
};

impl crate::scripting::values::AstraIn for HttpRequest {
    type AstraIn = mlua::Table;

    fn from_astra_in(options: mlua::Table, _: &Ctx) -> mlua::Result<Self> {
        let url: String = options
            .get("Url")
            .map_err(|_| mlua::Error::runtime("Request needs a string Url field"))?;
        let mut headers = Vec::new();
        if let Some(table) = options.get::<Option<mlua::Table>>("Headers")? {
            for pair in table.pairs::<String, String>() {
                headers.push(pair?);
            }
        }
        let retries = options.get::<Option<f64>>("Retries")?.unwrap_or(0.0);
        if !(0.0..=10.0).contains(&retries) || retries.fract() != 0.0 {
            return Err(mlua::Error::runtime(
                "Retries is a whole number from 0 to 10",
            ));
        }
        Ok(Self {
            url,
            method: options.get::<Option<String>>("Method")?.unwrap_or_default(),
            headers,
            body: options.get("Body")?,
            timeout: options.get("Timeout")?,
            retries: retries as u8,
            allowed_hosts_only: false,
        })
    }
}

impl crate::scripting::values::AstraIn for WebSocketRequest {
    type AstraIn = Value;

    fn from_astra_in(options: Value, _: &Ctx) -> mlua::Result<Self> {
        let options = match options {
            Value::String(url) => return Ok(Self::new(url.to_str()?.to_owned())),
            Value::Table(options) => options,
            _ => {
                return Err(mlua::Error::runtime(
                    "WebSocket takes a URL or { Url = ... }",
                ));
            }
        };
        let url: String = options
            .get("Url")
            .map_err(|_| mlua::Error::runtime("WebSocket needs a string Url field"))?;
        let mut request = Self::new(url);
        if let Some(table) = options.get::<Option<mlua::Table>>("Headers")? {
            for pair in table.pairs::<String, String>() {
                request.headers.push(pair?);
            }
        }
        if let Some(table) = options.get::<Option<mlua::Table>>("Protocols")? {
            for protocol in table.sequence_values::<String>() {
                request.protocols.push(protocol?);
            }
        }
        Ok(request)
    }
}

macro_rules! astra_http_member {
    ($lua:ident, $ctx:ident; method_yields $name:literal, $call:expr, ($($arg:ty,)*), $ret:ty) => {{
        let start_ctx = $ctx.clone();
        let start = $lua.create_function(
            move |lua, (service, astra): (mlua::AnyUserData, <($($arg,)*) as AstraArgs>::Astra)| {
                let service = service
                    .borrow::<crate::scripting::services::object::LuaServiceObject>()
                    .map_err(|_| mlua::Error::runtime("Request is Http's"))?
                    .id;
                let mut args = <($($arg,)*) as AstraArgs>::from_astra(astra, &start_ctx)?;
                let identity = start_ctx.identity();
                if !matches!(identity, ScriptIdentity::EngineInternal)
                    && !identity.can_access(Security::Server)
                {
                    args.0.allowed_hosts_only =
                        crate::scripting::system::client_http(lua, &start_ctx, &args.0.url, concat!("Http:", $name))?;
                }
                let mut world = start_ctx.world.borrow_mut();
                let call = if matches!(identity, ScriptIdentity::EngineInternal) {
                    crate::world_api::request_http(&mut world, args.0, false)
                } else {
                    let call: fn(&mut HttpMut<'_>, ($($arg,)*)) -> Result<Waits<$ret>, WorldError> = $call;
                    call(&mut HttpMut::unchecked(&mut world, service), args).map(|waits| waits.value)
                };
                call.map_err(|error| match error {
                    WorldError::Refused { reason, .. } => mlua::Error::runtime(reason),
                    other => mlua::Error::runtime(other.to_string()),
                })
            },
        )?;
        let function: Function = $lua
            .load(
                r#"
                local start = ...
                return function(service, options)
                    local callId = start(service, options)
                    local reply = table.pack(coroutine.yield("__asterune_http_request", callId))
                    if reply[1] then return reply[2] end
                    error(reply[2] or "the HTTP request failed", 0)
                end
                "#,
            )
            .set_name(concat!("=", $name))
            .into_function()?
            .call::<Function>(start)?;
        $lua.set_named_registry_value("asterune_http_request", function)?;
    }};
    ($lua:ident, $ctx:ident; method $name:literal, $call:expr, ($($arg:ty,)*), $ret:ty) => {{
        let call_ctx = $ctx.clone();
        let function = $lua.create_function(
            move |lua, (service, astra): (mlua::AnyUserData, <($($arg,)*) as AstraArgs>::Astra)| {
                let service = service
                    .borrow::<crate::scripting::services::object::LuaServiceObject>()
                    .map_err(|_| mlua::Error::runtime(concat!($name, " is Http's")))?
                    .id;
                let mut args = <($($arg,)*) as AstraArgs>::from_astra(astra, &call_ctx)?;
                if !call_ctx.identity().can_access(Security::Server) {
                    args.0.allowed_hosts_only =
                        crate::scripting::system::client_http(lua, &call_ctx, &args.0.url, concat!("Http:", $name))?;
                }
                let call: fn(&mut HttpMut<'_>, ($($arg,)*)) -> Result<$ret, WorldError> = $call;
                let made = {
                    let mut world = call_ctx.world.borrow_mut();
                    call(&mut HttpMut::unchecked(&mut world, service), args)
                };
                made.map(|made| HttpObject::from(made).into_astra(&call_ctx))
                    .map_err(|error| match error {
                        WorldError::Refused { reason, .. } => mlua::Error::runtime(reason),
                        other => mlua::Error::runtime(other.to_string()),
                    })
            },
        )?;
        $lua.set_named_registry_value(concat!("asterune_http_", $name), function)?;
    }};
}

enum HttpObject {
    Stream(u64),
    Socket(u64),
}

impl From<HttpStreamId> for HttpObject {
    fn from(id: HttpStreamId) -> Self {
        Self::Stream(id.0)
    }
}

impl From<WebSocketId> for HttpObject {
    fn from(id: WebSocketId) -> Self {
        Self::Socket(id.0)
    }
}

impl HttpObject {
    fn into_astra(self, ctx: &Ctx) -> HttpHandle {
        let mut objects = ctx.http_objects.borrow_mut();
        match self {
            Self::Stream(call) => {
                let hubs = objects.streams.entry(call).or_default().clone();
                HttpHandle::Stream(LuaHttpStream {
                    ctx: ctx.clone(),
                    call,
                    hubs,
                })
            }
            Self::Socket(call) => {
                let hubs = objects.sockets.entry(call).or_default().clone();
                HttpHandle::Socket(LuaWebSocket {
                    ctx: ctx.clone(),
                    call,
                    hubs,
                })
            }
        }
    }
}

enum HttpHandle {
    Stream(LuaHttpStream),
    Socket(LuaWebSocket),
}

impl mlua::IntoLua for HttpHandle {
    fn into_lua(self, lua: &Lua) -> mlua::Result<Value> {
        match self {
            Self::Stream(stream) => stream.into_lua(lua),
            Self::Socket(socket) => socket.into_lua(lua),
        }
    }
}

#[derive(Clone)]
pub(crate) struct StreamHubs {
    opened: Hub,
    received: Hub,
    server_event: Hub,
    finished: Hub,
}

impl Default for StreamHubs {
    fn default() -> Self {
        Self {
            opened: new_hub(),
            received: new_hub(),
            server_event: new_hub(),
            finished: new_hub(),
        }
    }
}

#[derive(Clone)]
pub(crate) struct SocketHubs {
    opened: Hub,
    message: Hub,
    closed: Hub,
}

impl Default for SocketHubs {
    fn default() -> Self {
        Self {
            opened: new_hub(),
            message: new_hub(),
            closed: new_hub(),
        }
    }
}

#[derive(Default)]
pub(crate) struct HttpObjects {
    streams: HashMap<u64, StreamHubs>,
    sockets: HashMap<u64, SocketHubs>,
}

pub(crate) struct LuaHttpStream {
    ctx: Ctx,
    call: u64,
    hubs: StreamHubs,
}

pub(crate) struct LuaWebSocket {
    ctx: Ctx,
    call: u64,
    hubs: SocketHubs,
}

fn call_status(ctx: &Ctx, call: u64) -> &'static str {
    ctx.world
        .borrow()
        .http_call(call)
        .map_or("Finished", |state| state.status.name())
}

impl UserData for LuaHttpStream {
    fn add_fields<F: UserDataFields<Self>>(fields: &mut F) {
        fields.add_meta_field("__type", "HttpStream");
        fields.add_field_method_get("Url", |_, this| {
            Ok(this
                .ctx
                .world
                .borrow()
                .http_call(this.call)
                .map(|state| state.url.clone()))
        });
        fields.add_field_method_get("Status", |_, this| Ok(call_status(&this.ctx, this.call)));
        fields.add_field_method_get("StatusCode", |_, this| {
            Ok(this
                .ctx
                .world
                .borrow()
                .http_call(this.call)
                .and_then(|state| state.response.as_ref().map(|head| head.status_code)))
        });
        fields.add_field_method_get("Opened", |_, this| {
            Ok(LuaSignal {
                hub: this.hubs.opened.clone(),
            })
        });
        fields.add_field_method_get("Received", |_, this| {
            Ok(LuaSignal {
                hub: this.hubs.received.clone(),
            })
        });
        fields.add_field_method_get("ServerEvent", |_, this| {
            Ok(LuaSignal {
                hub: this.hubs.server_event.clone(),
            })
        });
        fields.add_field_method_get("Finished", |_, this| {
            Ok(LuaSignal {
                hub: this.hubs.finished.clone(),
            })
        });
    }

    fn add_methods<M: UserDataMethods<Self>>(methods: &mut M) {
        methods.add_method("Cancel", |_, this, ()| {
            Ok(this.ctx.world.borrow_mut().cancel_http(this.call))
        });
    }
}

impl UserData for LuaWebSocket {
    fn add_fields<F: UserDataFields<Self>>(fields: &mut F) {
        fields.add_meta_field("__type", "WebSocket");
        fields.add_field_method_get("Url", |_, this| {
            Ok(this
                .ctx
                .world
                .borrow()
                .http_call(this.call)
                .map(|state| state.url.clone()))
        });
        fields.add_field_method_get("Status", |_, this| Ok(call_status(&this.ctx, this.call)));
        fields.add_field_method_get("Protocol", |_, this| {
            Ok(this
                .ctx
                .world
                .borrow()
                .http_call(this.call)
                .and_then(|state| state.protocol.clone()))
        });
        fields.add_field_method_get("Opened", |_, this| {
            Ok(LuaSignal {
                hub: this.hubs.opened.clone(),
            })
        });
        fields.add_field_method_get("MessageReceived", |_, this| {
            Ok(LuaSignal {
                hub: this.hubs.message.clone(),
            })
        });
        fields.add_field_method_get("Closed", |_, this| {
            Ok(LuaSignal {
                hub: this.hubs.closed.clone(),
            })
        });
    }

    fn add_methods<M: UserDataMethods<Self>>(methods: &mut M) {
        methods.add_method("Send", |_, this, text: mlua::String| {
            let message = match text.to_str() {
                Ok(text) => crate::session::SocketMessage::Text(text.to_owned()),
                Err(_) => crate::session::SocketMessage::Binary(text.as_bytes().to_vec()),
            };
            this.ctx
                .world
                .borrow_mut()
                .send_web_socket(this.call, message)
                .map_err(mlua::Error::runtime)
        });
        methods.add_method(
            "Close",
            |_, this, (code, reason): (Option<u16>, Option<String>)| {
                let code = code.unwrap_or(1000);
                if !(code == 1000 || (3000..=4999).contains(&code)) {
                    return Err(mlua::Error::runtime(
                        "a WebSocket closes with 1000 or a code from 3000 to 4999",
                    ));
                }
                this.ctx.world.borrow_mut().close_web_socket(
                    this.call,
                    code,
                    reason.as_deref().unwrap_or(""),
                );
                Ok(())
            },
        );
    }
}

pub(super) fn install_http_service(lua: &Lua, ctx: &Ctx) -> mlua::Result<()> {
    crate::world_api::http_service_requests!(astra_http_member, lua, ctx);
    Ok(())
}

fn head_table(lua: &Lua, response: &HttpResponse) -> mlua::Result<mlua::Table> {
    let table = build_http_response(lua, response)?;
    table.set("Body", Value::Nil)?;
    Ok(table)
}

impl ScriptHost {
    pub fn dispatch_http_events(&self) {
        let lua = &self.lua;
        let ctx = &self.ctx;
        let streams: Vec<crate::world::HttpStreamEvent> = {
            let world = ctx.world.borrow();
            let log = world.http_stream_events();
            let events = log.since(ctx.http_stream_cursor.get()).cloned().collect();
            ctx.http_stream_cursor.set(log.end());
            events
        };
        for event in streams {
            let Some(hubs) = ctx.http_objects.borrow().streams.get(&event.call).cloned() else {
                continue;
            };
            let fired: mlua::Result<()> = (|| {
                match event.kind {
                    HttpStreamEventKind::Opened(head) => {
                        ctx.fire_from(lua, &hubs.opened, &[Value::Table(head_table(lua, &head)?)]);
                    }
                    HttpStreamEventKind::Received(text) => {
                        ctx.fire_from(
                            lua,
                            &hubs.received,
                            &[Value::String(lua.create_string(&text)?)],
                        );
                    }
                    HttpStreamEventKind::ServerEvent(sse) => {
                        let table = lua.create_table()?;
                        table.set("Event", sse.event)?;
                        table.set("Data", sse.data)?;
                        table.set("Id", sse.id)?;
                        ctx.fire_from(lua, &hubs.server_event, &[Value::Table(table)]);
                    }
                    HttpStreamEventKind::Finished(result) => {
                        ctx.http_objects.borrow_mut().streams.remove(&event.call);
                        let error = match result {
                            Ok(()) => Value::Nil,
                            Err(why) => Value::String(lua.create_string(&why)?),
                        };
                        ctx.fire_from(
                            lua,
                            &hubs.finished,
                            &[Value::Boolean(error.is_nil()), error],
                        );
                    }
                }
                Ok(())
            })();
            if let Err(error) = fired {
                tracing::warn!(target: "scripts", "an HttpStream's event was lost: {error}");
            }
        }
        let sockets: Vec<crate::world::WebSocketEvent> = {
            let world = ctx.world.borrow();
            let log = world.web_socket_events();
            let events = log.since(ctx.web_socket_cursor.get()).cloned().collect();
            ctx.web_socket_cursor.set(log.end());
            events
        };
        for event in sockets {
            let Some(hubs) = ctx.http_objects.borrow().sockets.get(&event.call).cloned() else {
                continue;
            };
            let fired: mlua::Result<()> = (|| {
                match event.kind {
                    WebSocketEventKind::Opened { protocol } => {
                        let protocol = match protocol {
                            Some(protocol) => Value::String(lua.create_string(&protocol)?),
                            None => Value::Nil,
                        };
                        ctx.fire_from(lua, &hubs.opened, &[protocol]);
                    }
                    WebSocketEventKind::Message(message) => {
                        let (data, binary) = match &message {
                            crate::session::SocketMessage::Text(text) => {
                                (lua.create_string(text)?, false)
                            }
                            crate::session::SocketMessage::Binary(bytes) => {
                                (lua.create_string(bytes)?, true)
                            }
                        };
                        ctx.fire_from(
                            lua,
                            &hubs.message,
                            &[Value::String(data), Value::Boolean(binary)],
                        );
                    }
                    WebSocketEventKind::Closed { code, reason } => {
                        ctx.http_objects.borrow_mut().sockets.remove(&event.call);
                        ctx.fire_from(
                            lua,
                            &hubs.closed,
                            &[
                                Value::Integer(i32::from(code)),
                                Value::String(lua.create_string(&reason)?),
                            ],
                        );
                    }
                }
                Ok(())
            })();
            if let Err(error) = fired {
                tracing::warn!(target: "scripts", "a WebSocket's event was lost: {error}");
            }
        }
    }

    pub fn resume_http_requests(&self) {
        let answers: Vec<crate::world::HttpResult> = {
            let world = self.ctx.world.borrow();
            let log = world.http_results();
            let answers = log.since(self.ctx.http_cursor.get()).cloned().collect();
            self.ctx.http_cursor.set(log.end());
            answers
        };
        for answer in answers {
            let Some(thread) = self.ctx.pending_http.borrow_mut().remove(&answer.call) else {
                continue;
            };
            self.resume_in(thread, |vm| {
                outcome(
                    vm,
                    answer.result.and_then(|response| {
                        build_http_response(vm, &response)
                            .map(Value::Table)
                            .map_err(|error| error.to_string())
                    }),
                )
            });
        }
    }
}

fn build_http_response(lua: &Lua, response: &HttpResponse) -> mlua::Result<mlua::Table> {
    let table = lua.create_table()?;
    table.set("Success", (200..300).contains(&response.status_code))?;
    table.set("StatusCode", response.status_code)?;
    table.set("StatusMessage", response.status_message.clone())?;
    let headers = lua.create_table()?;
    for (key, value) in &response.headers {
        headers.set(key.clone(), value.clone())?;
    }
    table.set("Headers", headers)?;
    table.set("Body", response.body.clone())?;
    Ok(table)
}
