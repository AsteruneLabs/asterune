use std::collections::BTreeMap;

use asterune_engine::player_settings;
use asterune_game_core::HostFailure;
use asterune_luau_contract::{AstraType, Declaration, Domain, Nothing, Registry, Shape, operation};
use serde::{Deserialize, Serialize, de::DeserializeOwned};
use serde_json::{Value, json};

use super::{StudioHost, document_contract::read, game_settings::GameGroup};
use crate::settings::{self, Kind};

type Values = BTreeMap<String, Value>;

#[derive(Clone, Copy, Serialize, Deserialize, AstraType)]
#[serde(rename_all = "camelCase")]
enum PreferenceScope {
    Studio,
    Client,
}

impl PreferenceScope {
    fn name(self) -> &'static str {
        match self {
            Self::Studio => "studio",
            Self::Client => "client",
        }
    }
}

/// Stored setting value. The settings page supplies the editor and localized text.
#[derive(Clone, Serialize, Deserialize, AstraType)]
#[serde(tag = "kind", rename_all = "camelCase")]
enum StoredKind {
    Boolean {
        default: bool,
    },
    Number {
        default: f64,
        min: f64,
        max: f64,
        step: f64,
    },
    Choice {
        default: String,
        choices: Vec<String>,
    },
    Text {
        default: String,
    },
    Color {
        default: [f64; 3],
    },
    Vector2 {
        default: [f64; 2],
    },
    Vector3 {
        default: [f64; 3],
    },
    Object,
}

#[derive(Clone, Serialize, Deserialize, AstraType)]
struct Descriptor {
    scope: PreferenceScope,
    key: PreferenceKey,
    stored: StoredKind,
}

#[derive(Clone, Serialize, Deserialize, AstraType)]
#[serde(tag = "kind", rename_all = "camelCase")]
enum PreferenceKey {
    Boolean { name: BooleanKey },
    Number { name: NumberKey },
    Choice { name: ChoiceKey },
    Object { name: ObjectKey },
}

impl PreferenceKey {
    fn name(&self) -> &str {
        match self {
            Self::Boolean { name } => &name.0,
            Self::Number { name } => &name.0,
            Self::Choice { name } => &name.0,
            Self::Object { name } => &name.0,
        }
    }
}

fn studio_kinds() -> impl Iterator<Item = (&'static str, StoredKind)> {
    settings::kinds().map(|(name, kind)| {
        let stored = match kind {
            Kind::Flag(default) => StoredKind::Boolean { default: *default },
            Kind::Number {
                default,
                min,
                max,
                step,
            } => StoredKind::Number {
                default: *default,
                min: *min,
                max: *max,
                step: *step,
            },
            Kind::Choice { default, choices } => StoredKind::Choice {
                default: (*default).to_owned(),
                choices: choices.iter().map(|choice| (*choice).to_owned()).collect(),
            },
            Kind::Layout => StoredKind::Object,
        };
        (name, stored)
    })
}

const CLIENT_FLAGS: &[&str] = &[
    "vsync",
    "muteWhenUnfocused",
    "invertY",
    "highContrast",
    "reduceMotion",
];
const CLIENT_NUMBERS: &[(&str, f64, f64, f64)] = &[
    ("volume", 0.0, 1.0, 0.01),
    ("sensitivity", 0.05, 4.0, 0.05),
    ("uiScale", 0.5, 2.0, 0.05),
];
const CLIENT_CHOICES: &[(&str, &[&str])] = &[
    ("quality", &["low", "medium", "high", "ultra"]),
    ("focusRing", &["keyboard", "always"]),
    ("frameCap", &["30", "60", "120", "144", "240", "none"]),
    (
        "colorMode",
        &["none", "protanopia", "deuteranopia", "tritanopia"],
    ),
    (
        "antiAliasing",
        &[
            "auto", "taa", "msaa_taa", "msaa", "smaa_t2x", "smaa", "fxaa", "off",
        ],
    ),
    ("renderScale", &["auto", "100", "85", "75", "67", "50"]),
    ("dynamicResolution", &["auto", "on", "off"]),
    (
        "cloudQuality",
        &["auto", "ultra", "high", "medium", "low", "off"],
    ),
    ("rayTracing", &["auto", "on", "off"]),
    (
        "reflectionQuality",
        &["auto", "ultra", "high", "medium", "low"],
    ),
    ("shadows", &["auto", "on", "off"]),
    ("ambientOcclusion", &["auto", "on", "off"]),
    ("indirectLight", &["auto", "on", "off"]),
    ("globalIllumination", &["auto", "on", "off"]),
    ("volumetricFog", &["auto", "on", "off"]),
    ("glow", &["auto", "on", "off"]),
    ("msaaSamples", &["auto", "2", "4", "8"]),
    ("vsyncMode", &["fifo", "adaptive", "mailbox"]),
    ("upscaler", &["auto", "temporal", "spatial"]),
];

