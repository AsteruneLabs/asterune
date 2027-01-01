use std::collections::BTreeMap;

use asterune_game_core::{HostFailure, Payload};
use asterune_luau_contract::{AstraType, Domain, Event, Nothing, operation, shape_of};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use super::{
    StudioHost,
    document_contract::read,
    mcp::{EditOutcome, EditRequest},
    selection::InstanceRef,
};

#[derive(Serialize, Deserialize, AstraType)]
#[serde(tag = "kind", rename_all = "camelCase")]
enum Origin {
    Linked,
    Project,
    User,
    Package,
}

#[derive(Serialize, Deserialize, AstraType)]
#[serde(tag = "kind", rename_all = "camelCase")]
enum Access {
    None,
    Read,
    Write,
}

#[derive(Serialize, Deserialize, AstraType)]
struct Permissions {
    document: Access,
    scripts: bool,
    files: bool,
    assets: Access,
}

#[derive(Serialize, Deserialize, AstraType)]
#[serde(tag = "kind", rename_all = "camelCase")]
enum PermissionTone {
    Neutral,
    Warning,
    Danger,
}

#[derive(Serialize, Deserialize, AstraType)]
struct PermissionRow {
    id: String,
    icon: String,
    label: String,
    detail: String,
    tone: PermissionTone,
}

#[derive(Serialize, Deserialize, AstraType)]
struct Previous {
    commit: String,
    version: String,
}

#[derive(Serialize, Deserialize, AstraType)]
struct Package {
    url: String,
    reference: Option<String>,
    commit: String,
    installed: u64,
    previous: Option<Previous>,
}

#[derive(Serialize, Deserialize, AstraType)]
#[serde(tag = "kind", rename_all = "camelCase")]
enum EntrySource {
    Linked,
    Project,
    User,
    Package { package: Option<Package> },
}

#[derive(Serialize, Deserialize, AstraType)]
#[serde(tag = "kind", rename_all = "camelCase")]
enum Review {
    Initial,
    Expanded,
}

#[derive(Serialize, Deserialize, AstraType)]
#[serde(tag = "kind", rename_all = "camelCase")]
enum Activation {
    Enabled,
    Disabled,
    DisabledAwaitingApproval,
    Waiting { review: Review },
    Invalid { message: String },
}

/// One discovered copy. The origin and key distinguish copies of one id.
#[derive(Serialize, Deserialize, AstraType)]
#[serde(rename_all = "camelCase")]
struct Entry {
    id: String,
    key: String,
    source: EntrySource,
    path: String,
    activation: Activation,
    shadowed_by: Option<Origin>,
    name: String,
    version: Option<String>,
    description: Option<String>,
    authors: Option<Vec<String>>,
    icon: Option<String>,
    main: Option<String>,
    homepage: Option<String>,
    api: Option<u32>,
    permissions: Option<Permissions>,
    permission_rows: Option<Vec<PermissionRow>>,
    warnings: Option<Vec<String>>,
}

#[derive(Serialize, Deserialize, AstraType)]
#[serde(rename_all = "camelCase")]
struct Catalog {
    plugins: Vec<Entry>,
    project_dir: String,
    user_dir: Option<String>,
    packages_dir: Option<String>,
    linked: Vec<String>,
}

#[derive(Serialize, Deserialize, AstraType)]
struct Manifest {
    id: String,
    name: String,
    version: String,
    description: String,
    authors: Vec<String>,
    icon: Option<String>,
    main: String,
    homepage: Option<String>,
    api: u32,
    permissions: Permissions,
    warnings: Vec<String>,
}

#[derive(Serialize, Deserialize, AstraType)]
struct Specs {
    specs: Vec<String>,
}

/// Sources and grants for a single load of a plugin.
#[derive(Serialize, Deserialize, AstraType)]
struct Loaded {
    manifest: Manifest,
    origin: Origin,
    path: String,
    main: String,
    sources: BTreeMap<String, String>,
    testing: Option<Specs>,
}

