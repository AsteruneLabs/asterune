use asterune_game_core::HostFailure;
use asterune_luau_contract::{AstraType, Domain, Nothing, operation};
use serde::{Deserialize, Serialize, de::DeserializeOwned};
use serde_json::Value;

use super::StudioHost;
use super::document_contract::{Subject, TreeRow, TreeStep, read};

/// Most recent clock reading from one process.
#[derive(Serialize, Deserialize, AstraType)]
#[serde(rename_all = "camelCase")]
pub(crate) struct Clock {
    pub label: String,
    /// Frames simulated since the game started.
    pub frame: u64,
    /// The world's clock, in seconds.
    pub time: f64,
    pub paused: bool,
    pub speed: f64,
    /// The frame of the mirror Live mode reads, when there is one.
    pub mirror: Option<u64>,
    /// Snapshot revision. Each snapshot gets a new revision, even within the same frame.
    pub mirror_revision: Option<u64>,
    /// Process identity. Restarting a process creates a new world with independent IDs.
    pub generation: Option<u64>,
    /// The scenes loaded into its World.
    #[serde(default)]
    pub scenes: Vec<LiveScene>,
    /// Current state of the Movement component monitored by `watch`.
    #[serde(default)]
    pub movement: Option<MovementDebug>,
    /// The current Camera's brain, while a Camera or a rig is watched.
    #[serde(default)]
    pub camera: Option<CameraDebug>,
}

/// The current Camera's brain, as the Live panel's camera debugger shows it.
#[derive(Serialize, Deserialize, AstraType)]
#[serde(rename_all = "camelCase")]
pub(crate) struct CameraDebug {
    pub camera: u64,
    /// The rig it shows, if any.
    pub live: Option<u64>,
    pub live_name: Option<String>,
    /// The rig Solo shows above the others, if any.
    pub solo: Option<u64>,
    pub blend: Option<CameraBlendDebug>,
    /// Every rig in the World, highest priority first.
    pub rigs: Vec<CameraRigDebug>,
    /// The impulses shaking it now.
    pub impulses: Vec<CameraImpulseDebug>,
    /// Combined shake strength.
    pub shake: f64,
    /// The brain's clock, in seconds.
    pub time: f64,
    /// A sample every tenth of a second, oldest first (ten seconds).
    pub history: Vec<CameraSampleDebug>,
    /// The time the paused picture was scrubbed to, if it was.
    pub scrubbed: Option<f64>,
}

/// A blend in progress: from which rig, how far.
#[derive(Serialize, Deserialize, AstraType)]
#[serde(rename_all = "camelCase")]
pub(crate) struct CameraBlendDebug {
    pub from: Option<u64>,
    pub from_name: Option<String>,
    pub elapsed: f64,
    pub duration: f64,
    pub style: u64,
}

/// A rig, as the brain ranks it.
#[derive(Serialize, Deserialize, AstraType)]
#[serde(rename_all = "camelCase")]
pub(crate) struct CameraRigDebug {
    pub id: u64,
    pub name: Option<String>,
    pub priority: f64,
    pub enabled: bool,
    /// On one of the Camera's channels.
    pub on_channel: bool,
    pub live: bool,
}

/// An impulse in flight.
#[derive(Serialize, Deserialize, AstraType)]
pub(crate) struct CameraImpulseDebug {
    pub source: u64,
    pub name: Option<String>,
    pub strength: f64,
    pub age: f64,
    pub duration: f64,
}

/// The brain at one moment.
#[derive(Serialize, Deserialize, AstraType)]
#[serde(rename_all = "camelCase")]
pub(crate) struct CameraSampleDebug {
    pub time: f64,
    pub live: Option<u64>,
    /// A blend's rig it left, and how far it had gone (0 to 1).
    pub from: Option<u64>,
    pub weight: Option<f64>,
    pub shake: f64,
    pub position: Option<[f64; 3]>,
    pub field_of_view: Option<f64>,
}

/// A watched Movement, as the Live panel's Movement debugger shows it.
#[derive(Serialize, Deserialize, AstraType)]
#[serde(rename_all = "camelCase")]
pub(crate) struct MovementDebug {
    pub id: u64,
    pub name: Option<String>,
    /// Walk, Fall, Swim, Climb, Fly, Seated, None, or a custom mode's name.
    pub mode: String,
    /// Predicted by this client from its inputs.
    pub predicted: bool,
    pub intent: MovementIntentDebug,
    pub position: Option<[f64; 3]>,
    pub velocity: Option<[f64; 3]>,
    /// Across the ground, metres a second.
    pub speed: Option<f64>,
    pub grounded: bool,
    pub floor_normal: Option<[f64; 3]>,
    pub airtime: f64,
    /// Names of active layered moves.
    pub moves: Vec<String>,
    pub goal: Option<MovementGoalDebug>,
    /// Mode changes, oldest first.
    pub transitions: Vec<ModeTransitionDebug>,
    /// Prediction corrections, oldest first.
    pub corrections: Vec<CorrectionDebug>,
}