fn client_kinds() -> impl Iterator<Item = (&'static str, StoredKind)> {
    let defaults = player_settings::defaults();
    let flags = CLIENT_FLAGS.iter().map(|&name| {
        (
            name,
            StoredKind::Boolean {
                default: defaults[name].as_bool().expect("client flag has a default"),
            },
        )
    });
    let numbers = CLIENT_NUMBERS.iter().map(|&(name, min, max, step)| {
        (
            name,
            StoredKind::Number {
                default: defaults[name]
                    .as_f64()
                    .expect("client number has a default"),
                min,
                max,
                step,
            },
        )
    });
    let choices = CLIENT_CHOICES.iter().map(|&(name, choices)| {
        (
            name,
            StoredKind::Choice {
                default: defaults[name]
                    .as_str()
                    .expect("client choice has a default")
                    .to_owned(),
                choices: choices.iter().map(|choice| (*choice).to_owned()).collect(),
            },
        )
    });
    flags
        .chain(numbers)
        .chain(choices)
        .collect::<Vec<_>>()
        .into_iter()
}

fn registry() -> &'static [Descriptor] {
    static REGISTRY: std::sync::OnceLock<Vec<Descriptor>> = std::sync::OnceLock::new();
    REGISTRY.get_or_init(|| {
        let studio = studio_kinds().map(|(name, kind)| (PreferenceScope::Studio, name, kind));
        let client = client_kinds().map(|(name, kind)| (PreferenceScope::Client, name, kind));
        studio
            .chain(client)
            .map(|(scope, name, stored)| {
                let name = name.to_owned();
                let key = match &stored {
                    StoredKind::Boolean { .. } => PreferenceKey::Boolean {
                        name: BooleanKey(name),
                    },
                    StoredKind::Number { .. } => PreferenceKey::Number {
                        name: NumberKey(name),
                    },
                    StoredKind::Choice { .. } => PreferenceKey::Choice {
                        name: ChoiceKey(name),
                    },
                    StoredKind::Object => PreferenceKey::Object {
                        name: ObjectKey(name),
                    },
                    _ => unreachable!("this kind has no registered Studio or client preferences"),
                };
                Descriptor { scope, key, stored }
            })
            .collect()
    })
}

macro_rules! key {
    ($key:ident, $kind:path) => {
        #[derive(Clone, Serialize, Deserialize)]
        #[serde(transparent)]
        struct $key(String);

        impl AstraType for $key {
            fn shape(registry: &mut Registry) -> Shape {
                registry.declare(stringify!($key), |_| Declaration::Enum {
                    doc: "",
                    values: studio_kinds()
                        .chain(client_kinds())
                        .filter_map(|(name, stored)| matches!(stored, $kind { .. }).then_some(name))
                        .collect(),
                })
            }
        }
    };
}

key!(BooleanKey, StoredKind::Boolean);
key!(NumberKey, StoredKind::Number);
key!(ChoiceKey, StoredKind::Choice);
key!(ObjectKey, StoredKind::Object);

#[derive(Serialize, Deserialize, AstraType)]
#[serde(tag = "kind", rename_all = "camelCase")]
enum Edit {
    Boolean { key: BooleanKey, value: bool },
    Number { key: NumberKey, value: f64 },
    Choice { key: ChoiceKey, value: String },
    Object { key: ObjectKey, value: Value },
}