#[derive(Serialize, Deserialize, AstraType)]
struct PluginId {
    id: String,
}

#[derive(Serialize, Deserialize, AstraType)]
struct FindPlugin {
    key: String,
}

#[derive(Serialize, Deserialize, AstraType)]
struct Enable {
    key: String,
    enabled: bool,
}

#[derive(Serialize, Deserialize, AstraType)]
struct PathRequest {
    path: String,
}

#[derive(Serialize, Deserialize, AstraType)]
struct Install {
    url: String,
    reference: Option<String>,
}

#[derive(Serialize, Deserialize, AstraType)]
#[serde(tag = "kind", rename_all = "camelCase")]
enum Location {
    Project,
    User,
}

#[derive(Serialize, Deserialize, AstraType)]
struct Create {
    name: String,
    publisher: Option<String>,
    document: Option<Access>,
    scripts: Option<bool>,
    files: Option<bool>,
    assets: Option<Access>,
    location: Option<Location>,
}

#[derive(Serialize, Deserialize, AstraType)]
struct Created {
    id: String,
    key: String,
    path: String,
}

#[derive(Serialize, Deserialize, AstraType)]
struct StartedJob {
    job: u64,
}

#[derive(Serialize, Deserialize, AstraType)]
struct PreviewRequest {
    preview: u64,
}

#[derive(Serialize, Deserialize, AstraType)]
#[serde(rename_all = "camelCase")]
struct UpdatePreview {
    preview: u64,
    id: String,
    origin: Origin,
    name: String,
    version: String,
    commit: String,
    current_version: Option<String>,
    current_commit: Option<String>,
    same: bool,
    asks_more: bool,
    added: Vec<PermissionRow>,
}

#[derive(Serialize, Deserialize, AstraType)]
#[serde(tag = "kind", rename_all = "camelCase")]
enum FindingSeverity {
    Error,
    Warning,
    Note,
}

#[derive(Serialize, Deserialize, AstraType)]
struct Finding {
    severity: FindingSeverity,
    file: Option<String>,
    line: Option<u32>,
    message: String,
}

#[derive(Serialize, Deserialize, AstraType)]
struct Validation {
    id: Option<String>,
    name: Option<String>,
    version: Option<String>,
    api: Option<u32>,
    files: usize,
    specs: usize,
    errors: usize,
    warnings: usize,
    findings: Vec<Finding>,
}

/// File data uses base64 only when the input cannot travel as UTF-8.
#[derive(Serialize, Deserialize, AstraType)]
struct FileContents {
    text: Option<String>,
    base64: Option<String>,
}

#[derive(Serialize, Deserialize, AstraType)]
struct FilePayload {
    name: String,
    extension: String,
    size: usize,
    text: Option<String>,
    base64: Option<String>,
}

#[derive(Serialize, Deserialize, AstraType)]
struct Pick {
    title: Option<String>,
    extensions: Option<Vec<String>>,
    multiple: Option<bool>,
    name: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    save: Option<FileContents>,
}

#[derive(Serialize, Deserialize, AstraType)]
struct FileToken {
    token: u64,
}

/// File picker status. The result can be read only once.
#[derive(Serialize, Deserialize, AstraType)]
#[serde(tag = "kind", rename_all = "camelCase")]
enum PickState {
    Pending,
    Cancelled,
    Saved {
        saved: String,
    },
    Files {
        files: Vec<FilePayload>,
    },
    File {
        name: String,
        extension: String,
        size: usize,
        text: Option<String>,
        base64: Option<String>,
    },
}

#[derive(Serialize, Deserialize, AstraType)]
struct SourceLocation {
    chunk: String,
    line: Option<u64>,
}

#[derive(Serialize, Deserialize, AstraType)]
struct OpenedSource {
    editor: String,
}

