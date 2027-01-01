use std::collections::BTreeMap;

use asterune_engine::shell::EntityWorld;
use asterune_game_core::HostFailure;
use asterune_luau_contract::{AstraType, Domain, Nothing, operation};
use serde::{Deserialize, Serialize, de::DeserializeOwned};
use serde_json::{Value, json};

use super::StudioHost;
use super::document_contract::read;
use super::live_contract::Views;

/// Last reported developer tool settings for each client. Omitted tools are off.
#[derive(Default, Serialize, Deserialize, AstraType)]
#[serde(default, rename_all = "camelCase")]
pub(crate) struct DevTools {
    pub enabled: bool,
    pub panel: bool,
    /// The stat overlays shown, as `stat <name>` names them.
    pub overlays: Vec<String>,
    pub debug_view: f64,
}

/// Keyboard shortcut for the developer console.
#[derive(Clone, Copy, Serialize, Deserialize, AstraType)]
#[serde(rename_all = "camelCase")]
pub(crate) enum Console {
    Show,
    Hide,
    Toggle,
}

/// A change to the dev tools: fields left out keep their value.
#[derive(Default, Serialize, Deserialize, AstraType)]
#[serde(rename_all = "camelCase")]
pub(crate) struct DevToolsPatch {
    pub enabled: Option<bool>,
    pub panel: Option<bool>,
    /// Every overlay to show; the rest are hidden.
    pub overlays: Option<Vec<String>>,
    /// Toggles one overlay, as `stat <name>` does; `none` hides them all.
    pub stat: Option<String>,
    pub debug_view: Option<f64>,
    pub console: Option<Console>,
}

impl DevToolsPatch {
    pub(super) fn wire(&self) -> Value {
        let mut patch = json!({});
        let mut put = |key: &str, value: Value| {
            if !value.is_null() {
                patch[key] = value;
            }
        };
        put("enabled", json!(self.enabled));
        put("panel", json!(self.panel));
        put("overlays", json!(self.overlays));
        put("stat", json!(self.stat));
        put("debugView", json!(self.debug_view));
        put(
            "console",
            match self.console {
                Some(Console::Show) => json!(true),
                Some(Console::Hide) => json!(false),
                Some(Console::Toggle) => json!("toggle"),
                None => Value::Null,
            },
        );
        patch
    }
}

/// Build task, status and progress from 0 to 1. Progress is unavailable until Cargo counts the
/// work.
#[derive(Serialize, Deserialize, AstraType)]
pub(crate) struct Building {
    #[astra(id = "TaskId")]
    pub task: u64,
    pub progress: Option<f64>,
    pub stage: Option<String>,
}

/// A run as the interface shows it.
#[derive(Serialize, Deserialize, AstraType)]
pub(crate) struct Run {
    pub running: bool,
    /// A Rust game being built for the run, which starts once it is built.
    pub building: Option<Building>,
    /// Every process's label.
    #[serde(default)]
    pub processes: Vec<String>,
    /// The server's last metrics.
    pub network: Value,
    /// The device desktop playtests pretend to be.
    pub emulation: Option<String>,
    /// Each process's dev tools, by label.
    #[serde(default)]
    pub devtools: BTreeMap<String, DevTools>,
    pub views: Views,
}

/// How a run starts.
#[derive(Serialize, Deserialize, AstraType)]
#[serde(rename_all = "camelCase")]
pub(crate) struct Start {
    pub clients: u64,
    pub server: bool,
    pub debug: Option<bool>,
    pub devtools: Option<DevToolsPatch>,
    pub start_at: Option<Vec<f32>>,
    #[serde(default, deserialize_with = "asterune_luau_contract::optional_map")]
    pub unsaved: Option<BTreeMap<String, String>>,
    pub connect: Option<u64>,
}

/// A device desktop playtests can pretend to be.
#[derive(Serialize, Deserialize, AstraType)]
pub(crate) struct Device {
    pub id: String,
    pub label: String,
    pub width: f64,
    pub height: f64,
}

#[derive(Serialize, Deserialize, AstraType)]
pub(crate) struct Emulation {
    /// Active emulation target. Omitted for desktop.
    pub emulation: Option<String>,
    pub presets: Vec<Device>,
}

/// The machine's OpenXR runtime.
#[derive(Serialize, Deserialize, AstraType)]
pub(crate) struct XrRuntime {
    pub found: bool,
    pub name: Option<String>,
    pub manifest: Option<String>,
}