impl Edit {
    fn parts(self) -> (&'static str, String, Value) {
        match self {
            Self::Boolean { key, value } => ("boolean", key.0, json!(value)),
            Self::Number { key, value } => ("number", key.0, json!(value)),
            Self::Choice { key, value } => ("choice", key.0, json!(value)),
            Self::Object { key, value } => ("object", key.0, value),
        }
    }
}

#[derive(Serialize, Deserialize, AstraType)]
struct WritePreference {
    edit: Edit,
}

#[derive(Serialize, Deserialize, AstraType)]
#[serde(tag = "scope", rename_all = "camelCase")]
enum Delta {
    Studio { values: Values },
    Client { values: Values },
}

#[derive(Serialize, Deserialize, AstraType)]
#[serde(rename_all = "camelCase")]
struct State {
    studio: Values,
    client: Values,
    studio_defaults: Values,
    client_defaults: Values,
    project: ProjectInfo,
    multiplayer: MultiplayerInfo,
    vr: VrInfo,
    application: ApplicationInfo,
    runtime: RuntimeInfo,
    rendering: RenderingInfo,
    game_settings: Vec<GameGroup>,
    stats: SceneStats,
    about: AboutInfo,
}

#[derive(Serialize, Deserialize, AstraType)]
#[serde(rename_all = "camelCase")]
struct ProjectInfo {
    name: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    project_id: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    place: Option<String>,
    path: String,
    writable: bool,
    sources: Vec<String>,
    instances: u64,
    dirty: bool,
}

#[derive(Serialize, Deserialize, AstraType)]
#[serde(rename_all = "camelCase")]
struct AboutInfo {
    studio: String,
    engine: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    executable: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    preferences: Option<String>,
    project: String,
    project_path: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    place: Option<String>,
}

#[derive(Serialize, Deserialize, AstraType)]
#[serde(rename_all = "camelCase")]
struct MultiplayerInfo {
    game: bool,
    file: String,
    written: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    problem: Option<String>,
    places: Vec<String>,
    profiles: Vec<ServerProfile>,
}

#[derive(Serialize, Deserialize, AstraType)]
#[serde(rename_all = "camelCase")]
struct ServerProfile {
    id: String,
    label: String,
    places: Vec<String>,
    place_tags: Vec<String>,
    max_players: u64,
    lifecycle: String,
    join_policy: String,
    idle_shutdown_seconds: Option<u64>,
    http: bool,
    http_private_networks: bool,
    http_hosts: Vec<String>,
    builtin: bool,
}

#[derive(Serialize, Deserialize, AstraType)]
#[serde(rename_all = "camelCase")]
struct VrInfo {
    mode: VrMode,
    file: String,
    runtime: XrRuntime,
}

#[derive(Serialize, Deserialize, AstraType)]
#[serde(rename_all = "camelCase")]
struct XrRuntime {
    found: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    name: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    manifest: Option<String>,
}

#[derive(Serialize, Deserialize, AstraType)]
#[serde(rename_all = "camelCase")]
struct ApplicationInfo {
    console: Option<String>,
    file: String,
    written: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    problem: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    id: Option<String>,
    suggested_id: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    display_name: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    version: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    vendor: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    icon: Option<String>,
    local_profile: bool,
    local_storage: bool,
    verbose_log: bool,
    remember_window: bool,
    /// Project trust is a per-user setting on this computer. The project cannot grant itself trust.
    trusted: bool,
    /// Every capability, in the order Settings shows them.
    capabilities: Vec<CapabilityInfo>,
    allowed_hosts: Vec<String>,
    /// The quota of `Files.Saves` and `Files.Cache`, in MiB.
    file_quota: u64,
    /// Directory used by `Files.Saves` in playtests and exported games.
    #[serde(skip_serializing_if = "Option::is_none")]
    saves_folder: Option<String>,
}

