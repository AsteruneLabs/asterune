use std::collections::BTreeMap;
use std::path::PathBuf;

use asterune_game_core::HostFailure;
use asterune_luau_contract::{AstraType, Domain, Event, Nothing, operation, shape_of};
use serde::{Deserialize, Serialize, de::DeserializeOwned};
use serde_json::{Map, Value};

use super::HomeHost;
use super::manage::Details;
use super::projects::{RecentProject, View};

#[derive(Serialize, Deserialize, AstraType)]
#[serde(rename_all = "camelCase")]
pub(super) struct State {
    pub version: String,
    pub channel: Option<String>,
    pub build: Build,
    pub now: u64,
    pub directory: PathBuf,
    pub recent: Vec<RecentProject>,
    pub view: View,
    pub templates: Vec<Template>,
    pub look: Look,
    pub reduce_motion: bool,
    pub experiments: BTreeMap<String, String>,
    pub new_project: bool,
    pub notice: Option<String>,
    pub home_folder: Option<String>,
    pub setup: Setup,
    /// A project opened for an older SDK, sent back here to be upgraded:
    /// the window opens on its upgrade.
    pub upgrade: Option<PathBuf>,
}

/// A project's SDK beside this Studio's (`docs/updates.md` § Projects).
#[derive(Serialize, AstraType)]
#[serde(tag = "kind", rename_all = "camelCase")]
pub(super) enum SdkCheck {
    Current,
    Older {
        from: String,
        to: String,
        steps: Vec<String>,
        rust: bool,
        committed: bool,
        backup: PathBuf,
    },
    TooOld {
        from: String,
        oldest: String,
    },
    Newer {
        needs: String,
    },
}

#[derive(Serialize, Deserialize, AstraType)]
struct Upgrade {
    path: PathBuf,
    backup: bool,
}

/// An upgrade finished: `problem` says why it failed, else the project is
/// ready to open.
#[derive(Serialize, AstraType)]
#[serde(rename_all = "camelCase")]
pub(super) struct Upgraded {
    pub path: PathBuf,
    pub backup: Option<PathBuf>,
    /// Summary of changes.
    pub changed: Vec<String>,
    pub problem: Option<String>,
}

fn sdk_check(request: Path) -> Result<SdkCheck, HostFailure> {
    use asterune_studio_services::sdk_upgrade::{self, OLDEST, Standing};
    Ok(match sdk_upgrade::standing(&request.path) {
        Standing::Current => SdkCheck::Current,
        Standing::Newer { needs } => SdkCheck::Newer {
            needs: needs.to_string(),
        },
        Standing::TooOld { from } => SdkCheck::TooOld {
            from: from.to_string(),
            oldest: OLDEST.to_string(),
        },
        Standing::Older { .. } => {
            let plan = sdk_upgrade::plan(&request.path)
                .map_err(|error| HostFailure::new("unreadable", format!("{error:#}")))?;
            SdkCheck::Older {
                from: plan.from.to_string(),
                to: plan.to.to_string(),
                steps: plan.steps,
                rust: plan.rust,
                committed: plan.committed,
                backup: plan.backup,
            }
        }
    })
}

fn upgrade(host: &HomeHost, request: Upgrade) -> Result<Nothing, HostFailure> {
    host.upgrade(request.path, request.backup)
        .map_err(|error| HostFailure::new("unavailable", error))?;
    Ok(Nothing)
}

/// The first-run setup's choices, as they stand.
#[derive(Serialize, Deserialize, AstraType)]
#[serde(rename_all = "camelCase")]
pub(super) struct Setup {
    /// Not gone through yet (or an older one was): Home opens on it.
    pub needed: bool,
    /// `system` or a language code.
    pub language: String,
    /// Default startup destination (`home` or `last`).
    pub startup: String,
    pub autosave: bool,
    pub agents: bool,
    /// 0 off, 1 count, 2 crash and hang reports, 3 performance.
    pub telemetry: u8,
    /// Telemetry is off on this machine whatever is chosen
    /// (`ASTERUNE_TELEMETRY=off`).
    pub telemetry_disabled: bool,
    /// Check for updates at launch and every two hours (Settings › Updates).
    pub updates: bool,
    /// Update preferences are locked by machine policy, `ASTERUNE_UPDATES` or a build without
    /// update support.
    pub updates_fixed: bool,
}