/// The project's VR support, and the machine's runtime.
#[derive(Serialize, Deserialize, AstraType)]
pub(crate) struct Vr {
    /// `off`, `supported` (the player's choice) or `required` (VR only).
    pub mode: String,
    /// The file the choice is kept in.
    pub file: Option<String>,
    pub runtime: XrRuntime,
}

#[derive(Serialize, Deserialize, AstraType)]
pub(crate) struct DevToolsState {
    pub running: bool,
    #[serde(default)]
    pub devtools: BTreeMap<String, DevTools>,
}

/// The run's HTTP calls, when they changed since the revision asked about.
#[derive(Serialize, Deserialize, AstraType)]
pub(crate) struct Network {
    pub revision: u64,
    /// None: the same as at that revision.
    pub calls: Option<Vec<NetworkCall>>,
}

#[derive(Serialize, Deserialize, AstraType)]
#[serde(rename_all = "camelCase")]
pub(crate) struct NetworkCall {
    pub key: u64,
    pub process: String,
    pub kind: String,
    pub method: String,
    pub url: String,
    pub status: Option<u64>,
    pub state: String,
    pub error: Option<String>,
    pub size: u64,
    pub messages: u64,
    pub started: f64,
    pub duration: Option<f64>,
}

#[derive(Serialize, Deserialize, AstraType)]
#[serde(rename_all = "camelCase")]
pub(crate) struct NetworkDetail {
    pub key: u64,
    pub process: String,
    pub kind: String,
    pub method: String,
    pub url: String,
    pub status: Option<u64>,
    pub state: String,
    pub error: Option<String>,
    pub size: u64,
    pub messages: u64,
    pub started: f64,
    pub duration: Option<f64>,
    pub request_headers: Option<Vec<[String; 2]>>,
    pub request_body: Option<String>,
    pub request_size: u64,
    pub timeout: Option<f64>,
    pub retries: u64,
    pub protocols: Option<Vec<String>>,
    pub status_message: String,
    pub response_headers: Option<Vec<[String; 2]>>,
    pub response_body: String,
    pub protocol: Option<String>,
    pub waited: Option<f64>,
    pub close: Option<NetworkClose>,
    pub dropped_messages: u64,
    pub log: Vec<NetworkMessage>,
}

#[derive(Serialize, Deserialize, AstraType)]
#[serde(rename_all = "camelCase")]
pub(crate) struct NetworkClose {
    pub code: u64,
    pub reason: String,
}

#[derive(Serialize, Deserialize, AstraType)]
#[serde(rename_all = "camelCase")]
pub(crate) struct NetworkMessage {
    pub sent: bool,
    pub binary: bool,
    pub data: String,
    pub size: u64,
    pub at: f64,
}

#[derive(Serialize, Deserialize, AstraType)]
#[serde(rename_all = "PascalCase")]
pub(crate) struct ScheduleReport {
    pub role: String,
    pub systems: Vec<ScheduleEntry>,
    pub conflicts: Vec<ScheduleConflict>,
    pub conflicts_dropped: u64,
    pub entities: Option<EntityWorld>,
}

#[derive(Serialize, Deserialize, AstraType)]
#[serde(rename_all = "PascalCase")]
pub(crate) struct ScheduleEntry {
    pub name: String,
    pub path: String,
    pub kind: String,
    pub stage: String,
    pub phase: String,
    pub order: u32,
    pub time_ms: f64,
    pub average_ms: f64,
    pub rows: u64,
    pub reads: Vec<String>,
    pub writes: Vec<String>,
    pub errors: Vec<ScheduleError>,
    pub status: String,
    pub interval: f64,
    pub sets: Vec<String>,
    pub parallel: bool,
}

#[derive(Serialize, Deserialize, AstraType)]
#[serde(rename_all = "PascalCase")]
pub(crate) struct ScheduleError {
    pub message: String,
    pub count: u64,
}

#[derive(Serialize, Deserialize, AstraType)]
#[serde(rename_all = "PascalCase")]
pub(crate) struct ScheduleConflict {
    pub phase: String,
    pub writers: Vec<String>,
    pub component: String,
    pub field: String,
    pub instance: String,
    pub frames: u64,
}

/// One script source's frame schedule.
#[derive(Serialize, Deserialize, AstraType)]
pub(crate) struct ScheduleSource {
    pub source: String,
    pub schedule: ScheduleReport,
}