#[derive(Serialize, Deserialize, AstraType)]
#[serde(rename_all = "camelCase")]
struct CapabilityInfo {
    key: String,
    name: String,
    summary: String,
    /// `game` (any client script) or `shipped` (only the game's own).
    tier: String,
    on: bool,
}

#[derive(Serialize, Deserialize, AstraType)]
#[serde(rename_all = "camelCase")]
struct CapabilitiesEdit {
    #[serde(skip_serializing_if = "Option::is_none")]
    capability: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    on: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    allowed_hosts: Option<Vec<String>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    file_quota: Option<u64>,
}

#[derive(Serialize, Deserialize, AstraType)]
struct TrustEdit {
    trusted: bool,
}

impl StudioHost {
    fn set_trusted(&self, request: TrustEdit) -> Result<State, HostFailure> {
        let method = if request.trusted {
            "code.trust"
        } else {
            "code.distrust"
        };
        self.code_invoke(method, &Value::Null).map_err(failed)?;
        read("project.setTrusted", self.settings_state())
    }

    fn set_capabilities(&self, request: CapabilitiesEdit) -> Result<State, HostFailure> {
        const WIRE: &str = "project.setCapabilities";
        let mut edit = serde_json::Map::new();
        if let Some(key) = request.capability {
            let on = request.on.ok_or_else(|| {
                HostFailure::malformed(WIRE, "Specify whether to enable the capability".to_owned())
            })?;
            edit.insert("allow".into(), json!({ key: on }));
        }
        if let Some(hosts) = request.allowed_hosts {
            edit.insert("allowedHosts".into(), json!(hosts));
        }
        if let Some(quota) = request.file_quota {
            edit.insert("fileQuota".into(), json!(quota));
        }
        let payload = json!({ "capabilities": edit });
        read(
            WIRE,
            self.project_invoke("project.setApplication", &payload)
                .map_err(failed)?,
        )
    }
}

#[derive(Serialize, Deserialize, AstraType)]
#[serde(tag = "kind", rename_all = "camelCase")]
enum RuntimeInfo {
    Broken {
        problem: String,
    },
    Ready {
        digest: Option<String>,
        language: String,
        gameplay: Option<String>,
        preset: String,
        presets: Vec<String>,
        modules: Vec<RuntimeModule>,
        added: Vec<String>,
        removed: Vec<String>,
        targets: Vec<String>,
        problem: Option<String>,
    },
}

#[derive(Serialize, Deserialize, AstraType)]
#[serde(rename_all = "camelCase")]
struct RuntimeModule {
    id: String,
    group: String,
    summary: String,
    on: bool,
    in_preset: bool,
    needed_by: Vec<String>,
    language: bool,
    needs: Vec<String>,
}

#[derive(Serialize, Deserialize, AstraType)]
#[serde(rename_all = "camelCase")]
struct RenderingInfo {
    passes: Vec<FramePass>,
    overrides: Vec<ShaderOverride>,
    builtins: Vec<String>,
}

#[derive(Serialize, Deserialize, AstraType)]
#[serde(rename_all = "camelCase")]
struct FramePass {
    id: String,
    label: String,
    reads: Vec<String>,
    writes: Vec<String>,
    stage: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    module: Option<String>,
    in_build: bool,
    replaceable: bool,
}

#[derive(Serialize, Deserialize, AstraType)]
#[serde(rename_all = "camelCase")]
struct ShaderOverride {
    id: String,
    file: String,
    standing: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    sdk: Option<String>,
}

#[derive(Serialize, Deserialize, AstraType)]
#[serde(rename_all = "camelCase")]
struct SceneStats {
    scripts: u64,
    shapes: u64,
    groups: u64,
    lights: u64,
    sounds: u64,
    guis: u64,
    places: u64,
    #[serde(skip_serializing_if = "Option::is_none")]
    game: Option<String>,
}

#[derive(Serialize, Deserialize, AstraType)]
#[serde(rename_all = "camelCase")]
struct ManifestEdit {
    #[serde(skip_serializing_if = "Option::is_none")]
    name: Option<String>,
}