#[derive(Serialize, Deserialize, AstraType)]
pub(super) struct SetupPictures {
    pub sky: String,
    pub home: String,
    pub project: String,
}

#[derive(Serialize, Deserialize, AstraType)]
struct SetupChoice {
    edit: SetupEdit,
}

/// One choice made in the first-run setup.
#[derive(Serialize, Deserialize, AstraType)]
#[serde(tag = "key", rename_all = "camelCase")]
pub(super) enum SetupEdit {
    Language { value: String },
    Theme { value: String },
    Accent { value: String },
    Scale { value: f64 },
    Startup { value: String },
    Autosave { value: bool },
    Agents { value: bool },
    Telemetry { value: u8 },
    Updates { value: bool },
}

#[derive(Serialize, Deserialize, AstraType)]
pub(super) struct Build {
    pub engine: String,
    pub os: String,
    pub arch: String,
    pub profile: String,
    pub executable: Option<PathBuf>,
}

#[derive(Serialize, Deserialize, AstraType)]
pub(super) struct Template {
    pub id: String,
    pub title: String,
    pub summary: String,
    pub icon: String,
    pub image: Option<String>,
    pub languages: Vec<String>,
}

#[derive(Serialize, Deserialize, AstraType)]
#[serde(rename_all = "camelCase")]
pub(super) struct Look {
    theme: String,
    custom_theme: Option<CustomTheme>,
    accent: String,
    density: String,
    corners: String,
    panels: String,
    labels: String,
    bars: String,
    scale: f64,
}

#[derive(Serialize, Deserialize, AstraType)]
struct CustomTheme {
    base: Option<String>,
    label: Option<String>,
    colors: BTreeMap<String, String>,
}

pub(super) fn string_map(value: &Value) -> BTreeMap<String, String> {
    value
        .as_object()
        .into_iter()
        .flatten()
        .filter_map(|(key, value)| Some((key.clone(), value.as_str()?.to_owned())))
        .collect()
}

impl Look {
    pub(super) fn resolved(preferences: &Map<String, Value>) -> Self {
        let text = |key: &str| preferences[key].as_str().unwrap_or_default().to_owned();
        let custom_theme = preferences["appearance.customTheme"]
            .as_object()
            .map(|theme| {
                let text = |key: &str| theme.get(key)?.as_str().map(str::to_owned);
                CustomTheme {
                    base: text("base"),
                    label: text("label"),
                    colors: theme.get("colors").map(string_map).unwrap_or_default(),
                }
            });
        Self {
            theme: text("appearance.theme"),
            custom_theme,
            accent: text("appearance.accent"),
            density: text("appearance.density"),
            corners: text("appearance.corners"),
            panels: text("appearance.panels"),
            labels: text("appearance.labels"),
            bars: text("appearance.viewportBars"),
            scale: preferences["appearance.scale"].as_f64().unwrap_or(1.0),
        }
    }
}

#[derive(Serialize, Deserialize, AstraType)]
struct Path {
    path: PathBuf,
}

#[derive(Serialize, Deserialize, AstraType)]
struct DestinationRequest {
    name: String,
    location: Option<PathBuf>,
}

#[derive(Serialize, Deserialize, AstraType)]
#[serde(tag = "kind", rename_all = "camelCase")]
pub(super) enum Destination {
    Free { path: PathBuf },
    Taken { path: PathBuf },
    Unknown,
}

impl From<Option<(PathBuf, bool)>> for Destination {
    fn from(proposed: Option<(PathBuf, bool)>) -> Self {
        match proposed {
            Some((path, false)) => Self::Free { path },
            Some((path, true)) => Self::Taken { path },
            None => Self::Unknown,
        }
    }
}

#[derive(Serialize, Deserialize, AstraType)]
struct Create {
    name: String,
    location: Option<PathBuf>,
    template: String,
    language: Option<String>,
}

