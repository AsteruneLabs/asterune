use mlua::{MultiValue, ThreadStatus, Value};

use crate::api::Capability;
use crate::instance::{InstanceArena, InstanceId};
use crate::scripting::context::{Ctx, ScriptIdentity, VmThread};
use crate::scripting::host::setup::{ScriptHost, lua_err};
use crate::scripting::script_identity;
use crate::scripting::services::json::{json_to_lua, lua_to_json};
use crate::shared_state::MainThreadOnly;

#[derive(Clone, Debug)]
pub struct DocumentTransform {
    pub id: InstanceId,
    pub position: glam::Vec3,
    pub rotation: glam::Quat,
    pub size: glam::Vec3,
    pub component: Option<crate::instance::InstanceComponent>,
}

#[derive(Clone)]
pub struct DocumentTerrain {
    pub field: crate::instance::TerrainField,
    pub changes: crate::instance::terrain::field::FieldChanges,
}

pub struct DocumentScene {
    pub arena: InstanceArena,
    pub frame: bool,
}

#[derive(Clone, Debug)]
pub struct DocumentGhost {
    pub offset: i32,
    pub parts: Vec<DocumentTransform>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct DocumentPath {
    pub id: InstanceId,
    pub points: Vec<glam::Vec3>,
    pub now: usize,
}

pub struct LightingBakeTicket {
    pub only: Option<Vec<crate::baked_lighting::BakeOwner>>,
    pub quality: crate::baked_lighting::BakeQuality,
    pub events: std::sync::mpsc::Sender<LightingBakeEvent>,
    pub cancel: std::sync::Arc<std::sync::atomic::AtomicBool>,
    pub pace: LightingBakePace,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum LightingBakePace {
    #[default]
    Foreground,
    Background,
    Unwatched,
}

pub enum LightingBakeEvent {
    Progress {
        fraction: f32,
        stage: String,
        target: usize,
        targets: usize,
    },
    Finished(
        Vec<(
            InstanceId,
            Vec<u8>,
            std::sync::Arc<crate::baked_lighting::ProbeGridOrCube>,
        )>,
    ),
    Cancelled,
    Failed(String),
}

fn component_name<S: serde::Serializer>(
    kind: &crate::instance::object::ComponentKind,
    serializer: S,
) -> Result<S::Ok, S::Error> {
    serializer.serialize_str(kind.name())
}

#[derive(Clone, Debug, PartialEq, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct LightingStatus {
    pub id: InstanceId,
    #[serde(serialize_with = "component_name")]
    pub component: crate::instance::object::ComponentKind,
    pub state: u8,
    /// Probes (a volume) or cube faces' texels (a reflection probe).
    pub probes: u32,
    pub bytes: u64,
    pub reason: String,
    /// "Preview" or "Production", when baked.
    pub quality: String,
    pub progress: f32,
    pub scenarios: Vec<String>,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct PlayView {
    pub process: u32,
    pub frame: (u32, u32),
    pub cursor_locked: bool,
    pub text_input: bool,
}

#[derive(Clone, Debug, PartialEq)]
pub struct HostFailure {
    pub code: String,
    pub message: String,
    pub details: Option<serde_json::Value>,
}

impl HostFailure {
    pub const FAILED: &'static str = "failed";

    pub fn new(code: impl Into<String>, message: impl Into<String>) -> Self {
        Self {
            code: code.into(),
            message: message.into(),
            details: None,
        }
    }

    pub fn malformed(wire: &str, problem: String) -> Self {
        Self::new("malformed", format!("{wire}: {problem}"))
    }

    pub fn with_details(mut self, details: serde_json::Value) -> Self {
        self.details = Some(details);
        self
    }
}

impl From<String> for HostFailure {
    fn from(message: String) -> Self {
        Self::new(Self::FAILED, message)
    }
}

impl From<&str> for HostFailure {
    fn from(message: &str) -> Self {
        Self::new(Self::FAILED, message)
    }
}

impl std::fmt::Display for HostFailure {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{} ({})", self.message, self.code)
    }
}

impl std::error::Error for HostFailure {}

pub trait HostBridge {
    fn invoke(
        &self,
        method: &str,
        payload: &serde_json::Value,
    ) -> Result<serde_json::Value, HostFailure>;

    fn poll(&self) -> Vec<serde_json::Value> {
        Vec::new()
    }

    fn document_scene(&self) -> Option<DocumentScene> {
        None
    }

    fn document_transforms(&self) -> Vec<DocumentTransform> {
        Vec::new()
    }

    fn document_ghosts(&self) -> Option<Vec<DocumentGhost>> {
        None
    }

    fn document_paths(&self) -> Option<Vec<DocumentPath>> {
        None
    }

