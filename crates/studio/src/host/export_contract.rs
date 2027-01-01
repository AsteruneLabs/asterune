use std::collections::BTreeMap;

use asterune_game_core::HostFailure;
use asterune_luau_contract::{AstraType, Domain, Event, Nothing, operation, shape_of};
use serde::{Deserialize, Serialize, de::DeserializeOwned};
use serde_json::{Value, json};

use super::StudioHost;
use super::document_contract::read;
use crate::doctor;

/// A platform Studio can export to, and whether it can now.
#[derive(Serialize, Deserialize, AstraType)]
#[serde(rename_all = "camelCase")]
pub(crate) struct Target {
    pub key: String,
    pub label: String,
    /// True if Studio found a matching player template.
    pub available: bool,
    pub template: Option<String>,
    pub engine: Option<String>,
    pub profile: Option<String>,
    pub problem: Option<String>,
    pub preset: Option<String>,
    /// Template content unused by the current profile.
    pub unused: Option<String>,
    /// The machine Studio runs on.
    pub host: bool,
    /// The chosen build profile lists it.
    pub in_profile: bool,
}

/// Current build settings in the Export window.
#[derive(Serialize, Deserialize, AstraType)]
#[serde(rename_all = "camelCase")]
pub(crate) struct Options {
    pub configuration: String,
    pub layout: String,
    pub encrypt: bool,
    pub embed: bool,
    pub network: String,
    /// `auto` or `off`.
    pub textures: String,
    /// `full` or `baked` (Objects wear their material bakes).
    pub materials: String,
    /// `auto` or `off`.
    pub audio: String,
    pub cooking: String,
    pub package: Vec<String>,
    pub sealed: bool,
    /// The configuration decides the player.
    pub locked: bool,
    pub compiles: bool,
    pub keeps_names: bool,
}

#[derive(Serialize, Deserialize, AstraType)]
pub(crate) struct Base {
    pub configuration: String,
}

/// Source of the export encryption key.
#[derive(Serialize, Deserialize, AstraType)]
pub(crate) struct Key {
    /// `environment`, `project` or `new`.
    pub source: String,
    pub fingerprint: Option<String>,
}

/// A signing setup a profile names.
#[derive(Serialize, Deserialize, AstraType)]
pub(crate) struct Signing {
    pub name: String,
    /// The profiles file defines it.
    pub defined: bool,
    pub steps: u64,
}

/// The build profile exports use now.
#[derive(Serialize, Deserialize, AstraType)]
#[serde(rename_all = "camelCase")]
pub(crate) struct ChosenBuild {
    pub id: String,
    pub label: String,
    pub product: String,
    pub product_label: String,
    pub cooking: String,
    pub package: Vec<String>,
    pub icon: Option<String>,
    pub builtin: bool,
    pub signing: Option<Signing>,
}

/// A build profile there is to choose.
#[derive(Serialize, Deserialize, AstraType)]
pub(crate) struct Build {
    pub id: String,
    pub label: String,
    pub product: String,
    pub player: String,
    pub configuration: String,
    pub builtin: bool,
    pub targets: Vec<String>,
}

/// The Export window.
#[derive(Serialize, Deserialize, AstraType)]
#[serde(rename_all = "camelCase")]
pub(crate) struct State {
    pub name: String,
    pub file_name: String,
    pub directory: String,
    pub targets: Vec<Target>,
    /// Selected export targets.
    pub chosen: Vec<String>,
    pub open_folder: bool,
    /// Browser exports download the result directly.
    pub downloads: bool,
    /// The player profile: `release` or `debug`.
    pub profile: String,
    pub options: Options,
    /// Profile overrides in edit order.
    pub changed: Value,
    pub base: Base,
    pub key: Key,
    /// The builds already in the export folder, newest first.
    pub history: Vec<HistoryEntry>,
    pub game: bool,
    pub place: Option<String>,
    pub pending: bool,
    pub vr: String,
    pub templates_env: String,
    pub templates_directory: String,
    pub build: ChosenBuild,
    pub builds: Vec<Build>,
    pub profiles_file: String,
    pub profiles_path: String,
    pub version: String,
    pub profiles_written: bool,
    pub profiles_problem: Option<String>,
    pub profile_warnings: Vec<String>,
}

/// Something the check found.
#[derive(Serialize, Deserialize, AstraType)]
pub(crate) struct Finding {
    pub severity: String,
    pub code: String,
    pub subject: String,
    pub message: String,
    pub repair: String,
    pub target: Option<String>,
}

/// Pre-export validation results.
#[derive(Serialize, Deserialize, AstraType)]
pub(crate) struct Preflight {
    pub clear: bool,
    pub findings: Vec<Finding>,
    pub problem: Option<String>,
}

