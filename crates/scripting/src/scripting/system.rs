use std::collections::HashMap;
use std::io::SeekFrom;

mod sockets;
pub(crate) use sockets::{LuaTcpSocket, LuaUdpSocket};

use std::collections::HashSet;

use mlua::{
    AnyUserData, Function, IntoLua, Lua, MetaMethod, Table, UserData, UserDataFields,
    UserDataMethods, Value, Variadic,
};

use crate::capabilities::{Capability, ShippedScripts, Tier, script_hash};
use crate::instance::ClassId;
use crate::providers::files::{FileInfo, FileLocation, FileRoot, OpenMode};
use crate::providers::system::{PickFilter, PickRequest, ProcessOutput, ProcessRequest};
use crate::scripting::context::{Ctx, ScriptIdentity, VmThread};
use crate::scripting::host::runtime::executor::outcome;
use crate::scripting::host::setup::ScriptHost;
use crate::scripting::instances::tree::instance_hub;
use crate::scripting::services::json::{json_to_lua, lua_to_json};
use crate::scripting::services::object::LuaServiceObject;
use crate::scripting::signals::{LuaSignal, VmFunction};
use crate::world::{PickedFile, SystemValue, WindowEvent};
use crate::world_api::{OsRef, WindowMut, WindowRef, WorldError};

const MAX_WATCH_PER_FRAME: usize = 256;

#[derive(Default)]
pub(crate) struct SystemCalls {
    pub(crate) threads: HashMap<u64, VmThread>,
    shapes: HashMap<u64, Shape>,
    cursor: u64,
    watches: HashMap<u64, VmFunction>,
    change_cursor: u64,
    window_cursor: u64,
    closing: Vec<VmThread>,
    sockets: sockets::SocketObjects,
    platform_cursor: u64,
}

#[derive(Clone, Copy)]
pub(crate) enum Shape {
    Plain,
    Json,
    PickedMany,
    PickedOne,
}

fn refused(error: WorldError) -> mlua::Error {
    match error {
        WorldError::Refused { operation, reason } => {
            mlua::Error::runtime(format!("{operation}: {reason}"))
        }
        other => mlua::Error::runtime(other.to_string()),
    }
}

fn runtime(message: impl Into<String>) -> mlua::Error {
    mlua::Error::runtime(message.into())
}

pub(crate) fn note_shipped(ctx: &Ctx, source: &str, chunk: &str, authored: bool) {
    if !authored {
        return;
    }
    let chunk = chunk.trim_start_matches(['=', '@']);
    let shipped = match ctx.world.borrow().shipped_scripts() {
        ShippedScripts::All | ShippedScripts::Exported => true,
        ShippedScripts::Hashes(hashes) => hashes.contains(&script_hash(source.as_bytes())),
        ShippedScripts::Untrusted => false,
    };
    if !shipped {
        ctx.unshipped_chunks.borrow_mut().insert(chunk.to_owned());
    }
    ctx.authored_chunks.borrow_mut().insert(chunk.to_owned());
}

fn trusted(lua: &Lua, ctx: &Ctx) -> bool {
    match ctx.identity() {
        ScriptIdentity::Studio | ScriptIdentity::Plugin => true,
        ScriptIdentity::EngineInternal | ScriptIdentity::GameCore => {
            matches!(
                caller_among(lua, &ctx.authored_chunks.borrow()),
                (None, true)
            )
        }
        _ => false,
    }
}

fn caller_among(lua: &Lua, chunks: &HashSet<String>) -> (Option<String>, bool) {
    let mut any = false;
    for level in 0..256 {
        let Some(debug) = lua.inspect_stack(level) else {
            break;
        };
        let source = debug.source();
        let Some(chunk) = source.source.as_deref() else {
            continue;
        };
        let chunk = chunk.trim_start_matches(['=', '@']);
        if chunk.is_empty() || chunk == "[C]" {
            continue;
        }
        any = true;
        if chunks.contains(chunk) {
            return (Some(chunk.to_owned()), true);
        }
    }
    (None, any)
}

pub(crate) fn require(
    lua: &Lua,
    ctx: &Ctx,
    capability: Capability,
    member: &str,
) -> mlua::Result<()> {
    if trusted(lua, ctx) {
        return Ok(());
    }
    if !ctx.world.borrow().capabilities().allows(capability) {
        return Err(runtime(format!(
            "{member}: the game does not allow {} (Project Settings → Capabilities)",
            capability.name()
        )));
    }
    if capability.tier() == Tier::Shipped {
        require_shipped(lua, ctx, member, capability.name())?;
    }
    Ok(())
}

pub(crate) fn require_shipped(lua: &Lua, ctx: &Ctx, member: &str, what: &str) -> mlua::Result<()> {
    let caller = unshipped_caller(lua, ctx);
    if caller.is_some()
        && matches!(
            ctx.world.borrow().shipped_scripts(),
            ShippedScripts::Untrusted
        )
    {
        return Err(runtime(format!(
            "{member}: this project is not trusted on this computer, so its scripts may not use {what} (Project Settings → Capabilities → Trust this project)"
        )));
    }
    match caller {
        None => Ok(()),
        Some(Some(chunk)) => Err(runtime(format!(
            "{member}: {chunk} is not code the game shipped, and only shipped code may use {what}"
        ))),
        Some(None) => Err(runtime(format!(
            "{member}: only shipped code may use {what}, and no script is calling"
        ))),
    }
}

fn unshipped_caller(lua: &Lua, ctx: &Ctx) -> Option<Option<String>> {
    if trusted(lua, ctx) {
        return None;
    }
    let caller = caller_among(lua, &ctx.unshipped_chunks.borrow());
    match ctx.world.borrow().shipped_scripts() {
        ShippedScripts::All | ShippedScripts::Exported => return None,
        ShippedScripts::Untrusted => return Some(caller.0),
        ShippedScripts::Hashes(_) => {}
    }
    match caller {
        (Some(chunk), _) => Some(Some(chunk)),
        (None, true) => None,
        (None, false) => Some(None),
    }
}

fn url_host(url: &str) -> Option<String> {
    let (_, rest) = url.split_once("://")?;
    let authority = rest.split(['/', '?', '#']).next()?;
    let authority = authority
        .rsplit_once('@')
        .map_or(authority, |(_, host)| host);
    let host = match authority.strip_prefix('[') {
        Some(bracketed) => bracketed.split(']').next()?,
        None => authority.split(':').next()?,
    };
    (!host.is_empty()).then(|| host.to_ascii_lowercase())
}

/// A client script's HTTP call to `url` (`ClientHttp`): whether it must be
/// kept to the game's allowed hosts (redirects too). Code the game shipped
/// may call any host; other code only the allowed ones.
pub(crate) fn client_http(lua: &Lua, ctx: &Ctx, url: &str, member: &str) -> mlua::Result<bool> {
    require(lua, ctx, Capability::ClientHttp, member)?;
    let Some(caller) = unshipped_caller(lua, ctx) else {
        return Ok(false);
    };
    let listed =
        url_host(url).is_some_and(|host| ctx.world.borrow().capabilities().host_allowed(&host));
    if listed {
        return Ok(true);
    }
    let host = url_host(url).unwrap_or_else(|| url.to_owned());
    Err(runtime(match caller {
        Some(chunk) => format!(
            "{member}: {host} is not one of the game's allowed hosts, and {chunk} is not code the game shipped (Project Settings → Capabilities → Allowed hosts)"
        ),
        None => format!(
            "{member}: {host} is not one of the game's allowed hosts, and no shipped script is calling"
        ),
    }))
}