#[derive(Serialize, Deserialize, AstraType)]
#[serde(rename_all = "camelCase")]
struct ApplicationEdit {
    #[serde(skip_serializing_if = "Option::is_none")]
    console: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    id: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    display_name: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    version: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    vendor: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    icon: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    local_profile: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    local_storage: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    verbose_log: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    remember_window: Option<bool>,
}

#[derive(Serialize, Deserialize, AstraType)]
#[serde(rename_all = "camelCase")]
struct RuntimeEdit {
    #[serde(skip_serializing_if = "Option::is_none")]
    preset: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    module: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    on: Option<bool>,
}

#[derive(Serialize, Deserialize, AstraType)]
#[serde(rename_all = "camelCase")]
struct GameEdit {
    id: String,
    value: Value,
}

#[derive(Serialize, Deserialize, AstraType)]
#[serde(rename_all = "camelCase")]
struct ShaderEdit {
    action: ShaderAction,
    id: String,
}

#[derive(Serialize, Deserialize, AstraType)]
#[serde(rename_all = "camelCase")]
#[serde(tag = "kind")]
enum ShaderResult {
    Compared {
        text: String,
    },
    Changed {
        settings: State,
        file: Option<String>,
    },
}

#[derive(Serialize, Deserialize, AstraType)]
#[serde(rename_all = "camelCase")]
struct VrEdit {
    mode: VrMode,
}

#[derive(Serialize, Deserialize, AstraType)]
#[serde(tag = "kind", rename_all = "camelCase")]
enum IconReply {
    Pending,
    Dismissed,
    Chosen { icon: String, settings: State },
}

#[derive(Serialize, Deserialize, AstraType)]
#[serde(rename_all = "camelCase")]
struct ProfileEdit {
    #[serde(skip_serializing_if = "Option::is_none")]
    label: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    places: Option<Vec<String>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    place_tags: Option<Vec<String>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    max_players: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    lifecycle: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    join_policy: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    idle_shutdown_seconds: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    http: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    http_private_networks: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    http_hosts: Option<Vec<String>>,
}

#[derive(Serialize, Deserialize, AstraType)]
#[serde(rename_all = "camelCase")]
struct ProfilesEdit {
    #[serde(default, deserialize_with = "asterune_luau_contract::optional_map")]
    profiles: Option<BTreeMap<String, ProfileEdit>>,
}

#[derive(Serialize, Deserialize, AstraType)]
#[serde(rename_all = "camelCase")]
enum VrMode {
    Off,
    Supported,
    Required,
}

#[derive(Serialize, Deserialize, AstraType)]
#[serde(rename_all = "camelCase")]
enum ShaderAction {
    Override,
    Compare,
    Rebase,
    Remove,
}

/// Settings › Privacy: what telemetry is doing on this machine.
#[derive(Serialize, Deserialize, AstraType)]
#[serde(rename_all = "camelCase")]
struct TelemetryStatus {
    /// Off whatever the settings say (`ASTERUNE_TELEMETRY=off`).
    disabled: bool,
    /// 0 off, 1 count, 2 crash and hang reports, 3 performance.
    level: u8,
    /// The anonymous id crash and performance reports carry, from level 2.
    /// Level 1's weekly count has none.
    install: Option<String>,
    /// Reports waiting to be sent.
    queued: u32,
    endpoint: Option<String>,
}

fn telemetry_status() -> TelemetryStatus {
    let status = asterune_telemetry::status();
    TelemetryStatus {
        disabled: status.disabled,
        level: status.level.number(),
        install: status.install,
        queued: u32::try_from(status.queued).unwrap_or(u32::MAX),
        endpoint: status.endpoint,
    }
}

/// A built-in command ran: the last few go with a crash or hang report.
#[derive(Serialize, Deserialize, AstraType)]
struct CommandRan {
    id: String,
}

fn command_ran(request: CommandRan) -> Nothing {
    if !request.id.starts_with("plugin") {
        asterune_telemetry::command(&format!("command:{}", request.id));
    }
    Nothing
}