#[derive(Serialize, Deserialize, AstraType)]
#[serde(rename_all = "camelCase")]
pub(crate) struct HistoryEntry {
    pub report: String,
    pub product: String,
    pub exists: bool,
    pub target: String,
    pub label: String,
    pub build_id: String,
    pub built_at: String,
    pub configuration: String,
    pub profile: String,
    pub version: String,
    pub bytes: u64,
    pub sealed: bool,
    pub warnings: usize,
}

#[derive(Serialize, Deserialize, AstraType)]
#[serde(rename_all = "camelCase")]
pub(crate) struct ExportFolder {
    pub directory: String,
}

#[derive(Serialize, Deserialize, AstraType)]
#[serde(rename_all = "camelCase")]
pub(crate) struct ExportProgress {
    #[astra(id = "TaskId")]
    pub task: u64,
    pub step: String,
    pub target: Option<String>,
    pub label: Option<String>,
    pub index: usize,
    pub total: usize,
}

#[derive(Serialize, Deserialize, AstraType)]
#[serde(rename_all = "camelCase")]
pub(crate) struct ExportPreflight {
    #[astra(id = "TaskId")]
    pub task: u64,
    pub preflight: Preflight,
}

#[derive(Serialize, Deserialize, AstraType)]
#[serde(rename_all = "camelCase")]
pub(crate) struct ExportFailed {
    pub error: String,
}

#[derive(Serialize, Deserialize, AstraType)]
#[serde(rename_all = "camelCase")]
pub(crate) struct ExportDone {
    pub outcome: Outcome,
}

#[derive(Serialize, Deserialize, AstraType)]
#[serde(rename_all = "camelCase")]
pub(crate) struct Outcome {
    pub directory: String,
    pub written: Vec<Product>,
    pub skipped: Vec<Skipped>,
    pub warnings: Vec<Finding>,
}

#[derive(Serialize, Deserialize, AstraType)]
#[serde(rename_all = "camelCase")]
pub(crate) struct Product {
    pub target: String,
    pub path: String,
    pub report: String,
    pub packages: Vec<String>,
    pub signed: bool,
    pub bytes: u64,
    pub volume: Option<Volume>,
    pub protection: Option<Protection>,
    pub configuration: Option<String>,
}

#[derive(Serialize, Deserialize, AstraType)]
#[serde(rename_all = "camelCase")]
pub(crate) struct Skipped {
    pub target: String,
    pub reason: String,
}

#[derive(Serialize, Deserialize, AstraType)]
#[serde(rename_all = "camelCase")]
pub(crate) struct Volume {
    pub embedded: bool,
    pub sealed: bool,
    pub entries: usize,
    pub raw_bytes: u64,
    pub stored_bytes: u64,
    pub breakdown: Option<BTreeMap<String, u64>>,
}

#[derive(Serialize, Deserialize, AstraType)]
#[serde(rename_all = "camelCase")]
pub(crate) struct Protection {
    pub compiled_scripts: usize,
    pub sealed_with: Option<String>,
    pub player_locked: Option<bool>,
}

#[derive(Serialize, Deserialize, AstraType)]
#[serde(rename_all = "camelCase")]
pub(crate) struct Cooking {
    #[serde(default)]
    pub textures_compressed: usize,
    #[serde(default)]
    pub sounds_encoded: usize,
    #[serde(default)]
    pub materials_compiled: usize,
}

#[derive(Serialize, Deserialize, AstraType)]
#[serde(rename_all = "camelCase")]
pub(crate) struct Report {
    pub build_id: String,
    pub built_at: String,
    pub profile: ReportProfile,
    pub engine: ReportEngine,
    pub template: ReportTemplate,
    pub content: ReportContent,
    pub outputs: Vec<ReportFile>,
}

#[derive(Serialize, Deserialize, AstraType)]
#[serde(rename_all = "camelCase")]
pub(crate) struct ReportProfile {
    pub configuration: String,
}

#[derive(Serialize, Deserialize, AstraType)]
#[serde(rename_all = "camelCase")]
pub(crate) struct ReportEngine {
    pub version: String,
    pub commit: String,
}

#[derive(Serialize, Deserialize, AstraType)]
#[serde(rename_all = "camelCase")]
pub(crate) struct ReportTemplate {
    pub engine_version: Option<String>,
}

#[derive(Serialize, Deserialize, AstraType)]
#[serde(rename_all = "camelCase")]
pub(crate) struct ReportContent {
    pub protection: Protection,
    pub volume: Option<Volume>,
    pub cooking: Option<Cooking>,
}