pub(crate) fn start_call(ctx: &Ctx, call: u64, shape: Shape) -> u64 {
    ctx.system_calls.borrow_mut().shapes.insert(call, shape);
    call
}

pub(crate) fn yielding(lua: &Lua, name: &str, start: Function) -> mlua::Result<Function> {
    lua.load(
        r#"
        local start = ...
        return function(...)
            local callId = start(...)
            local reply = table.pack(coroutine.yield("__asterune_system_call", callId))
            if reply[1] then return reply[2] end
            error(reply[2], 2)
        end
        "#,
    )
    .set_name(format!("={name}"))
    .into_function()?
    .call(start)
}

fn info_table(lua: &Lua, info: &FileInfo) -> mlua::Result<Table> {
    let table = lua.create_table()?;
    table.set("Name", info.name.as_str())?;
    table.set("Path", info.path.as_str())?;
    table.set("IsFolder", info.is_folder)?;
    table.set("Size", info.size as f64)?;
    table.set("Modified", info.modified)?;
    table.set("Created", info.created)?;
    table.set("ReadOnly", info.read_only)?;
    Ok(table)
}

fn listing_table(lua: &Lua, listing: &[FileInfo]) -> mlua::Result<Table> {
    let table = lua.create_table_with_capacity(listing.len(), 0)?;
    for info in listing {
        table.raw_push(info_table(lua, info)?)?;
    }
    Ok(table)
}

fn process_table(lua: &Lua, output: &ProcessOutput) -> mlua::Result<Table> {
    let table = lua.create_table()?;
    table.set("Success", output.code == Some(0))?;
    table.set("Code", output.code)?;
    table.set("Stdout", lua.create_string(&output.stdout)?)?;
    table.set("Stderr", lua.create_string(&output.stderr)?)?;
    table.set("TimedOut", output.timed_out)?;
    Ok(table)
}

fn picked_path(ctx: &Ctx, picked: &PickedFile) -> LuaFilePath {
    LuaFilePath {
        ctx: ctx.clone(),
        at: FileLocation::Path(picked.path.clone()),
        granted: true,
    }
}

fn system_value(lua: &Lua, ctx: &Ctx, shape: Shape, value: SystemValue) -> mlua::Result<Value> {
    Ok(match value {
        SystemValue::Done => Value::Nil,
        SystemValue::Bool(value) => Value::Boolean(value),
        SystemValue::Bytes(bytes) => match shape {
            Shape::Json => {
                let json: serde_json::Value = serde_json::from_slice(&bytes)
                    .map_err(|error| runtime(format!("the file is not JSON: {error}")))?;
                json_to_lua(lua, json)?
            }
            _ => Value::String(lua.create_string(&bytes)?),
        },
        SystemValue::Text(text) => Value::String(lua.create_string(&text)?),
        SystemValue::Info(info) => match info {
            Some(info) => Value::Table(info_table(lua, &info)?),
            None => Value::Nil,
        },
        SystemValue::Listing(listing) => Value::Table(listing_table(lua, &listing)?),
        SystemValue::Picked(picked) => match shape {
            Shape::PickedOne => match picked.first() {
                Some(first) => picked_path(ctx, first).into_lua(lua)?,
                None => Value::Nil,
            },
            _ => {
                let table = lua.create_table_with_capacity(picked.len(), 0)?;
                for file in &picked {
                    table.raw_push(picked_path(ctx, file))?;
                }
                Value::Table(table)
            }
        },
        SystemValue::Process(output) => Value::Table(process_table(lua, &output)?),
        SystemValue::Socket(socket) => sockets::tcp_socket(ctx, socket).into_lua(lua)?,
        SystemValue::Native(value) => {
            crate::scripting::native_modules::from_native(lua, ctx, value)?
        }
    })
}

impl ScriptHost {
    pub fn resume_system_calls(&self) {
        let answers: Vec<crate::world::SystemResult> = {
            let world = self.ctx.world.borrow();
            let log = world.system_results();
            let mut calls = self.ctx.system_calls.borrow_mut();
            let answers = log.since(calls.cursor).cloned().collect();
            calls.cursor = log.end();
            answers
        };
        for answer in answers {
            let (thread, shape) = {
                let mut calls = self.ctx.system_calls.borrow_mut();
                let shape = calls.shapes.remove(&answer.call).unwrap_or(Shape::Plain);
                (calls.threads.remove(&answer.call), shape)
            };
            let Some(thread) = thread else { continue };
            let ctx = self.ctx.clone();
            self.resume_in(thread, |vm| {
                let result = answer.result.and_then(|value| {
                    system_value(vm, &ctx, shape, value).map_err(|error| error.to_string())
                });
                outcome(vm, result)
            });
        }
    }

    pub fn dispatch_system_events(&self) {
        self.dispatch_socket_events();
        self.dispatch_platform_events();
        let ctx = &self.ctx;
        let lua = &self.lua;
        let changes: Vec<crate::world::FileChange> = {
            let world = ctx.world.borrow();
            let log = world.file_changes();
            let mut calls = ctx.system_calls.borrow_mut();
            let changes = log
                .since(calls.change_cursor)
                .take(MAX_WATCH_PER_FRAME)
                .cloned()
                .collect::<Vec<_>>();
            calls.change_cursor += changes.len() as u64;
            if calls.change_cursor < log.end().saturating_sub(MAX_WATCH_PER_FRAME as u64 * 4) {
                calls.change_cursor = log.end();
            }
            changes
        };
        for change in changes {
            let Some(callback) = ctx
                .system_calls
                .borrow()
                .watches
                .get(&change.watch)
                .cloned()
            else {
                continue;
            };
            ctx.start_callback(&callback, "a Watch handler", |vm| {
                Ok(vec![
                    Value::String(vm.create_string(&change.path)?),
                    Value::Boolean(change.exists),
                ])
            });
        }

        let (events, service) = {
            let world = ctx.world.borrow();
            let log = world.window_events();
            let mut calls = ctx.system_calls.borrow_mut();
            let events: Vec<WindowEvent> = log.since(calls.window_cursor).cloned().collect();
            calls.window_cursor = log.end();
            (events, world.data_model.get_service(ClassId::Window))
        };
        let Some(service) = service else { return };
        for event in events {
            match &event {
                WindowEvent::FilesDropped(files) => {
                    let hub = ctx
                        .instance_events
                        .borrow()
                        .get(&(service, "FilesDropped"))
                        .cloned();
                    if let Some(hub) = hub {
                        let Ok(table) = lua.create_table() else {
                            continue;
                        };
                        for file in files {
                            let _ = table.raw_push(picked_path(ctx, file));
                        }
                        ctx.fire_from(lua, &hub, &[Value::Table(table)]);
                    }
                }
                WindowEvent::CloseRequested => {
                    let hub = ctx
                        .instance_events
                        .borrow()
                        .get(&(service, "CloseRequested"))
                        .cloned();
                    let listeners = hub
                        .map(|hub| {
                            hub.borrow()
                                .listeners
                                .iter()
                                .map(|(_, f)| f.clone())
                                .collect()
                        })
                        .unwrap_or_else(Vec::new);
                    let started: Vec<VmThread> = listeners
                        .iter()
                        .filter_map(|listener| {
                            ctx.start_callback(listener, "a CloseRequested handler", |_| {
                                Ok(Vec::new())
                            })
                        })
                        .collect();
                    ctx.system_calls.borrow_mut().closing = started;
                }
                other => ctx.fire_window_signal(lua, service, other),
            }
        }
        self.settle_close(service);
    }