    fn document_terrain(&self) -> Option<DocumentTerrain> {
        None
    }

    fn material_generation(&self) -> u64 {
        0
    }

    fn document_selection(&self) -> Vec<InstanceId> {
        Vec::new()
    }

    fn take_lighting_bake(&self) -> Option<LightingBakeTicket> {
        None
    }

    fn report_lighting(&self, statuses: Vec<LightingStatus>) {
        let _ = statuses;
    }

    fn play_view(&self) -> Option<PlayView> {
        None
    }

    fn play_input(&self, events: Vec<crate::embed::EmbedInput>) {
        let _ = events;
    }

    fn play_pace(&self, every: Option<asterune_platform::time::Duration>) {
        let _ = every;
    }
}

fn require_host_identity(ctx: &Ctx, member: &str) -> mlua::Result<()> {
    if ctx.identity().holds(Capability::Internal) {
        return Ok(());
    }
    Err(mlua::Error::runtime(format!(
        "StudioHost.{member} is the editor's own bridge; a place script cannot reach it"
    )))
}

fn require_sandbox_identity(ctx: &Ctx, member: &str, plugins: bool) -> mlua::Result<()> {
    let identity = ctx.identity();
    if identity.holds(Capability::Internal) || (plugins && identity == ScriptIdentity::Plugin) {
        return Ok(());
    }
    Err(mlua::Error::runtime(format!(
        "StudioHost.sandbox.{member} belongs to the editor; this code cannot reach it"
    )))
}

fn integral(value: serde_json::Value) -> serde_json::Value {
    const EXACT: f64 = 9_007_199_254_740_992.0;
    match value {
        serde_json::Value::Number(number) if !number.is_i64() && !number.is_u64() => {
            match number.as_f64() {
                Some(float) if float.fract() == 0.0 && float.abs() <= EXACT => {
                    serde_json::Value::Number((float as i64).into())
                }
                _ => serde_json::Value::Number(number),
            }
        }
        serde_json::Value::Array(items) => {
            serde_json::Value::Array(items.into_iter().map(integral).collect())
        }
        serde_json::Value::Object(fields) => serde_json::Value::Object(
            fields
                .into_iter()
                .map(|(key, value)| (key, integral(value)))
                .collect(),
        ),
        other => other,
    }
}

fn encode_payload(payload: Option<Value>) -> mlua::Result<serde_json::Value> {
    Ok(match payload {
        Some(value) => integral(lua_to_json(value, 0)?),
        None => serde_json::Value::Null,
    })
}

fn answer_values(
    lua: &mlua::Lua,
    answer: Result<serde_json::Value, HostFailure>,
) -> mlua::Result<(bool, Value)> {
    let failure = match answer {
        Ok(value) => match exact(&value) {
            Ok(()) => return Ok((true, json_to_lua(lua, value)?)),
            Err(failure) => failure,
        },
        Err(failure) => failure,
    };
    let table = lua.create_table()?;
    table.raw_set("code", failure.code)?;
    table.raw_set("message", failure.message)?;
    if let Some(details) = failure.details {
        table.raw_set("details", json_to_lua(lua, details)?)?;
    }
    table.set_readonly(true);
    Ok((false, Value::Table(table)))
}

fn exact(value: &serde_json::Value) -> Result<(), HostFailure> {
    const EXACT: u64 = 1 << 53;
    match value {
        serde_json::Value::Number(number) => {
            let fits = number
                .as_u64()
                .map(|n| n <= EXACT)
                .or_else(|| number.as_i64().map(|n| n.unsigned_abs() <= EXACT))
                .unwrap_or(true);
            if fits {
                Ok(())
            } else {
                Err(HostFailure::new(
                    "invalidReply",
                    format!("the host answered {number}, an integer Astra cannot hold exactly"),
                ))
            }
        }
        serde_json::Value::Array(items) => items.iter().try_for_each(exact),
        serde_json::Value::Object(fields) => fields.values().try_for_each(exact),
        _ => Ok(()),
    }
}

fn off_thread() -> mlua::Error {
    mlua::Error::runtime(
        "StudioHost belongs to the thread that owns the window and cannot be called from a \
         parallel worker. Call task.synchronize() first.",
    )
}

impl ScriptHost {
    pub fn set_host_bridge(&self, bridge: std::rc::Rc<dyn HostBridge>) -> anyhow::Result<()> {
        self.install_host_bridge(bridge).map_err(lua_err)
    }