#[derive(Serialize, Deserialize, AstraType)]
struct IsA {
    class: String,
    ancestor: String,
}

#[derive(Serialize, Deserialize, AstraType)]
struct ViewRequest {
    plugin: String,
    method: String,
}

#[derive(Serialize, Deserialize, AstraType)]
struct ViewAccess {
    read: bool,
}

#[derive(Serialize, Deserialize, AstraType)]
struct SelectionFact {
    id: InstanceRef,
    class: String,
    attributes: Vec<String>,
    tags: Vec<String>,
}

#[derive(Serialize, Deserialize, AstraType)]
struct Since {
    since: Option<String>,
}

#[derive(Serialize, Deserialize, AstraType)]
#[serde(tag = "kind", rename_all = "camelCase")]
enum ChangeKind {
    Edit,
    Undo,
    Redo,
    Preview,
    Remote,
}

#[derive(Serialize, Deserialize, AstraType)]
struct InstanceAtChange {
    id: InstanceRef,
    name: String,
    class: String,
    ancestors: Vec<InstanceRef>,
}

#[derive(Serialize, Deserialize, AstraType)]
struct ChangedInstance {
    id: InstanceRef,
    name: String,
    class: String,
    ancestors: Vec<InstanceRef>,
    what: Vec<String>,
}

#[derive(Serialize, Deserialize, AstraType)]
struct Change {
    revision: String,
    kind: ChangeKind,
    label: String,
    everything: bool,
    added: Vec<InstanceAtChange>,
    removed: Vec<InstanceAtChange>,
    changed: Vec<ChangedInstance>,
}

#[derive(Serialize, Deserialize, AstraType)]
#[serde(tag = "kind", rename_all = "camelCase")]
enum Changes {
    Reset {
        revision: String,
    },
    Records {
        revision: String,
        records: Vec<Change>,
    },
}

#[derive(Serialize, Deserialize, AstraType)]
struct OpenSession {
    session: u64,
    owner: String,
    label: String,
}

#[derive(Serialize, Deserialize, AstraType)]
struct EndedSession {
    session: u64,
    owner: String,
    reason: String,
}

/// The current preview and the last one that ended, which may both exist.
#[derive(Serialize, Deserialize, AstraType)]
struct Sessions {
    open: Option<OpenSession>,
    ended: Option<EndedSession>,
}

#[derive(Serialize, Deserialize, AstraType)]
struct TestPlan {
    plugin: String,
    filter: Option<String>,
}

#[derive(Serialize, Deserialize, AstraType)]
#[serde(tag = "kind", rename_all = "camelCase")]
enum TestInput {
    Key {
        combo: String,
    },
    Type {
        text: String,
    },
    Down {
        x: f64,
        y: f64,
    },
    Move {
        x: f64,
        y: f64,
    },
    Up,
    Click {
        name: String,
        within: Option<String>,
    },
    Text {
        name: String,
    },
}

#[derive(Serialize, Deserialize, AstraType)]
struct SendInput {
    request: TestInput,
}

#[derive(Serialize, Deserialize, AstraType)]
struct ReadAnswer {
    serial: u64,
}

/// The shell probe can answer with matching text or a reason an action failed.
#[derive(Serialize, Deserialize, AstraType)]
struct InputAnswer {
    ok: bool,
    error: Option<String>,
    texts: Option<Vec<String>>,
}

#[derive(Serialize, Deserialize, AstraType)]
#[serde(tag = "kind", rename_all = "camelCase")]
enum TestAnswer {
    Waiting,
    Answered { answer: InputAnswer },
}

#[derive(Serialize, Deserialize, AstraType)]
#[serde(tag = "kind", rename_all = "camelCase")]
enum TestOutcome {
    Passed,
    Failed,
    Skipped,
}