    fn settle_close(&self, service: crate::instance::InstanceId) {
        let ctx = &self.ctx;
        let listeners = ctx
            .instance_events
            .borrow()
            .get(&(service, "CloseRequested"))
            .map_or(0, |hub| hub.borrow().listeners.len());
        let mut world = ctx.world.borrow_mut();
        world.set_close_listeners(listeners);
        if world.window_state().close_asked_at.is_none() {
            return;
        }
        let mut calls = ctx.system_calls.borrow_mut();
        let failed = calls
            .closing
            .iter()
            .any(|thread| thread.status() == mlua::ThreadStatus::Error);
        if failed {
            calls.closing.clear();
            world.request_quit();
            return;
        }
        calls
            .closing
            .retain(|thread| thread.status() == mlua::ThreadStatus::Resumable);
        if calls.closing.is_empty() {
            world.close_request_answered();
        }
    }
}

impl Ctx {
    fn fire_window_signal(
        &self,
        from: &Lua,
        service: crate::instance::InstanceId,
        event: &WindowEvent,
    ) {
        let mut heard: Option<(&'static str, Vec<Value>)> = None;
        macro_rules! decode_window_signal {
            ($event_ref:ident; event "CloseRequested", $($rest:tt)*) => {};
            ($event_ref:ident; event $name:literal, $decode:path, $event_ty:ty, ($($arg:ty,)*)) => {
                if heard.is_none()
                    && let Some(decoded) = $decode($event_ref)
                {
                    heard = Some((
                        $name,
                        crate::scripting::values::AstraSignalArgs::to_values(decoded, from, self),
                    ));
                }
            };
        }
        let event_ref = event;
        crate::world_api::window_signals!(decode_window_signal, event_ref);
        if let Some((name, args)) = heard {
            let hub = self.instance_events.borrow().get(&(service, name)).cloned();
            if let Some(hub) = hub {
                self.fire_from(from, &hub, &args);
            }
        }
    }
}

#[derive(Clone)]
pub(crate) struct LuaFilePath {
    ctx: Ctx,
    at: FileLocation,
    granted: bool,
}

impl LuaFilePath {
    fn root(ctx: &Ctx, root: FileRoot) -> Self {
        Self {
            ctx: ctx.clone(),
            at: FileLocation::In(root, String::new()),
            granted: false,
        }
    }

    fn capability(&self) -> Option<Capability> {
        if self.granted {
            return Some(Capability::FilePickers);
        }
        match self.at.root() {
            Some(root) => root.capability(),
            None => Some(Capability::RawFiles),
        }
    }

    fn check(&self, lua: &Lua, member: &str) -> mlua::Result<()> {
        match self.capability() {
            Some(capability) => require(lua, &self.ctx, capability, member),
            None => Ok(()),
        }
    }

    fn child(&self, path: &str) -> mlua::Result<Self> {
        let at = self.at.join(path).map_err(runtime)?;
        Ok(Self {
            ctx: self.ctx.clone(),
            at,
            granted: self.granted,
        })
    }

    fn locate(&self, path: Option<&str>) -> mlua::Result<FileLocation> {
        match path {
            None | Some("") => Ok(self.at.clone()),
            Some(path) => self.at.join(path).map_err(runtime),
        }
    }

    fn target(&self, value: &Value) -> mlua::Result<FileLocation> {
        match value {
            Value::String(path) => self.locate(Some(&path.to_str()?)),
            Value::UserData(data) => {
                let other = data.borrow::<LuaFilePath>()?;
                Ok(other.at.clone())
            }
            _ => Err(runtime("expects a path (string) or a FilePath")),
        }
    }

    fn target_check(&self, lua: &Lua, value: &Value, member: &str) -> mlua::Result<()> {
        if let Value::UserData(data) = value
            && let Ok(other) = data.borrow::<LuaFilePath>()
        {
            return other.check(lua, member);
        }
        Ok(())
    }

    fn name(&self) -> String {
        match &self.at {
            FileLocation::In(root, path) => path
                .rsplit('/')
                .next()
                .filter(|name| !name.is_empty())
                .unwrap_or(root.name())
                .to_owned(),
            FileLocation::Path(path) => path
                .file_name()
                .map(|name| name.to_string_lossy().into_owned())
                .unwrap_or_else(|| path.display().to_string()),
        }
    }

    fn parent(&self) -> Option<Self> {
        let at = match &self.at {
            FileLocation::In(_, path) if path.is_empty() => return None,
            FileLocation::In(root, path) => FileLocation::In(
                *root,
                path.rsplit_once('/')
                    .map_or("", |(parent, _)| parent)
                    .to_owned(),
            ),
            FileLocation::Path(path) => FileLocation::Path(path.parent()?.to_path_buf()),
        };
        if self.granted {
            return None;
        }
        Some(Self {
            ctx: self.ctx.clone(),
            at,
            granted: false,
        })
    }

    fn full_path(&self) -> Option<String> {
        let path = match &self.at {
            FileLocation::Path(path) => path.clone(),
            FileLocation::In(root, relative) => {
                let base = self.ctx.world.borrow().file_root_path(*root)?;
                if relative.is_empty() {
                    base
                } else {
                    base.join(relative)
                }
            }
        };
        Some(path.display().to_string())
    }
}

fn path_arg(value: Option<&Value>) -> mlua::Result<Option<String>> {
    match value {
        None | Some(Value::Nil) => Ok(None),
        Some(Value::String(text)) => Ok(Some(text.to_str()?.to_owned())),
        Some(other) => Err(runtime(format!(
            "expects a path (string), got {}",
            other.type_name()
        ))),
    }
}

fn bytes_arg(value: &Value, member: &str) -> mlua::Result<Vec<u8>> {
    match value {
        Value::String(text) => Ok(text.as_bytes().to_vec()),
        Value::Buffer(buffer) => Ok(buffer.to_vec()),
        other => Err(runtime(format!(
            "{member} expects a string or buffer to write, got {}",
            other.type_name()
        ))),
    }
}

fn write_args(
    this: &LuaFilePath,
    args: &Variadic<Value>,
    member: &str,
) -> mlua::Result<(FileLocation, Value)> {
    match args.as_slice() {
        [data] => Ok((this.at.clone(), data.clone())),
        [path, data] => Ok((this.locate(path_arg(Some(path))?.as_deref())?, data.clone())),
        _ => Err(runtime(format!("{member} expects (data) or (path, data)"))),
    }
}

fn json_bytes(value: Value, member: &str) -> mlua::Result<Vec<u8>> {
    let json = lua_to_json(value, 0)?;
    serde_json::to_vec_pretty(&json).map_err(|error| runtime(format!("{member}: {error}")))
}

const FILE_PATH: &str = "FilePath";

const MODES: [&str; 6] = ["r", "w", "a", "r+", "w+", "rw"];

impl UserData for LuaFilePath {
    fn add_fields<F: UserDataFields<Self>>(fields: &mut F) {
        fields.add_meta_field("__type", "FilePath");
        fields.add_field_method_get("Name", |_, this| Ok(this.name()));
        fields.add_field_method_get("Path", |_, this| Ok(this.at.display()));
        fields.add_field_method_get("FullPath", |_, this| Ok(this.full_path()));
        fields.add_field_method_get("Root", |_, this| Ok(this.at.root().map(|root| root.name())));
        fields.add_field_method_get("Parent", |_, this| Ok(this.parent()));
    }