    fn install_host_bridge(&self, bridge: std::rc::Rc<dyn HostBridge>) -> mlua::Result<()> {
        let table = self.lua.create_table()?;

        let call_bridge = MainThreadOnly::new(bridge.clone());
        let ctx = self.ctx.clone();
        table.set(
            "call",
            self.lua
                .create_function(move |lua, (method, payload): (String, Option<Value>)| {
                    require_host_identity(&ctx, "call")?;
                    let payload = encode_payload(payload)?;
                    let answer = call_bridge
                        .get()
                        .ok_or_else(off_thread)?
                        .invoke(&method, &payload);
                    answer_values(lua, answer)
                })?,
        )?;

        let poll_bridge = MainThreadOnly::new(bridge.clone());
        let ctx = self.ctx.clone();
        table.set(
            "poll",
            self.lua.create_function(move |lua, ()| {
                require_host_identity(&ctx, "poll")?;
                let events = lua.create_table()?;
                for event in poll_bridge.get().ok_or_else(off_thread)?.poll() {
                    events.push(json_to_lua(lua, event)?)?;
                }
                Ok(events)
            })?,
        )?;

        table.set("sandbox", self.sandbox_table(bridge)?)?;
        self.lua.globals().set("StudioHost", table)
    }

    fn sandbox_table(&self, bridge: std::rc::Rc<dyn HostBridge>) -> mlua::Result<mlua::Table> {
        let sandbox = self.lua.create_table()?;

        let ctx = self.ctx.clone();
        sandbox.set(
            "load",
            self.lua.create_function(
                move |lua, (source, chunk, env): (mlua::String, String, mlua::Table)| {
                    require_sandbox_identity(&ctx, "load", false)?;
                    let compiled = lua
                        .load(source.as_bytes().to_vec())
                        .set_name(format!("={chunk}"))
                        .set_environment(env)
                        .into_function();
                    Ok(match compiled {
                        Ok(function) => (Value::Function(function), Value::Nil),
                        Err(error) => (
                            Value::Nil,
                            Value::String(lua.create_string(compile_message(&error))?),
                        ),
                    })
                },
            )?,
        )?;

        let ctx = self.ctx.clone();
        sandbox.set(
            "call",
            self.lua.create_function(
                move |lua, (function, args): (mlua::Function, MultiValue)| {
                    require_sandbox_identity(&ctx, "call", true)?;
                    run_as_plugin(lua, &ctx, function, args)
                },
            )?,
        )?;

        let ctx = self.ctx.clone();
        let plugin_bridge = MainThreadOnly::new(bridge);
        sandbox.set(
            "bridge",
            self.lua.create_function(move |lua, id: String| {
                require_sandbox_identity(&ctx, "bridge", false)?;
                let channel = lua.create_table()?;
                let host = MainThreadOnly::new(plugin_bridge.get().ok_or_else(off_thread)?.clone());
                let invoke_ctx = ctx.clone();
                channel.set(
                    "call",
                    lua.create_function(move |lua, (method, payload): (String, Option<Value>)| {
                        require_sandbox_identity(&invoke_ctx, "bridge", true)?;
                        let payload = encode_payload(payload)?;
                        let request = serde_json::json!({
                            "plugin": id,
                            "method": method,
                            "payload": payload,
                        });
                        let answer = host
                            .get()
                            .ok_or_else(off_thread)?
                            .invoke("plugins.call", &request);
                        answer_values(lua, answer)
                    })?,
                )?;
                channel.set_readonly(true);
                Ok(channel)
            })?,
        )?;

        sandbox.set_readonly(true);
        Ok(sandbox)
    }
}

fn compile_message(error: &mlua::Error) -> String {
    match error {
        mlua::Error::SyntaxError { message, .. } => message.clone(),
        other => other.to_string(),
    }
}

fn run_as_plugin(
    lua: &mlua::Lua,
    ctx: &Ctx,
    function: mlua::Function,
    args: MultiValue,
) -> mlua::Result<MultiValue> {
    let thread = lua.create_thread(function)?;
    script_identity::tag_identity(lua, thread.clone(), Some(ScriptIdentity::Plugin));
    let thread = VmThread::new(lua, thread);
    let status =
        |text: &str| -> mlua::Result<Value> { Ok(Value::String(lua.create_string(text)?)) };
    let mut answer = MultiValue::new();
    match ctx.resume_thread_for(&thread, args) {
        Some(Ok(values)) => {
            if thread.status() == ThreadStatus::Resumable {
                let yielded = thread.thread.clone();
                ctx.park_yielded(thread, values);
                answer.push_back(status("yielded")?);
                answer.push_back(Value::Thread(yielded));
            } else {
                answer.push_back(status("ok")?);
                answer.extend(values);
            }
        }
        Some(Err(error)) => {
            answer.push_back(status("error")?);
            answer.push_back(Value::String(lua.create_string(error.to_string())?));
        }
        None => {
            answer.push_back(status("error")?);
            answer.push_back(status("the plugin's call could not start")?);
        }
    }
    Ok(answer)
}