/// Current Movement command.
#[derive(Serialize, Deserialize, AstraType)]
pub(crate) struct MovementIntentDebug {
    #[serde(rename = "move")]
    pub direction: [f64; 3],
    pub jump: bool,
    pub relative: bool,
}

/// Movement destination.
#[derive(Serialize, Deserialize, AstraType)]
pub(crate) struct MovementGoalDebug {
    pub id: u64,
    pub waypoints: Vec<[f64; 3]>,
}

/// One mode change, with why.
#[derive(Serialize, Deserialize, AstraType)]
pub(crate) struct ModeTransitionDebug {
    /// The world's clock, in seconds.
    pub time: f64,
    pub from: String,
    pub to: String,
    pub reason: String,
}

/// One prediction correction: how far it was put and how many ticks were
/// stepped again.
#[derive(Serialize, Deserialize, AstraType)]
pub(crate) struct CorrectionDebug {
    pub time: f64,
    pub error: f64,
    pub ticks: u64,
}

/// A scene loaded into a running World, as the Live panel lists it.
#[derive(Serialize, Deserialize, AstraType)]
#[serde(rename_all = "camelCase")]
pub(crate) struct LiveScene {
    pub handle: u64,
    pub key: String,
    pub main: bool,
    /// Loading, Loaded, Unloading or Failed.
    pub state: String,
    /// The players it is for (everyone when none).
    pub players: Option<Vec<i64>>,
    /// Instance count for the subtree.
    pub instances: u64,
    pub load_seconds: Option<f64>,
    pub error: Option<String>,
}

/// The game as the transport bar shows it.
#[derive(Serialize, Deserialize, AstraType)]
pub(crate) struct State {
    pub running: bool,
    /// The game takes inspection (pause, step, Live mode).
    pub inspected: bool,
    /// The main client's label.
    pub main: Option<String>,
    pub processes: Vec<Clock>,
}

/// A client shown in the viewport.
#[derive(Serialize, Deserialize, AstraType)]
#[serde(rename_all = "camelCase")]
pub(crate) struct View {
    pub label: String,
    /// The picture's content id.
    pub content: String,
    pub width: f64,
    pub height: f64,
    pub ready: bool,
    pub fps: f64,
    pub latency_ms: f64,
}

#[derive(Serialize, Deserialize, AstraType)]
pub(crate) struct Views {
    pub views: Vec<View>,
    /// The one the viewport shows.
    pub shown: Option<String>,
}

/// Source of the simulation clock.
#[derive(Serialize, Deserialize, AstraType)]
#[serde(tag = "op", rename_all = "camelCase")]
pub(crate) enum Command {
    Pause,
    Resume,
    Step { frames: u64 },
    Speed { value: f64 },
    Snapshot,
    Live { rate: f64 },
    UnloadScene { handle: u64 },
    ReloadScene { handle: u64 },
    Watch { id: Option<u64> },
    Solo { id: Option<u64> },
    ScrubCamera { time: Option<f64> },
}

/// The Live Explorer's rows: every one, what changed since `known`, or the
/// same; `frame` is the snapshot they were read from.
#[derive(Serialize, Deserialize, AstraType)]
pub(crate) struct Tree {
    pub key: String,
    #[serde(default)]
    pub same: bool,
    pub plan: Option<Vec<TreeStep>>,
    pub rows: Option<Vec<TreeRow>>,
    pub frame: Option<u64>,
}

/// An instance a search found anywhere in the running world.
#[derive(Serialize, Deserialize, AstraType)]
pub(crate) struct Found {
    pub id: u64,
    pub name: String,
    pub class: String,
    pub path: Option<String>,
}

#[derive(Serialize, Deserialize, AstraType)]
pub(crate) struct Search {
    pub rows: Vec<Found>,
    /// It found more than it lists.
    #[serde(default)]
    pub more: bool,
    pub frame: Option<u64>,
}

/// An instance's properties in the running world, grouped as Properties
/// shows the place's.
#[derive(Serialize, Deserialize, AstraType)]
pub(crate) struct Properties {
    pub groups: Vec<Value>,
    pub frame: Option<u64>,
    /// It is not in the world any more.
    #[serde(default)]
    pub gone: bool,
}