    fn add_methods<M: UserDataMethods<Self>>(methods: &mut M) {
        methods.add_method("Child", |_, this, path: String| this.child(&path));

        methods.add_method("Read", |lua, this, path: Option<String>| {
            this.check(lua, "FilePath:Read")?;
            let at = this.locate(path.as_deref())?;
            let bytes = this.ctx.world.borrow().read_file(&at).map_err(refused)?;
            lua.create_string(&bytes)
        });
        methods.add_method("ReadJson", |lua, this, path: Option<String>| {
            this.check(lua, "FilePath:ReadJson")?;
            let at = this.locate(path.as_deref())?;
            let bytes = this.ctx.world.borrow().read_file(&at).map_err(refused)?;
            let json: serde_json::Value = serde_json::from_slice(&bytes).map_err(|error| {
                runtime(format!(
                    "FilePath:ReadJson: {} is not JSON: {error}",
                    at.display()
                ))
            })?;
            json_to_lua(lua, json)
        });
        for (name, append, json) in [
            ("Write", false, false),
            ("Append", true, false),
            ("WriteJson", false, true),
        ] {
            methods.add_method(name, move |lua, this, args: Variadic<Value>| {
                let member = format!("FilePath:{name}");
                this.check(lua, &member)?;
                let (at, data) = write_args(this, &args, &member)?;
                let bytes = if json {
                    json_bytes(data, &member)?
                } else {
                    bytes_arg(&data, &member)?
                };
                this.ctx
                    .world
                    .borrow_mut()
                    .write_file(&at, &bytes, append)
                    .map_err(refused)
            });
        }
        methods.add_method("GetInfo", |lua, this, path: Option<String>| {
            this.check(lua, "FilePath:GetInfo")?;
            let at = this.locate(path.as_deref())?;
            let info = this.ctx.world.borrow().file_info(&at).map_err(refused)?;
            info.map(|info| info_table(lua, &info)).transpose()
        });
        methods.add_method("Exists", |lua, this, path: Option<String>| {
            this.check(lua, "FilePath:Exists")?;
            let at = this.locate(path.as_deref())?;
            Ok(this
                .ctx
                .world
                .borrow()
                .file_info(&at)
                .map_err(refused)?
                .is_some())
        });
        methods.add_method("IsFolder", |lua, this, path: Option<String>| {
            this.check(lua, "FilePath:IsFolder")?;
            let at = this.locate(path.as_deref())?;
            let info = this.ctx.world.borrow().file_info(&at).map_err(refused)?;
            Ok(info.is_some_and(|info| info.is_folder))
        });
        methods.add_method("List", |lua, this, path: Option<String>| {
            this.check(lua, "FilePath:List")?;
            let at = this.locate(path.as_deref())?;
            let listing = this.ctx.world.borrow().list_files(&at).map_err(refused)?;
            listing_table(lua, &listing)
        });
        methods.add_method("MakeFolder", |lua, this, path: Option<String>| {
            this.check(lua, "FilePath:MakeFolder")?;
            let at = this.locate(path.as_deref())?;
            this.ctx
                .world
                .borrow_mut()
                .make_folder(&at)
                .map_err(refused)
        });
        methods.add_method(
            "Remove",
            |lua, this, (path, recursive): (Option<String>, Option<bool>)| {
                this.check(lua, "FilePath:Remove")?;
                let at = this.locate(path.as_deref())?;
                this.ctx
                    .world
                    .borrow_mut()
                    .remove_file(&at, recursive.unwrap_or(false))
                    .map_err(refused)
            },
        );
        for (name, moving) in [("Move", true), ("Copy", false)] {
            methods.add_method(name, move |lua, this, args: Variadic<Value>| {
                let member = format!("FilePath:{name}");
                this.check(lua, &member)?;
                let (from, to) = match args.as_slice() {
                    [to] => (this.at.clone(), to),
                    [from, to] => (this.locate(path_arg(Some(from))?.as_deref())?, to),
                    _ => return Err(runtime(format!("{member} expects (to) or (from, to)"))),
                };
                this.target_check(lua, to, &member)?;
                let to = this.target(to)?;
                let mut world = this.ctx.world.borrow_mut();
                if moving {
                    world.move_file(&from, &to)
                } else {
                    world.copy_file(&from, &to)
                }
                .map_err(refused)
            });
        }
        methods.add_method("Open", |lua, this, args: Variadic<Value>| {
            this.check(lua, "FilePath:Open")?;
            let (path, mode) = match args.as_slice() {
                [] => (None, None),
                [Value::String(only)] if MODES.contains(&&*only.to_str()?) => {
                    (None, Some(only.to_str()?.to_owned()))
                }
                [path] => (path_arg(Some(path))?, None),
                [path, mode, ..] => (path_arg(Some(path))?, path_arg(Some(mode))?),
            };
            let mode = match mode.as_deref() {
                None => OpenMode::Read,
                Some(text) => OpenMode::parse(text).ok_or_else(|| {
                    runtime(format!(
                        "FilePath:Open: {text} is not a mode (r, w, a, r+, w+)"
                    ))
                })?,
            };
            let at = this.locate(path.as_deref())?;
            let handle = this
                .ctx
                .world
                .borrow_mut()
                .open_file(&at, mode)
                .map_err(refused)?;
            Ok(LuaFileHandle {
                ctx: this.ctx.clone(),
                handle,
                closed: std::cell::Cell::new(false),
            })
        });
        methods.add_method("Watch", |lua, this, args: Variadic<Value>| {
            this.check(lua, "FilePath:Watch")?;
            let (path, callback) = match args.as_slice() {
                [Value::Function(callback)] => (None, callback.clone()),
                [path, Value::Function(callback)] => (path_arg(Some(path))?, callback.clone()),
                _ => {
                    return Err(runtime(
                        "FilePath:Watch expects (callback) or (path, callback)",
                    ));
                }
            };
            let at = this.locate(path.as_deref())?;
            let watch = this.ctx.world.borrow_mut().watch_file(at);
            this.ctx
                .system_calls
                .borrow_mut()
                .watches
                .insert(watch, VmFunction::from_caller(lua, callback));
            Ok(LuaFileWatch {
                ctx: this.ctx.clone(),
                watch,
            })
        });
        methods.add_meta_method(MetaMethod::Div, |_, this, path: String| this.child(&path));
        methods.add_meta_method(MetaMethod::ToString, |_, this, ()| Ok(this.at.display()));
        methods.add_meta_method(MetaMethod::Eq, |_, this, other: AnyUserData| {
            Ok(other
                .borrow::<LuaFilePath>()
                .is_ok_and(|other| other.at == this.at))
        });
        methods.add_meta_method(MetaMethod::Index, |lua, _, key: String| {
            match key.as_str() {
                "ReadAsync" => lua.named_registry_value::<Value>("asterune_files_ReadAsync"),
                "ReadJsonAsync" => {
                    lua.named_registry_value::<Value>("asterune_files_ReadJsonAsync")
                }
                "WriteAsync" => lua.named_registry_value::<Value>("asterune_files_WriteAsync"),
                "AppendAsync" => lua.named_registry_value::<Value>("asterune_files_AppendAsync"),
                "ListAsync" => lua.named_registry_value::<Value>("asterune_files_ListAsync"),
                "CopyAsync" => lua.named_registry_value::<Value>("asterune_files_CopyAsync"),
                _ => Err(crate::scripting::access::not_a_member(&key, FILE_PATH)),
            }
        });
    }
}

pub(crate) struct LuaFileHandle {
    ctx: Ctx,
    handle: u64,
    closed: std::cell::Cell<bool>,
}

impl Drop for LuaFileHandle {
    fn drop(&mut self) {
        if !self.closed.get()
            && let Some(mut world) = self.ctx.world.try_borrow_mut()
        {
            world.close_file(self.handle);
        }
    }
}

impl LuaFileHandle {
    fn with<T>(
        &self,
        use_it: impl FnOnce(&mut dyn crate::providers::files::OpenFile) -> Result<T, String>,
    ) -> mlua::Result<T> {
        if self.closed.get() {
            return Err(runtime("FileHandle: the file is closed"));
        }
        self.ctx
            .world
            .borrow()
            .with_open_file(self.handle, use_it)
            .map_err(refused)
    }
}

fn read_line(ctx: &Ctx, handle: u64) -> mlua::Result<Option<Vec<u8>>> {
    ctx.world
        .borrow()
        .with_open_file(handle, |file| {
            let mut line = Vec::new();
            loop {
                let chunk = file.read(4096)?;
                if chunk.is_empty() {
                    return Ok((!line.is_empty()).then_some(line));
                }
                if let Some(end) = chunk.iter().position(|byte| *byte == b'\n') {
                    line.extend_from_slice(&chunk[..end]);
                    let unread = (chunk.len() - end - 1) as i64;
                    if unread > 0 {
                        file.seek(SeekFrom::Current(-unread))?;
                    }
                    if line.last() == Some(&b'\r') {
                        line.pop();
                    }
                    return Ok(Some(line));
                }
                line.extend_from_slice(&chunk);
            }
        })
        .map_err(refused)
}

impl UserData for LuaFileHandle {
    fn add_fields<F: UserDataFields<Self>>(fields: &mut F) {
        fields.add_meta_field("__type", "FileHandle");
        fields.add_field_method_get("Closed", |_, this| Ok(this.closed.get()));
    }