/// The run's schedules, when they changed since the revision asked about.
#[derive(Serialize, Deserialize, AstraType)]
pub(crate) struct Schedules {
    pub revision: u64,
    /// None: the same as at that revision.
    pub sources: Option<Vec<ScheduleSource>>,
}

#[derive(Serialize, Deserialize, AstraType)]
struct Patch {
    patch: Option<DevToolsPatch>,
    process: Option<String>,
}

#[derive(Serialize, Deserialize, AstraType)]
struct Emulate {
    device: String,
}

#[derive(Serialize, Deserialize, AstraType)]
struct Since {
    since: Option<u64>,
}

#[derive(Serialize, Deserialize, AstraType)]
struct Call {
    key: u64,
}

pub(crate) static PLAYTEST: Domain<StudioHost, HostFailure> = Domain {
    name: "Playtest",
    doc: "Manages playtest sessions, client tools, device emulation and request inspection.",
    source: "crates/studio/src/host/playtest_contract.rs",
    codes: &["malformed", "unreadable"],
    operations: &[
        operation!("process.start" => "start", "Starts a playtest and returns its status. Rust projects build first.", Start => Run,
            |host: &StudioHost, request: Start| {
                let mut payload = serde_json::to_value(&request).unwrap_or(Value::Null);
                payload["action"] = json!("start");
                payload["devtools"] = request.devtools.as_ref().map_or(Value::Null, DevToolsPatch::wire);
                host.playtest_answer("process.playtest", &payload)
            }, HostFailure::malformed),
        operation!("process.stop" => "stop", "Stops the run, or cancels the build it waits for.", () => Run,
            |host: &StudioHost, (): ()| host.playtest_answer("process.playtest", &json!({ "action": "stop" })), HostFailure::malformed),
        operation!("process.run" => "run", "Current playtest status.", () => Run,
            |host: &StudioHost, (): ()| host.playtest_answer("process.playtest", &json!({ "action": "state" })), HostFailure::malformed),
        operation!("process.devtools" => "devtools", "Changes the running clients' dev tools (none: only says how they are).", Patch => DevToolsState,
            |host: &StudioHost, request: Patch| {
                let payload = json!({
                    "patch": request.patch.as_ref().map_or(Value::Null, DevToolsPatch::wire),
                    "process": request.process,
                });
                host.playtest_answer("process.devtools", &payload)
            }, HostFailure::malformed),
        operation!("process.emulate" => "emulate", "Device to emulate in subsequent desktop playtests.", Emulate => Emulation,
            |host: &StudioHost, request: Emulate| host.playtest_answer("process.emulate", &request), HostFailure::malformed),
        operation!("process.vr" => "vr", "The project's VR support and the machine's OpenXR runtime.", () => Vr,
            |host: &StudioHost, (): ()| host.playtest_answer("process.vr", &Value::Null), HostFailure::malformed),
        operation!("process.network" => "network", "The run's HTTP calls, when they changed since `since`.", Since => Network,
            |host: &StudioHost, request: Since| host.playtest_answer("process.network", &request), HostFailure::malformed),
        operation!("process.networkCall" => "networkCall", "One call in full: headers, bodies, messages.", Call => Option<NetworkDetail>,
            |host: &StudioHost, request: Call| host.playtest_answer("process.networkCall", &request), HostFailure::malformed),
        operation!("process.clearNetwork" => "clearNetwork", "Forgets the run's calls.", () => Nothing,
            |host: &StudioHost, (): ()| host.playtest_answer::<_, Value>("process.clearNetwork", &Value::Null).map(|_| Nothing), HostFailure::malformed),
        operation!("process.schedule" => "schedule", "The run's schedules, when they changed since `since`.", Since => Schedules,
            |host: &StudioHost, request: Since| host.playtest_answer("process.schedule", &request), HostFailure::malformed),
    ],
    events: &[],
};

impl StudioHost {
    fn playtest_answer<R: Serialize, T: DeserializeOwned>(
        &self,
        wire: &str,
        request: &R,
    ) -> Result<T, HostFailure> {
        let payload = serde_json::to_value(request).unwrap_or(Value::Null);
        let answer = self
            .process_invoke(wire, &payload)
            .map_err(|problem| HostFailure::new("failed", problem))?;
        read(wire, answer)
    }
}