#[derive(Serialize, Deserialize, AstraType)]
struct ChooseFolder {
    purpose: FolderPurpose,
    start: Option<PathBuf>,
}

#[derive(Serialize, Deserialize, AstraType)]
struct Pin {
    path: PathBuf,
    pinned: bool,
}

#[derive(Serialize, Deserialize, AstraType)]
struct ViewPatch {
    layout: Option<String>,
    sort: Option<String>,
}

#[derive(Serialize, Deserialize, AstraType)]
struct ProjectName {
    path: PathBuf,
    name: String,
}

#[derive(Serialize, Deserialize, AstraType)]
struct Scan {
    found: usize,
    added: usize,
    state: State,
}

#[derive(Clone, Copy, Serialize, Deserialize, AstraType)]
#[serde(rename_all = "camelCase")]
pub(super) enum FolderPurpose {
    Open,
    Scan,
    Location,
    Directory,
}

#[derive(Serialize, Deserialize, AstraType)]
pub(super) struct Folder {
    pub purpose: FolderPurpose,
    pub path: Option<PathBuf>,
}

#[derive(Serialize, Deserialize, AstraType)]
pub(super) struct Size {
    pub path: PathBuf,
    pub bytes: u64,
}

#[derive(Serialize, Deserialize, AstraType)]
#[serde(tag = "outcome", rename_all = "camelCase")]
pub(super) enum Job {
    Duplicated { name: String, path: PathBuf },
    DuplicateFailed { name: String, error: String },
}

#[derive(Serialize, Deserialize, AstraType)]
pub(super) struct Key {
    pub key: String,
    pub pressed: bool,
    pub ctrl: bool,
    pub shift: bool,
    pub alt: bool,
    pub meta: bool,
    pub consumed: bool,
    pub repeated: bool,
}

pub(super) fn event(kind: &str, payload: impl Serialize) -> Value {
    let mut event = serde_json::json!(payload);
    event["kind"] = Value::String(kind.to_owned());
    event
}

impl HomeHost {
    fn home_answer<R: Serialize, T: DeserializeOwned>(
        &self,
        wire: &str,
        request: &R,
    ) -> Result<T, HostFailure> {
        let payload = serde_json::to_value(request)
            .map_err(|problem| HostFailure::malformed(wire, problem.to_string()))?;
        let answer = self.answer(wire, &payload).map_err(HostFailure::from)?;
        serde_json::from_value(answer).map_err(|problem| {
            HostFailure::new(
                "unreadable",
                format!("{wire} returned an invalid response: {problem}"),
            )
        })
    }
}