    fn add_methods<M: UserDataMethods<Self>>(methods: &mut M) {
        methods.add_method("Read", |lua, this, count: Option<f64>| {
            let count = match count {
                Some(count) if count.is_finite() && count >= 0.0 => count as usize,
                Some(_) => return Err(runtime("FileHandle:Read expects a count of 0 or more")),
                None => crate::providers::files::READ_LIMIT as usize,
            };
            let bytes = this.with(|file| file.read(count))?;
            if bytes.is_empty() && count > 0 {
                return Ok(Value::Nil);
            }
            Ok(Value::String(lua.create_string(&bytes)?))
        });
        methods.add_method("ReadLine", |lua, this, ()| {
            if this.closed.get() {
                return Err(runtime("FileHandle: the file is closed"));
            }
            read_line(&this.ctx, this.handle)?
                .map(|line| lua.create_string(&line))
                .transpose()
        });
        methods.add_method("Lines", |lua, this, ()| {
            if this.closed.get() {
                return Err(runtime("FileHandle: the file is closed"));
            }
            let (ctx, handle) = (this.ctx.clone(), this.handle);
            lua.create_function(move |lua, ()| {
                read_line(&ctx, handle)?
                    .map(|line| lua.create_string(&line))
                    .transpose()
            })
        });
        methods.add_method("Write", |_, this, data: Value| {
            let bytes = bytes_arg(&data, "FileHandle:Write")?;
            this.with(|file| file.write(&bytes))
        });
        methods.add_method(
            "Seek",
            |_, this, (offset, from): (Option<f64>, Option<String>)| {
                let offset = offset.unwrap_or(0.0);
                if !offset.is_finite() {
                    return Err(runtime("FileHandle:Seek expects a finite offset"));
                }
                let offset = offset as i64;
                let to = match from.as_deref().unwrap_or("set") {
                    "set" => SeekFrom::Start(offset.max(0) as u64),
                    "cur" => SeekFrom::Current(offset),
                    "end" => SeekFrom::End(offset),
                    other => {
                        return Err(runtime(format!(
                            "FileHandle:Seek: {other} is not set, cur or end"
                        )));
                    }
                };
                this.with(|file| file.seek(to))
                    .map(|position| position as f64)
            },
        );
        methods.add_method("Size", |_, this, ()| {
            this.with(|file| file.size()).map(|size| size as f64)
        });
        methods.add_method("Flush", |_, this, ()| this.with(|file| file.flush()));
        methods.add_method("Close", |_, this, ()| {
            if !this.closed.replace(true) {
                this.ctx.world.borrow_mut().close_file(this.handle);
            }
            Ok(())
        });
    }
}

pub(crate) struct LuaFileWatch {
    ctx: Ctx,
    watch: u64,
}

impl UserData for LuaFileWatch {
    fn add_fields<F: UserDataFields<Self>>(fields: &mut F) {
        fields.add_meta_field("__type", "FileWatch");
    }