fn reveal_reports() -> Result<Nothing, HostFailure> {
    let directory = crate::telemetry::directory()
        .ok_or_else(|| failed("Cannot locate the reports folder on this system".to_owned()))?
        .join("outbox");
    asterune_platform::fs::create_dir_all(&directory).map_err(|error| failed(error.to_string()))?;
    super::export::reveal(&directory).map_err(|error| failed(error.to_string()))?;
    Ok(Nothing)
}

fn failed(problem: String) -> HostFailure {
    HostFailure::new("failed", problem)
}

fn write(host: &StudioHost, request: WritePreference) -> Result<Delta, HostFailure> {
    let (tag, key, mut value) = request.edit.parts();
    let Some(descriptor) = registry()
        .iter()
        .find(|descriptor| descriptor.key.name() == key)
    else {
        return Err(HostFailure::malformed(
            "settings.write",
            format!("unknown preference {key}"),
        ));
    };
    let scope = descriptor.scope;
    let kind = &descriptor.stored;
    if matches!(kind, StoredKind::Object) && value.as_array().is_some_and(Vec::is_empty) {
        value = json!({});
    }
    let valid = match (tag, kind) {
        ("boolean", StoredKind::Boolean { .. }) => true,
        ("number", StoredKind::Number { .. }) => true,
        ("choice", StoredKind::Choice { choices, .. }) => value
            .as_str()
            .is_some_and(|choice| choices.iter().any(|id| id == choice)),
        ("object", StoredKind::Object) => value.is_object(),
        _ => false,
    };
    if !valid {
        return Err(HostFailure::malformed(
            "settings.write",
            format!("Invalid value type for preference {key}"),
        ));
    }
    let answer = host
        .settings_invoke(
            "settings.set",
            &json!({
                "scope": scope.name(), "name": key, "value": value, "delta": true,
            }),
        )
        .map_err(failed)?;
    let values = read("settings.write", answer[scope.name()].clone())?;
    Ok(match scope {
        PreferenceScope::Studio => Delta::Studio { values },
        PreferenceScope::Client => Delta::Client { values },
    })
}

impl StudioHost {
    fn project_settings_answer<R: Serialize, T: DeserializeOwned>(
        &self,
        wire: &str,
        request: &R,
    ) -> Result<T, HostFailure> {
        let payload = serde_json::to_value(request)
            .map_err(|error| HostFailure::malformed(wire, error.to_string()))?;
        read(wire, self.project_invoke(wire, &payload).map_err(failed)?)
    }
}