#[derive(Serialize, Deserialize, AstraType)]
#[serde(rename_all = "camelCase")]
pub(crate) struct ReportFile {
    pub path: String,
    pub bytes: u64,
}

/// A check run as a task: its answer comes as an `exportPreflight` event.
#[derive(Serialize, Deserialize, AstraType)]
pub(crate) struct Started {
    #[astra(id = "TaskId")]
    pub task: u64,
}

/// A check asked for as a task: started, or answered at once (when there
/// was nothing to pack).
#[derive(Serialize, Deserialize, AstraType)]
#[serde(tag = "kind", rename_all = "camelCase")]
pub(crate) enum Checked {
    Started {
        #[astra(id = "TaskId")]
        task: u64,
    },
    Answered {
        preflight: Preflight,
    },
}

#[derive(Serialize, Deserialize, AstraType)]
pub(crate) struct Command {
    pub command: String,
}

/// What to export.
#[derive(Serialize, Deserialize, AstraType)]
#[serde(rename_all = "camelCase")]
pub(crate) struct Spec {
    pub targets: Vec<String>,
    pub name: Option<String>,
}

/// An export to run.
#[derive(Serialize, Deserialize, AstraType)]
#[serde(rename_all = "camelCase")]
pub(crate) struct Run {
    pub targets: Vec<String>,
    pub name: Option<String>,
    pub directory: Option<String>,
    pub build: Option<String>,
    pub profile: Option<String>,
    pub open_folder: Option<bool>,
}

#[derive(Serialize, Deserialize, AstraType)]
struct Id {
    id: String,
}

/// Window-specific profile override in the format used by the profile file.
#[derive(Serialize, Deserialize, AstraType)]
#[serde(tag = "field", rename_all = "camelCase")]
enum OptionChange {
    Configuration {
        value: String,
    },
    Layout {
        value: String,
    },
    Encrypt {
        value: bool,
    },
    Embed {
        value: bool,
    },
    Network {
        value: String,
    },
    /// `auto` or `off`.
    Textures {
        value: String,
    },
    Materials {
        value: String,
    },
    /// `auto` or `off`.
    Audio {
        value: String,
    },
    Cooking {
        value: String,
    },
    Package {
        value: Vec<String>,
    },
}

#[derive(Serialize, Deserialize, AstraType)]
struct Change {
    change: OptionChange,
}

fn overrides(change: &OptionChange) -> Value {
    let (field, value) = match change {
        OptionChange::Configuration { value } => ("configuration", json!(value)),
        OptionChange::Layout { value } => ("layout", json!(value)),
        OptionChange::Encrypt { value } => ("encrypt", json!(value)),
        OptionChange::Embed { value } => ("embed", json!(value)),
        OptionChange::Network { value } => ("network", json!(value)),
        OptionChange::Textures { value } => ("textures", json!(value)),
        OptionChange::Materials { value } => ("materials", json!(value)),
        OptionChange::Audio { value } => ("audio", json!(value)),
        OptionChange::Cooking { value } => ("cooking", json!(value)),
        OptionChange::Package { value } => ("package", json!(value)),
    };
    json!({ "options": { field: value } })
}

#[derive(Serialize, Deserialize, AstraType)]
struct Folder {
    directory: String,
}

#[derive(Serialize, Deserialize, AstraType)]
struct Player {
    profile: String,
}

#[derive(Serialize, Deserialize, AstraType)]
struct Path {
    path: String,
}

#[derive(Serialize, Deserialize, AstraType)]
struct MaybePath {
    path: Option<String>,
}

fn backgrounded<R: Serialize>(request: &R) -> Value {
    let mut payload = serde_json::to_value(request).unwrap_or(Value::Null);
    payload["background"] = json!(true);
    payload
}