pub(super) static HOME: Domain<HomeHost, HostFailure> = Domain {
    name: "Home",
    doc: "Lists projects and templates and handles project creation from Home.",
    source: "crates/studio/src/home/contract.rs",
    codes: &["malformed", "unreadable"],
    operations: &[
        operation!("home.state" => "state", "The projects, templates, and appearance.", () => State,
            |host: &HomeHost, (): ()| Ok::<_, HostFailure>(host.state()), HostFailure::malformed),
        operation!("home.destination" => "destination", "Proposed project location.", DestinationRequest => Destination,
            |host: &HomeHost, request: DestinationRequest| host.home_answer("home.destination", &request), HostFailure::malformed),
        operation!("home.create" => "create", "Creates a project and chooses it to open.", Create => Path,
            |host: &HomeHost, request: Create| host.home_answer("home.create", &request), HostFailure::malformed),
        operation!("home.open" => "open", "Chooses a project to open.", Path => Path,
            |host: &HomeHost, request: Path| host.home_answer("home.open", &request), HostFailure::malformed),
        operation!("home.chooseFolder" => "chooseFolder", "Opens a folder picker and sends the selection in a folder event.", ChooseFolder => Nothing,
            |host: &HomeHost, request: ChooseFolder| {
                host.choose_folder(request.purpose, request.start.or_else(|| Some(super::projects::directory())));
                Ok::<_, HostFailure>(Nothing)
            }, HostFailure::malformed),
        operation!("home.forget" => "forget", "Removes a project from the list.", Path => State,
            |host: &HomeHost, request: Path| host.home_answer("home.forget", &request), HostFailure::malformed),
        operation!("home.pin" => "pin", "Pins or unpins a project.", Pin => State,
            |host: &HomeHost, request: Pin| host.home_answer("home.pin", &request), HostFailure::malformed),
        operation!("home.reveal" => "reveal", "Shows a path in the file manager.", Path => Nothing,
            |host: &HomeHost, request: Path| host.home_answer("home.reveal", &request), HostFailure::malformed),
        operation!("home.setView" => "setView", "Remembers how the projects are shown.", ViewPatch => State,
            |host: &HomeHost, request: ViewPatch| host.home_answer("home.setView", &request), HostFailure::malformed),
        operation!("home.details" => "details", "Reads project details. Its size follows as an event.", Path => Details,
            |host: &HomeHost, request: Path| host.home_answer("home.details", &request), HostFailure::malformed),
        operation!("home.rename" => "rename", "Renames a project.", ProjectName => State,
            |host: &HomeHost, request: ProjectName| host.home_answer("home.rename", &request), HostFailure::malformed),
        operation!("home.duplicateDestination" => "duplicateDestination", "Destination for the duplicate.", ProjectName => Destination,
            |host: &HomeHost, request: ProjectName| host.home_answer("home.duplicateDestination", &request), HostFailure::malformed),
        operation!("home.duplicate" => "duplicate", "Starts a duplicate. Its outcome follows as a job event.", ProjectName => Nothing,
            |host: &HomeHost, request: ProjectName| host.home_answer("home.duplicate", &request), HostFailure::malformed),
        operation!("home.scan" => "scan", "Adds projects found under a folder.", Path => Scan,
            |host: &HomeHost, request: Path| host.home_answer("home.scan", &request), HostFailure::malformed),
        operation!("home.setPreference" => "setPreference", "Writes one of the first-run setup's choices.", SetupChoice => State,
            |host: &HomeHost, choice: SetupChoice| host.set_preference(choice.edit), HostFailure::malformed),
        operation!("home.setupPictures" => "setupPictures", "Loads the first-run setup's pictures.", () => SetupPictures,
            |_host: &HomeHost, (): ()| Ok::<_, HostFailure>(super::thumbnails::setup_pictures()), HostFailure::malformed),
        operation!("home.finishSetup" => "finishSetup", "Marks the first-run setup gone through.", () => State,
            |host: &HomeHost, (): ()| host.finish_setup(), HostFailure::malformed),
        operation!("home.setDirectory" => "setDirectory", "Remembers the default projects folder.", Path => State,
            |host: &HomeHost, request: Path| host.home_answer("home.setDirectory", &request), HostFailure::malformed),
        operation!("home.sdk" => "sdk", "SDK compatibility and any changes required to upgrade an older project.", Path => SdkCheck,
            |_host: &HomeHost, request: Path| sdk_check(request), HostFailure::malformed),
        operation!("home.upgrade" => "upgrade", "Starts upgrading a project to this SDK, copied first when asked. Its outcome follows as an upgrade event.", Upgrade => Nothing,
            |host: &HomeHost, request: Upgrade| upgrade(host, request), HostFailure::malformed),
    ],
    events: &[
        Event {
            wire: "homeFolder",
            client: "onFolder",
            doc: "A folder chosen or the chooser cancelled.",
            payload: shape_of::<Folder>,
        },
        Event {
            wire: "homeSize",
            client: "onSize",
            doc: "A project's measured size.",
            payload: shape_of::<Size>,
        },
        Event {
            wire: "homeJob",
            client: "onJob",
            doc: "A duplicate finished.",
            payload: shape_of::<Job>,
        },
        Event {
            wire: "homeUpgrade",
            client: "onUpgrade",
            doc: "An SDK upgrade finished.",
            payload: shape_of::<Upgraded>,
        },
        Event {
            wire: "key",
            client: "onKey",
            doc: "A key for the window's shortcuts.",
            payload: shape_of::<Key>,
        },
    ],
};

#[cfg(test)]
pub(crate) fn home_contract() -> (&'static str, String) {
    (HOME.name, asterune_luau_contract::generate(&HOME))
}