#[derive(Serialize, Deserialize, AstraType)]
struct Process {
    process: Option<String>,
}

#[derive(Serialize, Deserialize, AstraType)]
struct CommandOf {
    command: Command,
    process: Option<String>,
}

#[derive(Serialize, Deserialize, AstraType)]
struct TreeOf {
    #[serde(default)]
    open: Vec<u64>,
    known: Option<String>,
    process: Option<String>,
}

#[derive(Serialize, Deserialize, AstraType)]
struct SearchOf {
    query: String,
    process: Option<String>,
}

#[derive(Serialize, Deserialize, AstraType)]
struct Of {
    id: u64,
    process: Option<String>,
}

#[derive(Serialize, Deserialize, AstraType)]
struct SubjectOf {
    ids: Vec<u64>,
    process: Option<String>,
}

#[derive(Serialize, Deserialize, AstraType)]
struct Set {
    id: u64,
    name: String,
    value: Value,
    process: Option<String>,
    generation: Option<u64>,
}

/// Edit submitted to the running game.
#[derive(Serialize, Deserialize, AstraType)]
pub(crate) struct Sent {
    /// Number of changes applied. Zero indicates the requested state already matched.
    pub sent: u64,
}

#[derive(Serialize, Deserialize, AstraType)]
struct ShowView {
    label: String,
}

pub(crate) static LIVE: Domain<StudioHost, HostFailure> = Domain {
    name: "Live",
    doc: "Controls the simulation clock and inspects or edits instances in a running game.",
    source: "crates/studio/src/host/live_contract.rs",
    codes: &["malformed", "unreadable"],
    operations: &[
        operation!("live.state" => "state", "Every process's clock (`process`: whose mirror Live mode follows).", Process => State,
            |host: &StudioHost, request: Process| host.live_answer("live.state", &request), HostFailure::malformed),
        operation!("live.views" => "views", "The clients shown in the viewport, and which it shows.", () => Views,
            |host: &StudioHost, (): ()| host.live_answer("live.views", &Value::Null), HostFailure::malformed),
        operation!("live.command" => "command", "Drives one process's clock (the main client's when none).", CommandOf => Nothing,
            |host: &StudioHost, request: CommandOf| {
                let mut payload = serde_json::to_value(&request.command).unwrap_or(Value::Null);
                payload["process"] = serde_json::to_value(&request.process).unwrap_or(Value::Null);
                host.live_answer::<_, Value>("live.command", &payload).map(|_| Nothing)
            }, HostFailure::malformed),
        operation!("live.tree" => "tree", "The Live Explorer's rows with `open` expanded.", TreeOf => Tree,
            |host: &StudioHost, request: TreeOf| host.live_answer("live.tree", &request), HostFailure::malformed),
        operation!("live.search" => "search", "Instances anywhere in the running world whose name holds `query`.", SearchOf => Search,
            |host: &StudioHost, request: SearchOf| host.live_answer("live.search", &request), HostFailure::malformed),
        operation!("live.properties" => "properties", "An instance's properties in the running world.", Of => Properties,
            |host: &StudioHost, request: Of| host.live_answer("live.properties", &request), HostFailure::malformed),
        operation!("live.subject" => "subject", "Returns selection details for menu actions.", SubjectOf => Option<Subject>,
            |host: &StudioHost, request: SubjectOf| host.live_answer("live.subject", &request), HostFailure::malformed),
        operation!("live.path" => "path", "Returns the instance path in the running world.", Of => Option<String>,
            |host: &StudioHost, request: Of| host.live_answer("live.path", &request), HostFailure::malformed),
        operation!("live.set" => "set", "Writes a property of an instance in the running game: how many changes it sent.", Set => Sent,
            |host: &StudioHost, request: Set| host.live_answer("live.set", &request), HostFailure::malformed),
        operation!("process.showView" => "showView", "Shows a client in the viewport.", ShowView => Nothing,
            |host: &StudioHost, request: ShowView| {
                let payload = serde_json::to_value(&request).unwrap_or(Value::Null);
                host.process_invoke("process.showView", &payload)
                    .map(|_| Nothing)
                    .map_err(|problem| HostFailure::new("failed", problem))
            }, HostFailure::malformed),
    ],
    events: &[],
};

impl StudioHost {
    fn live_answer<R: Serialize, T: DeserializeOwned>(
        &self,
        wire: &str,
        request: &R,
    ) -> Result<T, HostFailure> {
        let payload = serde_json::to_value(request).unwrap_or(Value::Null);
        let answer = self
            .live_invoke(wire, &payload)
            .map_err(|problem| HostFailure::new("failed", problem))?;
        read(wire, answer)
    }
}