#[derive(Serialize, Deserialize, AstraType)]
#[serde(tag = "kind", rename_all = "camelCase")]
enum TestReport {
    Result {
        file: String,
        name: String,
        outcome: TestOutcome,
        message: Option<String>,
        ms: f64,
    },
    Output {
        text: String,
    },
    Fatal {
        message: String,
    },
    Done,
}

#[derive(Serialize, Deserialize, AstraType)]
struct Report {
    event: TestReport,
}

#[derive(Serialize, Deserialize, AstraType)]
struct FilesChanged {
    catalog: bool,
    changed: Vec<String>,
}

/// The fields plugins need from the document event, delivered after selection.
#[derive(Serialize, Deserialize, AstraType)]
#[serde(rename_all = "camelCase")]
struct DocumentChanged {
    revision: String,
    session: Option<OpenSession>,
    session_ended: Option<EndedSession>,
}

/// Git progress and its terminal outcomes. An update preview is published
/// only after its details are available for display.
#[derive(Serialize, Deserialize, AstraType)]
#[serde(tag = "stage", rename_all = "camelCase")]
enum JobEvent {
    Cloning {
        job: u64,
        message: String,
    },
    Checking {
        job: u64,
        message: String,
    },
    Done {
        job: u64,
        message: String,
        id: String,
        name: String,
    },
    Failed {
        job: u64,
        message: String,
    },
    Current {
        job: u64,
        message: String,
        id: String,
        name: String,
    },
    Preview {
        job: u64,
        message: String,
        id: String,
        name: String,
        preview: UpdatePreview,
    },
}

fn tag_plugin_field(row: &mut Value, field: &str) {
    if let Some(value) = row.get_mut(field)
        && value.is_string()
    {
        *value = json!({ "kind": value.take() });
    }
}

fn untag_plugin_field(row: &mut Value, field: &str) {
    if let Some(value) = row.get_mut(field)
        && let Some(kind) = value.get("kind").cloned()
    {
        *value = kind;
    }
}

fn tag_permissions(row: &mut Value) {
    if let Some(permissions) = row.get_mut("permissions") {
        tag_plugin_field(permissions, "document");
        tag_plugin_field(permissions, "assets");
    }
}

pub(super) fn tag_permission_rows(row: &mut Value, field: &str) {
    if let Some(rows) = row.get_mut(field).and_then(Value::as_array_mut) {
        for permission in rows {
            tag_plugin_field(permission, "tone");
        }
    }
}

fn tag_plugin_reply(wire: &str, reply: &mut Value) {
    if let Some(entries) = reply.get_mut("plugins").and_then(Value::as_array_mut) {
        for entry in entries {
            tag_plugin_field(entry, "shadowedBy");
            tag_permissions(entry);
            tag_permission_rows(entry, "permissionRows");
            if let Some(activation) = entry.get_mut("activation") {
                tag_plugin_field(activation, "review");
            }
        }
    }

    match wire {
        "plugins.load" => {
            tag_plugin_field(reply, "origin");
            if let Some(manifest) = reply.get_mut("manifest") {
                tag_permissions(manifest);
            }
        }
        "plugins.changes" => {
            if let Some(records) = reply.get_mut("records").and_then(Value::as_array_mut) {
                for record in records {
                    tag_plugin_field(record, "kind");
                }
            }
        }
        "plugins.validate" => {
            if let Some(findings) = reply.get_mut("findings").and_then(Value::as_array_mut) {
                for finding in findings {
                    tag_plugin_field(finding, "severity");
                }
            }
        }
        _ => {}
    }
}

macro_rules! plugin_operation {
    ($wire:literal => $client:literal, $doc:literal, $request:ty => Nothing) => {
        operation!($wire => $client, $doc, $request => Nothing,
            |host: &StudioHost, request: $request| host.plugin_wire($wire, &request).map(|_| Nothing),
            HostFailure::malformed)
    };
    ($wire:literal => $client:literal, $doc:literal, $request:ty => $reply:ty) => {
        operation!($wire => $client, $doc, $request => $reply,
            |host: &StudioHost, request: $request| read($wire, host.plugin_wire($wire, &request)?),
            HostFailure::malformed)
    };
}