    fn add_methods<M: UserDataMethods<Self>>(methods: &mut M) {
        methods.add_method("Stop", |_, this, ()| {
            this.ctx
                .system_calls
                .borrow_mut()
                .watches
                .remove(&this.watch);
            Ok(this.ctx.world.borrow_mut().unwatch_file(this.watch))
        });
    }
}

fn pick_request(value: Option<Table>) -> mlua::Result<PickRequest> {
    let Some(options) = value else {
        return Ok(PickRequest::default());
    };
    let filters = match options.get::<Value>("Filters")? {
        Value::Nil => Vec::new(),
        Value::Table(filters) => filters
            .sequence_values::<String>()
            .map(|filter| filter.map(|filter| PickFilter::parse(&filter)))
            .collect::<mlua::Result<_>>()?,
        Value::String(filter) => vec![PickFilter::parse(&filter.to_str()?)],
        _ => {
            return Err(runtime(
                "Filters expects a list of patterns, like { \"Levels|*.lvl\" }",
            ));
        }
    };
    let folder = match options.get::<Value>("Folder")? {
        Value::Nil => None,
        Value::String(path) => Some(std::path::PathBuf::from(path.to_str()?.to_string())),
        Value::UserData(data) => {
            let path = data.borrow::<LuaFilePath>()?;
            path.full_path().map(std::path::PathBuf::from)
        }
        _ => return Err(runtime("Folder expects a FilePath or a path")),
    };
    Ok(PickRequest {
        title: options.get("Title")?,
        filters,
        multiple: options.get::<Option<bool>>("Multiple")?.unwrap_or(false),
        name: options.get("Name")?,
        folder,
    })
}

fn service_of(
    value: &AnyUserData,
    class: ClassId,
    member: &str,
) -> mlua::Result<(Ctx, crate::instance::InstanceId)> {
    let service = value
        .borrow::<LuaServiceObject>()
        .map_err(|_| runtime(format!("{member} is {}'s", class.name())))?;
    service.only(class, member)?;
    Ok((service.ctx.clone(), service.id))
}

fn file_from(value: &AnyUserData) -> mlua::Result<LuaFilePath> {
    Ok(value
        .borrow::<LuaFilePath>()
        .map_err(|_| runtime("expects a FilePath (call it with a colon)"))?
        .clone())
}

pub(crate) fn install(lua: &Lua, _ctx: &Ctx) -> mlua::Result<()> {
    let mut starts: Vec<(&str, Function)> = Vec::new();
    for (name, json) in [("ReadAsync", false), ("ReadJsonAsync", true)] {
        starts.push((
            name,
            lua.create_function(move |lua, (this, path): (AnyUserData, Option<String>)| {
                let this = file_from(&this)?;
                this.check(lua, &format!("FilePath:{name}"))?;
                let at = this.locate(path.as_deref())?;
                let call = this.ctx.world.borrow_mut().read_file_async(at);
                Ok(start_call(
                    &this.ctx,
                    call,
                    if json { Shape::Json } else { Shape::Plain },
                ))
            })?,
        ));
    }
    for (name, append) in [("WriteAsync", false), ("AppendAsync", true)] {
        starts.push((
            name,
            lua.create_function(move |lua, (this, args): (AnyUserData, Variadic<Value>)| {
                let this = file_from(&this)?;
                let member = format!("FilePath:{name}");
                this.check(lua, &member)?;
                let (at, data) = write_args(&this, &args, &member)?;
                let bytes = bytes_arg(&data, &member)?;
                let call = this
                    .ctx
                    .world
                    .borrow_mut()
                    .write_file_async(at, bytes, append)
                    .map_err(refused)?;
                Ok(start_call(&this.ctx, call, Shape::Plain))
            })?,
        ));
    }
    starts.push((
        "ListAsync",
        lua.create_function(|lua, (this, path): (AnyUserData, Option<String>)| {
            let this = file_from(&this)?;
            this.check(lua, "FilePath:ListAsync")?;
            let at = this.locate(path.as_deref())?;
            let call = this.ctx.world.borrow_mut().list_files_async(at);
            Ok(start_call(&this.ctx, call, Shape::Plain))
        })?,
    ));
    starts.push((
        "CopyAsync",
        lua.create_function(|lua, (this, args): (AnyUserData, Variadic<Value>)| {
            let this = file_from(&this)?;
            this.check(lua, "FilePath:CopyAsync")?;
            let (from, to) = match args.as_slice() {
                [to] => (this.at.clone(), to),
                [from, to] => (this.locate(path_arg(Some(from))?.as_deref())?, to),
                _ => return Err(runtime("FilePath:CopyAsync expects (to) or (from, to)")),
            };
            this.target_check(lua, to, "FilePath:CopyAsync")?;
            let to = this.target(to)?;
            let call = this
                .ctx
                .world
                .borrow_mut()
                .copy_file_async(from, to)
                .map_err(refused)?;
            Ok(start_call(&this.ctx, call, Shape::Plain))
        })?,
    ));
    for (name, start) in starts {
        let key = format!("asterune_files_{name}");
        let function = yielding(lua, &format!("FilePath:{name}"), start)?;
        lua.set_named_registry_value(&key, function)?;
    }

    let mut services: Vec<(&str, Function)> = Vec::new();
    for (name, shape) in [
        ("PickOpenAsync", Shape::PickedMany),
        ("PickSaveAsync", Shape::PickedOne),
        ("PickFolderAsync", Shape::PickedOne),
    ] {
        services.push((
            name,
            lua.create_function(
                move |lua, (service, options): (AnyUserData, Option<Table>)| {
                    let member = format!("Files:{name}");
                    let (ctx, _) = service_of(&service, ClassId::Files, &member)?;
                    require(lua, &ctx, Capability::FilePickers, &member)?;
                    let request = pick_request(options)?;
                    let mut world = ctx.world.borrow_mut();
                    let call = match name {
                        "PickOpenAsync" => world.pick_open_files(request),
                        "PickSaveAsync" => world.pick_save_file(request),
                        _ => world.pick_folder(request),
                    };
                    drop(world);
                    Ok(start_call(&ctx, call, shape))
                },
            )?,
        ));
    }
    services.push((
        "CaptureAsync",
        lua.create_function(|lua, (service, options): (AnyUserData, Option<Table>)| {
            let (ctx, _) = service_of(&service, ClassId::Window, "Window:CaptureAsync")?;
            require(lua, &ctx, Capability::Window, "Window:CaptureAsync")?;
            let max_size = match options {
                Some(options) => options.get::<Option<f64>>("MaxSize")?,
                None => None,
            };
            if max_size.is_some_and(|size| !(size.is_finite() && size >= 1.0)) {
                return Err(runtime(
                    "Window:CaptureAsync: MaxSize is a number of pixels, 1 or more",
                ));
            }
            let call = ctx
                .world
                .borrow_mut()
                .capture_window(max_size.map(|size| size.min(16384.0) as u32))
                .map_err(refused)?;
            Ok(start_call(&ctx, call, Shape::Plain))
        })?,
    ));
    services.push((
        "GetClipboardAsync",
        lua.create_function(|lua, service: AnyUserData| {
            let (ctx, _) = service_of(&service, ClassId::OS, "OS:GetClipboardAsync")?;
            require(lua, &ctx, Capability::ClipboardRead, "OS:GetClipboardAsync")?;
            let call = ctx.world.borrow_mut().read_clipboard();
            Ok(start_call(&ctx, call, Shape::Plain))
        })?,
    ));
    services.push((
        "RunAsync",
        lua.create_function(
            |lua,
             (service, program, arguments, options): (
                AnyUserData,
                String,
                Option<Vec<String>>,
                Option<Table>,
            )| {
                let (ctx, _) = service_of(&service, ClassId::OS, "OS:RunAsync")?;
                require(lua, &ctx, Capability::Process, "OS:RunAsync")?;
                let mut request = ProcessRequest {
                    program,
                    arguments: arguments.unwrap_or_default(),
                    ..Default::default()
                };
                if let Some(options) = options {
                    request.directory = match options.get::<Value>("Directory")? {
                        Value::Nil => None,
                        Value::String(path) => Some(path.to_str()?.to_string().into()),
                        Value::UserData(data) => {
                            data.borrow::<LuaFilePath>()?.full_path().map(Into::into)
                        }
                        _ => return Err(runtime("Directory expects a FilePath or a path")),
                    };
                    if let Some(environment) = options.get::<Option<Table>>("Environment")? {
                        for pair in environment.pairs::<String, String>() {
                            request.environment.push(pair?);
                        }
                    }
                    request.input = match options.get::<Value>("Input")? {
                        Value::Nil => None,
                        other => Some(bytes_arg(&other, "OS:RunAsync")?),
                    };
                    request.timeout = options.get("Timeout")?;
                }
                let call = ctx
                    .world
                    .borrow_mut()
                    .run_process(request)
                    .map_err(refused)?;
                Ok(start_call(&ctx, call, Shape::Plain))
            },
        )?,
    ));
    services.push((
        "ConnectTcpAsync",
        lua.create_function(
            |lua, (service, host, port, options): (AnyUserData, String, f64, Option<Table>)| {
                sockets::connect_tcp(lua, &service, host, port, options)
            },
        )?,
    ));
    for (name, start) in services {
        let function = yielding(lua, name, start)?;
        lua.set_named_registry_value(&format!("asterune_os_{name}"), function)?;
    }
    Ok(())
}

pub(crate) fn service_function(lua: &Lua, name: &str) -> mlua::Result<Value> {
    lua.named_registry_value::<Value>(&format!("asterune_os_{name}"))
}

macro_rules! astra_window {
    ($target:ident; property $name:literal, $get:path, $set:path) => {
        $target.add_field_method_get($name, move |lua, this| {
            let value = {
                let world = this.ctx.world.borrow();
                let view = WindowRef::of(&world, this.id)
                    .map_err(|error| crate::scripting::view_members::refused($name, error))?;
                $get(&view)
            };
            crate::scripting::values::AstraOut::to_astra_out(value, lua, &this.ctx)
        });
        $target.add_field_method_set($name, move |lua, this, value| {
            WindowRef::of(&this.ctx.world.borrow(), this.id)
                .map_err(|error| crate::scripting::view_members::refused($name, error))?;
            require(
                lua,
                &this.ctx,
                Capability::Window,
                concat!("Window.", $name),
            )?;
            let value = crate::scripting::values::AstraIn::from_astra_in(value, &this.ctx)?;
            let mut world = this.ctx.world.borrow_mut();
            $set(&mut WindowMut::unchecked(&mut world, this.id), value)
                .map_err(|error| crate::scripting::view_members::refused($name, error))
        });
    };
    ($target:ident; property_read $name:literal, $get:path) => {
        $target.add_field_method_get($name, move |lua, this| {
            let value = {
                let world = this.ctx.world.borrow();
                let view = WindowRef::of(&world, this.id)
                    .map_err(|error| crate::scripting::view_members::refused($name, error))?;
                $get(&view)
            };
            crate::scripting::values::AstraOut::to_astra_out(value, lua, &this.ctx)
        });
    };
    ($target:ident; event $name:literal, $decode:path, $event:ty, ($($arg:ty,)*)) => {
        $target.add_field_method_get($name, move |_, this| {
            WindowRef::of(&this.ctx.world.borrow(), this.id)
                .map_err(|error| crate::scripting::view_members::refused($name, error))?;
            Ok(LuaSignal {
                hub: instance_hub(&this.ctx, this.id, $name),
            })
        });
    };
    ($target:ident; method $($rest:tt)*) => {};
    ($target:ident; method_read $($rest:tt)*) => {};
}

macro_rules! astra_window_method {
    ($methods:ident; property $($rest:tt)*) => {};
    ($methods:ident; property_read $($rest:tt)*) => {};
    ($methods:ident; event $($rest:tt)*) => {};
    ($methods:ident; method $name:literal, $call:expr, ($($arg:ty,)*), $ret:ty) => {
        $methods.add_method($name, |lua, this, astra: <($($arg,)*) as crate::scripting::values::AstraArgs>::Astra| {
            WindowRef::of(&this.ctx.world.borrow(), this.id)
                .map_err(|error| crate::scripting::view_members::method_refused($name, error))?;
            require(lua, &this.ctx, Capability::Window, concat!("Window:", $name))?;
            let args = <($($arg,)*) as crate::scripting::values::AstraArgs>::from_astra(astra, &this.ctx)?;
            let call: fn(&mut WindowMut<'_>, ($($arg,)*)) -> Result<$ret, WorldError> = $call;
            let returned: $ret = {
                let mut world = this.ctx.world.borrow_mut();
                call(&mut WindowMut::unchecked(&mut world, this.id), args)
                    .map_err(|error| crate::scripting::view_members::method_refused($name, error))?
            };
            crate::scripting::values::AstraReturn::to_astra_return(returned, lua, &this.ctx)
        });
    };
    ($methods:ident; method_read $($rest:tt)*) => {};
}

macro_rules! astra_os {
    ($target:ident; property_read $name:literal, $get:path) => {
        $target.add_field_method_get($name, move |lua, this| {
            let value = {
                let world = this.ctx.world.borrow();
                let view = OsRef::of(&world, this.id)
                    .map_err(|error| crate::scripting::view_members::refused($name, error))?;
                $get(&view)
            };
            crate::scripting::values::AstraOut::to_astra_out(value, lua, &this.ctx)
        });
    };
    ($target:ident; $($rest:tt)*) => {};
}

pub(crate) fn add_system_service_fields<F: UserDataFields<LuaServiceObject>>(fields: &mut F) {
    crate::world_api::window_state!(astra_window, fields);
    crate::world_api::window_status!(astra_window, fields);
    crate::world_api::window_signals!(astra_window, fields);
    crate::world_api::os_info!(astra_os, fields);
    fields.add_field_method_get("PlatformName", |_, this| {
        this.only(ClassId::GamePlatform, "PlatformName")?;
        Ok(this.ctx.world.borrow().platform_name())
    });
    fields.add_field_method_get("UserId", |_, this| {
        this.only(ClassId::GamePlatform, "UserId")?;
        Ok(this.ctx.world.borrow().platform_user().map(|user| user.id))
    });
    fields.add_field_method_get("UserName", |_, this| {
        this.only(ClassId::GamePlatform, "UserName")?;
        Ok(this
            .ctx
            .world
            .borrow()
            .platform_user()
            .map(|user| user.name))
    });
    fields.add_field_method_get("OverlayOpen", |_, this| {
        this.only(ClassId::GamePlatform, "OverlayOpen")?;
        Ok(this.ctx.world.borrow().overlay_open())
    });
    fields.add_field_method_get("OverlayChanged", |_, this| {
        this.only(ClassId::GamePlatform, "OverlayChanged")?;
        Ok(LuaSignal {
            hub: instance_hub(&this.ctx, this.id, "OverlayChanged"),
        })
    });
    fields.add_field_method_get("FilesDropped", |_, this| {
        this.only(ClassId::Window, "FilesDropped")?;
        Ok(LuaSignal {
            hub: instance_hub(&this.ctx, this.id, "FilesDropped"),
        })
    });
    fields.add_field_method_get("Monitors", |lua, this| {
        this.only(ClassId::Window, "Monitors")?;
        let monitors = this.ctx.world.borrow().window_state().monitors.clone();
        let list = lua.create_table()?;
        for monitor in monitors {
            let table = lua.create_table()?;
            table.set("Name", monitor.name)?;
            let vector = |x: f32, y: f32| {
                crate::scripting::values::AstraOut::to_astra_out(
                    glam::Vec2::new(x, y),
                    lua,
                    &this.ctx,
                )
            };
            table.set(
                "Position",
                vector(monitor.position[0] as f32, monitor.position[1] as f32)?,
            )?;
            table.set(
                "Resolution",
                vector(monitor.resolution[0] as f32, monitor.resolution[1] as f32)?,
            )?;
            table.set(
                "RefreshRate",
                monitor.refresh_rates.iter().copied().fold(0.0f32, f32::max),
            )?;
            table.set("Scale", monitor.scale)?;
            table.set("Primary", monitor.primary)?;
            list.raw_push(table)?;
        }
        Ok(list)
    });
    for (name, root) in [
        ("Saves", FileRoot::Saves),
        ("Cache", FileRoot::Cache),
        ("Game", FileRoot::Game),
        ("Temp", FileRoot::Temp),
        ("Home", FileRoot::Home),
        ("Documents", FileRoot::Documents),
        ("Desktop", FileRoot::Desktop),
        ("Downloads", FileRoot::Downloads),
    ] {
        fields.add_field_method_get(name, move |_, this| {
            this.only(ClassId::Files, name)?;
            Ok(LuaFilePath::root(&this.ctx, root))
        });
    }
}

pub(crate) fn add_system_service_methods<M: UserDataMethods<LuaServiceObject>>(methods: &mut M) {
    crate::scripting::instances::class_dispatch::for_class("Window", || {
        crate::world_api::window_actions!(astra_window_method, methods);
    });
    crate::scripting::instances::class_dispatch::for_class("Files", || {
        methods.add_method("Path", |_, this, path: String| {
            this.only(ClassId::Files, "Path")?;
            let at = FileLocation::absolute(path).map_err(runtime)?;
            Ok(LuaFilePath {
                ctx: this.ctx.clone(),
                at,
                granted: false,
            })
        });
    });
    crate::scripting::instances::class_dispatch::for_class("Sockets", || {
        methods.add_method(
            "BindUdp",
            |lua, this, (port, options): (Option<f64>, Option<Table>)| {
                this.only(ClassId::Sockets, "BindUdp")?;
                sockets::bind_udp(lua, &this.ctx, port, options)
            },
        );
    });
    crate::scripting::instances::class_dispatch::for_class("GamePlatform", || {
        methods.add_method("UnlockAchievement", |lua, this, id: String| {
            this.only(ClassId::GamePlatform, "UnlockAchievement")?;
            require(
                lua,
                &this.ctx,
                Capability::GamePlatform,
                "GamePlatform:UnlockAchievement",
            )?;
            this.ctx
                .world
                .borrow_mut()
                .unlock_achievement(&id)
                .map_err(refused)
        });
        methods.add_method("IsAchievementUnlocked", |_, this, id: String| {
            this.only(ClassId::GamePlatform, "IsAchievementUnlocked")?;
            Ok(this.ctx.world.borrow().achievement_unlocked(&id))
        });
        methods.add_method("ClearAchievement", |lua, this, id: String| {
            this.only(ClassId::GamePlatform, "ClearAchievement")?;
            require(
                lua,
                &this.ctx,
                Capability::GamePlatform,
                "GamePlatform:ClearAchievement",
            )?;
            this.ctx
                .world
                .borrow_mut()
                .clear_achievement(&id)
                .map_err(refused)
        });
        methods.add_method(
            "SetPresence",
            |lua, this, (key, value): (String, Option<String>)| {
                this.only(ClassId::GamePlatform, "SetPresence")?;
                require(
                    lua,
                    &this.ctx,
                    Capability::GamePlatform,
                    "GamePlatform:SetPresence",
                )?;
                this.ctx
                    .world
                    .borrow_mut()
                    .set_presence(&key, value.as_deref())
                    .map_err(refused)
            },
        );
        methods.add_method("OpenOverlay", |lua, this, page: String| {
            this.only(ClassId::GamePlatform, "OpenOverlay")?;
            require(
                lua,
                &this.ctx,
                Capability::GamePlatform,
                "GamePlatform:OpenOverlay",
            )?;
            let page = crate::providers::platform::OverlayPage::parse(&page).ok_or_else(|| {
                let pages: Vec<_> = crate::providers::platform::OverlayPage::ALL
                    .iter()
                    .map(|page| page.name())
                    .collect();
                runtime(format!(
                    "GamePlatform:OpenOverlay: no page '{page}' (one of {})",
                    pages.join(", ")
                ))
            })?;
            Ok(this.ctx.world.borrow_mut().open_overlay(page))
        });
    });
    crate::scripting::instances::class_dispatch::for_class("OS", || {
        methods.add_method("SetClipboard", |lua, this, text: String| {
            this.only(ClassId::OS, "SetClipboard")?;
            require(
                lua,
                &this.ctx,
                Capability::ClipboardWrite,
                "OS:SetClipboard",
            )?;
            this.ctx
                .world
                .borrow_mut()
                .set_clipboard(&text)
                .map_err(refused)
        });
        methods.add_method("OpenUrl", |lua, this, url: String| {
            this.only(ClassId::OS, "OpenUrl")?;
            require(lua, &this.ctx, Capability::OpenUrl, "OS:OpenUrl")?;
            this.ctx
                .world
                .borrow_mut()
                .open_url(&url)
                .map(|_| ())
                .map_err(refused)
        });
        methods.add_method(
            "SendNotification",
            |_, this, (title, body): (String, Option<String>)| {
                this.only(ClassId::OS, "SendNotification")?;
                this.ctx
                    .world
                    .borrow_mut()
                    .notify_desktop(&title, body.as_deref().unwrap_or(""))
                    .map_err(refused)
            },
        );
        methods.add_method("Quit", |_, this, ()| {
            this.only(ClassId::OS, "Quit")?;
            this.ctx.world.borrow_mut().request_quit();
            Ok(())
        });
        methods.add_method("GetHardwareInfo", |lua, this, ()| {
            this.only(ClassId::OS, "GetHardwareInfo")?;
            let info = this.ctx.world.borrow().hardware_info();
            let table = lua.create_table()?;
            table.set("Cpu", info.cpu)?;
            table.set("Cores", info.cores)?;
            table.set("Memory", info.memory.map(|bytes| bytes as f64))?;
            table.set("Gpu", info.gpu)?;
            table.set("GpuBackend", info.gpu_backend)?;
            table.set("VideoMemory", info.video_memory.map(|bytes| bytes as f64))?;
            Ok(table)
        });
        methods.add_method("GetPower", |lua, this, ()| {
            this.only(ClassId::OS, "GetPower")?;
            let power = this.ctx.world.borrow().system_provider().power();
            power
                .map(|power| {
                    let table = lua.create_table()?;
                    table.set("OnBattery", power.on_battery)?;
                    table.set("Percent", power.percent)?;
                    Ok(table)
                })
                .transpose()
        });
    });
    crate::scripting::instances::class_dispatch::for_class("Graphics", || {
        methods.add_method("GetAdapterInfo", |lua, this, ()| {
            this.only(ClassId::Graphics, "GetAdapterInfo")?;
            let info = this.ctx.world.borrow().hardware_info();
            let table = lua.create_table()?;
            table.set("Name", info.gpu)?;
            table.set("Backend", info.gpu_backend)?;
            table.set("VideoMemory", info.video_memory.map(|bytes| bytes as f64))?;
            Ok(table)
        });
        methods.add_method("GetSettings", |lua, this, ()| {
            this.only(ClassId::Graphics, "GetSettings")?;
            let world = this.ctx.world.borrow();
            let settings = crate::world_api::GraphicsRef::of(&world, this.id)
                .map(|graphics| graphics.settings())
                .unwrap_or_default();
            json_to_lua(lua, serde_json::Value::Object(settings))
        });
        methods.add_method("SetSetting", |_, this, (name, value): (String, Value)| {
            this.only(ClassId::Graphics, "SetSetting")?;
            use crate::session::CoreSettingValue;
            let value = match value {
                Value::Boolean(on) => CoreSettingValue::Bool(on),
                Value::Number(number) => CoreSettingValue::Text(format!("{number}")),
                Value::Integer(number) => CoreSettingValue::Text(number.to_string()),
                Value::String(text) => CoreSettingValue::Text(text.to_str()?.to_owned()),
                _ => {
                    return Err(runtime(
                        "Graphics:SetSetting takes a boolean, number or string",
                    ));
                }
            };
            let mut world = this.ctx.world.borrow_mut();
            crate::world_api::GraphicsMut::unchecked(&mut world, this.id)
                .set_setting(&name, value)
                .map_err(refused)
        });
    });
    crate::scripting::instances::class_dispatch::for_class("Network", || {
        methods.add_method("Join", |_, this, address: String| {
            this.only(ClassId::Network, "Join")?;
            let address = address.trim().to_owned();
            this.ctx
                .world
                .borrow_mut()
                .request_session_switch(crate::session::SessionSwitch::Join { address })
                .map_err(|reason| runtime(format!("Network:Join: {reason}")))
        });
        methods.add_method("Host", |_, this, port: Option<f64>| {
            this.only(ClassId::Network, "Host")?;
            let port = port.unwrap_or(0.0);
            if !(0.0..=65535.0).contains(&port) || port.fract() != 0.0 {
                return Err(runtime(
                    "Network:Host takes a port from 1 to 65535, or none for any free one",
                ));
            }
            this.ctx
                .world
                .borrow_mut()
                .request_session_switch(crate::session::SessionSwitch::Host { port: port as u16 })
                .map_err(|reason| runtime(format!("Network:Host: {reason}")))
        });
    });
}

impl ScriptHost {
    fn dispatch_platform_events(&self) {
        let ctx = &self.ctx;
        let (events, service) = {
            let world = ctx.world.borrow();
            let log = world.platform_events();
            let mut calls = ctx.system_calls.borrow_mut();
            let events: Vec<_> = log.since(calls.platform_cursor).cloned().collect();
            calls.platform_cursor = log.end();
            (events, world.data_model.get_service(ClassId::GamePlatform))
        };
        let Some(service) = service else { return };
        let Some(hub) = ctx
            .instance_events
            .borrow()
            .get(&(service, "OverlayChanged"))
            .cloned()
        else {
            return;
        };
        for event in events {
            let crate::providers::platform::PlatformEvent::OverlayChanged(open) = event;
            ctx.fire_from(&self.lua, &hub, &[Value::Boolean(open)]);
        }
    }
}