pub(super) static SETTINGS: Domain<StudioHost, HostFailure> = Domain {
    name: "Settings",
    doc: "Reads and updates Studio preferences, player preferences and project settings.",
    source: "crates/studio/src/host/settings_contract.rs",
    codes: &["malformed", "failed"],
    operations: &[
        operation!("settings.state" => "state", "Preferences and the project's settings.", () => State,
            |host: &StudioHost, (): ()| read("settings.state", host.settings_invoke("settings.state", &Value::Null).map_err(failed)?), HostFailure::malformed),
        operation!("settings.descriptors" => "descriptors", "The preference registry.", () => Vec<Descriptor>,
            |_host: &StudioHost, (): ()| Ok::<_, HostFailure>(registry().to_vec()), HostFailure::malformed),
        operation!("settings.write" => "write", "Writes a preference and returns the changed scope.", WritePreference => Delta, write, HostFailure::malformed),
        operation!("settings.openLogs" => "openLogs", "Opens the diagnostics folder.", () => Nothing,
            |host: &StudioHost, (): ()| host.settings_invoke("settings.openLogs", &Value::Null).map(|_| Nothing).map_err(failed), HostFailure::malformed),
        operation!("settings.telemetry" => "telemetry", "Telemetry status on this computer.", () => TelemetryStatus,
            |_host: &StudioHost, (): ()| Ok::<_, HostFailure>(telemetry_status()), HostFailure::malformed),
        operation!("settings.command" => "command", "Notes a built-in command that ran: the last few go with a crash or hang report.", CommandRan => Nothing,
            |_host: &StudioHost, request: CommandRan| Ok::<_, HostFailure>(command_ran(request)), HostFailure::malformed),
        operation!("settings.revealReports" => "revealReports", "Opens the folder of reports waiting to be sent.", () => Nothing,
            |_host: &StudioHost, (): ()| reveal_reports(), HostFailure::malformed),
        operation!("settings.resetTelemetry" => "resetTelemetry", "Generates a new anonymous ID and discards pending reports for the previous ID.", () => TelemetryStatus,
            |_host: &StudioHost, (): ()| {
                asterune_telemetry::reset_install();
                Ok::<_, HostFailure>(telemetry_status())
            }, HostFailure::malformed),
        operation!("project.setManifest" => "setProject", "Edits the project manifest.", ManifestEdit => State,
            |host: &StudioHost, request: ManifestEdit| host.project_settings_answer("project.setManifest", &request), HostFailure::malformed),
        operation!("project.setApplication" => "setApplication", "Edits the application's identity.", ApplicationEdit => State,
            |host: &StudioHost, request: ApplicationEdit| host.project_settings_answer("project.setApplication", &request), HostFailure::malformed),
        operation!("project.setCapabilities" => "setCapabilities", "Turns a capability on or off, or sets the allowed hosts or the file quota.", CapabilitiesEdit => State,
            |host: &StudioHost, request: CapabilitiesEdit| host.set_capabilities(request), HostFailure::malformed),
        operation!("project.setTrusted" => "setTrusted", "Trusts the project on this computer, or stops trusting it.", TrustEdit => State,
            |host: &StudioHost, request: TrustEdit| host.set_trusted(request), HostFailure::malformed),
        operation!("project.setRuntime" => "setRuntime", "Changes the preset or one module.", RuntimeEdit => State,
            |host: &StudioHost, request: RuntimeEdit| host.project_settings_answer("project.setRuntime", &request), HostFailure::malformed),
        operation!("project.setSetting" => "setSetting", "Edits a place setting.", GameEdit => State,
            |host: &StudioHost, request: GameEdit| host.project_settings_answer("project.setSetting", &request), HostFailure::malformed),
        operation!("project.chooseIcon" => "chooseIcon", "Starts the icon chooser.", () => bool,
            |host: &StudioHost, (): ()| host.project_settings_answer("project.chooseIcon", &Value::Null), HostFailure::malformed),
        operation!("project.iconChosen" => "iconChosen", "Polls the icon chooser.", () => IconReply,
            |host: &StudioHost, (): ()| {
                let answer = host.project_invoke("project.iconChosen", &Value::Null).map_err(failed)?;
                if answer["done"] == false {
                    Ok(IconReply::Pending)
                } else if let Some(icon) = answer["icon"].as_str() {
                    Ok(IconReply::Chosen {
                        icon: icon.to_owned(),
                        settings: read("project.iconChosen", answer["settings"].clone())?,
                    })
                } else {
                    Ok::<_, HostFailure>(IconReply::Dismissed)
                }
            }, HostFailure::malformed),
        operation!("project.serverProfiles" => "setServerProfiles", "Writes the project's server profiles.", ProfilesEdit => State,
            |host: &StudioHost, request: ProfilesEdit| {
                let profiles = request.profiles.ok_or_else(|| HostFailure::malformed("project.serverProfiles", "expects profiles".to_owned()))?;
                host.project_settings_answer("project.serverProfiles", &json!({"profiles": profiles}))
            }, HostFailure::malformed),
        operation!("project.setVr" => "setVr", "Writes the project's VR mode.", VrEdit => State,
            |host: &StudioHost, request: VrEdit| host.project_settings_answer("project.setVr", &request), HostFailure::malformed),
        operation!("settings.shader" => "shader", "Compares or edits a shader override.", ShaderEdit => ShaderResult,
            |host: &StudioHost, request: ShaderEdit| {
                let payload = serde_json::to_value(request).map_err(|error| HostFailure::malformed("settings.shader", error.to_string()))?;
                let answer = host.project_invoke("project.shader", &payload).map_err(failed)?;
                if let Some(text) = answer["text"].as_str() {
                    Ok(ShaderResult::Compared { text: text.to_owned() })
                } else {
                    let file = answer["shaderAnswer"]["file"].as_str().map(str::to_owned);
                    let settings = read("settings.shader", answer)?;
                    Ok::<_, HostFailure>(ShaderResult::Changed { settings, file })
                }
            }, HostFailure::malformed),
    ],
    events: &[],
};