pub(super) static PLUGINS: Domain<StudioHost, HostFailure> = Domain {
    name: "Plugins",
    doc: "Manages plugins, file selection and Studio test runs.",
    source: "crates/studio/src/host/plugins_contract.rs",
    codes: &["malformed", "unreadable", "notTesting"],
    operations: &[
        plugin_operation!("plugins.list" => "list", "Installed plugin copies detected by Studio.", () => Catalog),
        plugin_operation!("plugins.load" => "load", "Read and authorize the load of a plugin.", PluginId => Loaded),
        plugin_operation!("plugins.unload" => "unload", "Stop authorizing the plugin's calls and close its outstanding choosers.", PluginId => Nothing),
        plugin_operation!("plugins.setEnabled" => "setEnabled", "Change whether a copy may run.", Enable => Catalog),
        plugin_operation!("plugins.approve" => "approve", "Grant the permissions requested by this copy.", FindPlugin => Catalog),
        plugin_operation!("plugins.uninstall" => "uninstall", "Remove an installed or linked copy.", FindPlugin => Catalog),
        plugin_operation!("plugins.link" => "link", "Link to a local plugin folder.", PathRequest => Catalog),
        plugin_operation!("plugins.install" => "install", "Start installing a Git package.", Install => StartedJob),
        plugin_operation!("plugins.update" => "update", "Start fetching the latest version of a Git package.", PluginId => StartedJob),
        plugin_operation!("plugins.create" => "create", "Create a local plugin from the scaffold.", Create => Created),
        plugin_operation!("plugins.reveal" => "reveal", "Open a plugin folder in the file manager.", PathRequest => Nothing),
        plugin_operation!("plugins.updateTypes" => "updateTypes", "Write the current SDK types to an editable copy.", FindPlugin => Nothing),
        plugin_operation!("plugins.validate" => "validate", "Check a plugin's files without running it.", FindPlugin => Validation),
        plugin_operation!("plugins.checkUpdate" => "checkUpdate", "Fetch a newer version for review.", FindPlugin => StartedJob),
        plugin_operation!("plugins.preview" => "preview", "Read the details of a fetched update.", PreviewRequest => UpdatePreview),
        plugin_operation!("plugins.applyUpdate" => "applyUpdate", "Install the fetched update.", PreviewRequest => Catalog),
        plugin_operation!("plugins.discardPreview" => "discardPreview", "Remove an unused update preview.", PreviewRequest => Nothing),
        plugin_operation!("plugins.rollback" => "rollback", "Restore the version installed before the current one.", FindPlugin => Catalog),
        plugin_operation!("plugins.pickFile" => "pickFile", "Opens a file picker.", Pick => FileToken),
        operation!("plugins.pickPoll" => "pickPoll", "Read a chooser's status or consume its final answer.", FileToken => PickState,
            |host: &StudioHost, request: FileToken| {
                let mut answer = host.plugin_wire("plugins.pickPoll", &request)?;
                let kind = if answer.flag("pending") {
                    "pending"
                } else if answer.flag("cancelled") {
                    "cancelled"
                } else if answer.get("saved").is_some() {
                    "saved"
                } else if answer.get("files").is_some() {
                    "files"
                } else {
                    "file"
                };
                answer["kind"] = kind.into();
                read("plugins.pickPoll", answer)
            }, HostFailure::malformed),
        plugin_operation!("plugins.importFile" => "importFile", "Reads the file selected in the Import dialog.", PathRequest => FilePayload),
        plugin_operation!("plugins.allow" => "allow", "Check access before answering a plugin's request about the view.", ViewRequest => ViewAccess),
        plugin_operation!("plugins.selectionFacts" => "selectionFacts", "Selection details available to command predicates.", () => Vec<SelectionFact>),
        plugin_operation!("plugins.isA" => "isA", "Check the class hierarchy for command predicates.", IsA => bool),
        plugin_operation!("plugins.openSource" => "openSource", "Open a source location inside an installed plugin.", SourceLocation => OpenedSource),
        plugin_operation!("plugins.session" => "session", "The open preview and the last preview that ended.", () => Sessions),
        plugin_operation!("plugins.cancelSession" => "cancelSession", "True if Studio canceled the active preview.", () => bool),
        operation!("plugins.changes" => "changes", "Changes since a document revision, or a reset when the revision is no longer known.", Since => Changes,
            |host: &StudioHost, request: Since| {
                let mut answer = host.plugin_wire("plugins.changes", &request)?;
                answer["kind"] = if answer.flag("reset") { "reset" } else { "records" }.into();
                read("plugins.changes", answer)
            }, HostFailure::malformed),
        operation!("plugins.testPlan" => "testPlan", "The active test plan, when Studio was started for a test run.", () => Option<TestPlan>,
            |host: &StudioHost, (): ()| {
                if host.testing_plugin().is_none() {
                    return Ok(None);
                }
                read("plugins.testPlan", host.plugin_wire("plugins.testPlan", &())?).map(Some)
            }, HostFailure::malformed),
        operation!("plugins.testEdit" => "testEdit", "Apply a test fixture as one edit.", EditRequest => EditOutcome,
            |host: &StudioHost, request: EditRequest| host.plugin_test_edit(request), HostFailure::malformed),
        plugin_operation!("plugins.testReset" => "testReset", "Undo the edits since the test run began.", () => usize),
        plugin_operation!("plugins.testInput" => "testInput", "Queue input to the Studio test window.", SendInput => u64),
        operation!("plugins.testAnswer" => "testAnswer", "Poll for the test window to finish handling input.", ReadAnswer => TestAnswer,
            |host: &StudioHost, request: ReadAnswer| {
                let mut answer = host.plugin_wire("plugins.testAnswer", &request)?;
                answer["kind"] = if answer.flag("done") { "answered" } else { "waiting" }.into();
                read("plugins.testAnswer", answer)
            }, HostFailure::malformed),
        plugin_operation!("plugins.testReport" => "testReport", "Record output, a result, or the end of the test run.", Report => Nothing),
    ],
    events: &[
        Event {
            wire: "plugins",
            client: "onFilesChanged",
            doc: "Plugin sources or discovery have changed on disk.",
            payload: shape_of::<FilesChanged>,
        },
        Event {
            wire: "plugins.job",
            client: "onJob",
            doc: "Progress or the terminal outcome of a plugin Git job.",
            payload: shape_of::<JobEvent>,
        },
        Event {
            wire: "document",
            client: "onDocumentChanged",
            doc: "The document revision or preview session changed.",
            payload: shape_of::<DocumentChanged>,
        },
    ],
};

impl StudioHost {
    fn plugin_wire<R: Serialize>(&self, wire: &str, request: &R) -> Result<Value, HostFailure> {
        if wire.starts_with("plugins.test") && self.testing_plugin().is_none() {
            return Err(HostFailure::new(
                "notTesting",
                "Studio is not running plugin tests",
            ));
        }
        let mut payload = serde_json::to_value(request)
            .map_err(|error| HostFailure::malformed(wire, error.to_string()))?;
        match wire {
            "plugins.create" => {
                for field in ["document", "assets", "location"] {
                    untag_plugin_field(&mut payload, field);
                }
            }
            "plugins.testReport" => {
                if let Some(event) = payload.get_mut("event") {
                    untag_plugin_field(event, "outcome");
                }
            }
            _ => {}
        }
        let mut reply = self
            .plugins_invoke(wire, &payload)
            .map_err(|problem| HostFailure::new("failed", problem))?;
        tag_plugin_reply(wire, &mut reply);
        Ok(reply)
    }
}