pub(crate) static EXPORT: Domain<StudioHost, HostFailure> = Domain {
    name: "Export",
    doc: "Configures build profiles, validates exports and runs builds in the background.",
    source: "crates/studio/src/host/export_contract.rs",
    codes: &["malformed", "unreadable"],
    operations: &[
        operation!("export.state" => "state", "The Export window.", () => State,
            |host: &StudioHost, (): ()| host.export_answer("export.state", &Value::Null), HostFailure::malformed),
        operation!("export.build" => "setBuild", "Selects a different build profile and applies its options.", Id => State,
            |host: &StudioHost, request: Id| host.export_answer("export.build", &request), HostFailure::malformed),
        operation!("export.options" => "setOption", "Changes one of the chosen profile's options for this window.", Change => State,
            |host: &StudioHost, request: Change| host.export_answer("export.options", &overrides(&request.change)), HostFailure::malformed),
        operation!("export.resetOptions" => "resetOptions", "Puts the options back to what the profile says.", () => State,
            |host: &StudioHost, (): ()| host.export_answer("export.resetOptions", &Value::Null), HostFailure::malformed),
        operation!("export.playerProfile" => "setPlayerProfile", "Exports the release or the debug player.", Player => State,
            |host: &StudioHost, request: Player| host.export_answer("export.playerProfile", &request), HostFailure::malformed),
        operation!("export.pick" => "chooseFolder", "Opens a folder picker and reports the selection through `exportFolder`.", () => Nothing,
            |host: &StudioHost, (): ()| host.export_answer::<_, Value>("export.pick", &Value::Null).map(|_| Nothing), HostFailure::malformed),
        operation!("export.folder" => "setFolder", "Exports to `directory` from now on.", Folder => State,
            |host: &StudioHost, request: Folder| host.export_answer("export.pick", &request), HostFailure::malformed),
        operation!("export.preflight" => "preflight", "Validates the current export configuration.", Spec => Preflight,
            |host: &StudioHost, request: Spec| host.export_answer("export.preflight", &request), HostFailure::malformed),
        operation!("export.check" => "check", "The same check as a task (it packs every place): its answer comes as an `exportPreflight` event.", Spec => Checked,
            |host: &StudioHost, request: Spec| {
                let answer: Value = host.export_answer("export.preflight", &backgrounded(&request))?;
                if answer["pending"] == true {
                    read("export.check", json!({ "kind": "started", "task": answer["task"] }))
                } else {
                    read("export.check", json!({ "kind": "answered", "preflight": answer }))
                }
            }, HostFailure::malformed),
        operation!("export.cli" => "cli", "The command line that exports the same.", Spec => Command,
            |host: &StudioHost, request: Spec| host.export_answer("export.cli", &request), HostFailure::malformed),
        operation!("export.start" => "start", "Starts the export on a task of its own: progress, the outcome and a failure come as exportProgress, exportDone and exportFailed events.", Run => Started,
            |host: &StudioHost, request: Run| host.export_answer("export.run", &backgrounded(&request)), HostFailure::malformed),
        operation!("export.report" => "report", "Returns the build report.", Path => Report,
            |host: &StudioHost, request: Path| host.export_answer("export.report", &request), HostFailure::malformed),
        operation!("export.doctor" => "doctor", "Checks this machine for export problems.", () => doctor::Diagnosis,
            |host: &StudioHost, (): ()| host.export_answer("export.doctor", &Value::Null), HostFailure::malformed),
        operation!("export.writeProfiles" => "writeProfiles", "Writes a starter profiles file.", () => State,
            |host: &StudioHost, (): ()| host.export_answer("export.writeProfiles", &Value::Null), HostFailure::malformed),
        operation!("export.play" => "play", "Opens a web export in the browser, from a server on this machine.", Path => Nothing,
            |host: &StudioHost, request: Path| host.export_answer::<_, Value>("export.play", &request).map(|_| Nothing), HostFailure::malformed),
        operation!("export.reveal" => "reveal", "Shows a path (the export folder by default) in the file manager.", MaybePath => Nothing,
            |host: &StudioHost, request: MaybePath| host.export_answer::<_, Value>("export.reveal", &request).map(|_| Nothing), HostFailure::malformed),
    ],
    events: &[
        Event {
            wire: "exportFolder",
            client: "onFolder",
            doc: "The folder chosen for export.",
            payload: shape_of::<ExportFolder>,
        },
        Event {
            wire: "exportPlayers",
            client: "onPlayers",
            doc: "The players there are to export with have changed.",
            payload: shape_of::<Nothing>,
        },
        Event {
            wire: "exportProgress",
            client: "onProgress",
            doc: "The current step of a running export.",
            payload: shape_of::<ExportProgress>,
        },
        Event {
            wire: "exportPreflight",
            client: "onPreflight",
            doc: "The findings of the background check.",
            payload: shape_of::<ExportPreflight>,
        },
        Event {
            wire: "exportDone",
            client: "onDone",
            doc: "The platforms written and skipped.",
            payload: shape_of::<ExportDone>,
        },
        Event {
            wire: "exportFailed",
            client: "onFailed",
            doc: "Why the export stopped.",
            payload: shape_of::<ExportFailed>,
        },
    ],
};

impl StudioHost {
    fn export_answer<R: Serialize, T: DeserializeOwned>(
        &self,
        wire: &str,
        request: &R,
    ) -> Result<T, HostFailure> {
        let payload = serde_json::to_value(request).unwrap_or(Value::Null);
        let answer = self
            .export_invoke(wire, &payload)
            .map_err(|problem| HostFailure::new("failed", problem))?;
        read(wire, answer)
    }
}