#[cfg(test)]
mod tests {
    use std::collections::BTreeMap;
    use std::sync::Arc;

    use asterune_luau_lang::{ProgramBuilder, Severity};

    use super::*;

    #[test]
    fn generated_preference_keys_reject_wrong_setter() {
        let mut builder = ProgramBuilder::new();
        let root = builder.root();
        let shared = builder.folder(root, "Shared", "Shared");
        let asterune = builder.folder(shared, "Asterune", "Folder");
        let runtime = asterune_game_core::scripting::ASTERUNE_PACKAGES
            .into_iter()
            .find(|package| package.name == "@asterune/runtime")
            .expect("the runtime package");
        let mut nodes = BTreeMap::new();
        for node in runtime.roots[0].nodes {
            let (parent, name) = match node.parent_path() {
                None => (asterune, "Runtime"),
                Some(parent) => (nodes[parent], node.name()),
            };
            let doc = builder.script(parent, name, "ModuleScript", node.file, node.source.get());
            if parent == asterune {
                builder.package("@asterune/runtime", doc);
            }
            nodes.insert(node.path, builder.node_of(doc));
        }
        let source = include_str!("tests/settings_key_types.astra");
        let docs = builder.program(
            root,
            "Studio",
            "@studio-internal",
            "studio/",
            [
                (
                    "host/generated/SettingsHost",
                    include_str!(
                        "../../../../engine/assets/studio/host/generated/SettingsHost.astra"
                    ),
                ),
                (
                    "host/Transport",
                    include_str!("../../../../engine/assets/studio/host/Transport.astra"),
                ),
                ("SettingsKeyTypes", source),
            ],
        );
        let fixture = docs[2];
        let workspace = builder.build(Arc::new(asterune_luau_lang::api::engine_env()));
        let checked = workspace.analysis(fixture).expect("check the fixture");
        let problems: Vec<_> = checked
            .diagnostics
            .iter()
            .filter(|diagnostic| diagnostic.severity != Severity::Hint)
            .collect();
        assert_eq!(problems.len(), 1, "{problems:?}");
        let mismatch = problems[0];
        assert_eq!(mismatch.code, "type-mismatch");
        let line = checked.parsed.lines.position(mismatch.span.start).line as usize;
        assert!(source.lines().nth(line).unwrap().ends_with("-- rejected"));
    }

    #[test]
    fn descriptors_cover_stored_defaults_and_client_choices() {
        let studio = settings::defaults();
        let client = player_settings::defaults();
        let entries = registry();
        assert_eq!(
            entries.len(),
            studio.len() + client.as_object().unwrap().len()
        );
        let mut names = std::collections::BTreeSet::new();
        for entry in entries {
            let name = entry.key.name();
            assert!(names.insert(name), "{name}");
            let default = match entry.scope {
                PreferenceScope::Studio => &studio[name],
                PreferenceScope::Client => &client[name],
            };
            match &entry.stored {
                StoredKind::Number {
                    default: value,
                    min,
                    max,
                    step,
                } => {
                    assert_eq!(default.as_f64(), Some(*value));
                    assert!((min..=max).contains(&value) && *step > 0.0);
                }
                StoredKind::Choice {
                    default: value,
                    choices,
                } => {
                    assert_eq!(default.as_str(), Some(value.as_str()));
                    assert!(choices.contains(value), "{name}");
                }
                StoredKind::Boolean { default: value } => {
                    assert_eq!(default.as_bool(), Some(*value))
                }
                StoredKind::Object => assert!(default.is_null()),
                _ => panic!("add a default check for {name}"),
            }
        }
    }
}
