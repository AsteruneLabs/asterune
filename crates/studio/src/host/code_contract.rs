use asterune_game_core::HostFailure;
use asterune_luau_contract::{AstraType, Domain, Nothing, operation};
use serde::{Deserialize, Serialize, de::DeserializeOwned};
use serde_json::{Value, json};

use super::StudioHost;
use super::document_contract::read;

/// The tools that build and analyse the game, as found.
#[derive(Default, Serialize, Deserialize, AstraType)]
#[serde(default)]
pub(crate) struct Toolchain {
    pub cargo: Option<String>,
    pub rustup: Option<bool>,
    pub analyzer: Option<String>,
}

/// Current rust-analyzer activity.
#[derive(Default, Serialize, Deserialize, AstraType)]
#[serde(default)]
pub(crate) struct Analyzer {
    pub ready: bool,
    pub doing: Option<String>,
    pub problem: Option<String>,
    pub running: bool,
}

/// Project language and toolchain status. Astra projects return only `rust = false`.
#[derive(Serialize, Deserialize, AstraType)]
#[serde(rename_all = "camelCase")]
pub(crate) struct State {
    pub rust: bool,
    pub revision: Option<u64>,
    pub trusted: Option<bool>,
    /// Others can edit the project, so trusting it trusts them.
    pub shared: Option<bool>,
    pub toolchain: Option<Toolchain>,
    pub analyzer: Option<Analyzer>,
    pub analyzer_problem: Option<String>,
    pub analyzer_off: Option<bool>,
    /// The background build (the check) is running.
    pub checking: Option<bool>,
    pub installing: Option<String>,
    pub install_problem: Option<String>,
    /// The role rust-analyzer analyses the game as.
    pub analysis_role: Option<String>,
    pub checking_roles: Option<bool>,
}

/// A row of the Explorer's Code tree.
#[derive(Serialize, Deserialize, AstraType)]
pub(crate) struct Row {
    pub id: u64,
    pub name: String,
    /// Relative to the project, with `/`.
    pub path: String,
    pub depth: u64,
    /// `package`, `module`, `folder` or `file`.
    pub kind: String,
    /// `shared`, `client` or `server`: where a module runs.
    pub side: Option<String>,
    pub editable: bool,
    pub parent: bool,
    pub expanded: bool,
    /// A module that only holds others: drawn as a Folder.
    pub folder: Option<bool>,
}

#[derive(Serialize, Deserialize, AstraType)]
pub(crate) struct Tree {
    pub rows: Vec<Row>,
    pub revision: u64,
}

/// A file made: its id.
#[derive(Serialize, Deserialize, AstraType)]
pub(crate) struct Made {
    pub id: u64,
}

/// A module moved or renamed: its id now, and what its paths' rewrite could
/// not be sure of.
#[derive(Serialize, Deserialize, AstraType)]
#[serde(rename_all = "camelCase")]
pub(crate) struct Moved {
    pub id: u64,
    pub not_fixed: Vec<String>,
}

/// Preview of rename edits outside the module and its parent.
#[derive(Serialize, Deserialize, AstraType)]
pub(crate) struct Preview {
    pub from: String,
    pub to: String,
    pub files: Vec<String>,
}

/// A rename: done, to be confirmed, or still being worked out by
/// rust-analyzer (ask again).
#[derive(Serialize, Deserialize, AstraType)]
#[serde(tag = "kind", rename_all = "camelCase")]
pub(crate) enum Renamed {
    Done {
        id: u64,
        #[serde(rename = "notFixed")]
        not_fixed: Vec<String>,
        #[serde(rename = "withoutAnalyzer", default)]
        without_analyzer: bool,
    },
    Preview {
        preview: Preview,
    },
    Pending,
}

#[derive(Serialize, Deserialize, AstraType)]
pub(crate) struct Deleted {
    /// Backup location.
    #[serde(rename = "movedTo")]
    pub moved_to: String,
}

#[derive(Serialize, Deserialize, AstraType)]
pub(crate) struct Installing {
    pub installing: Option<String>,
}

#[derive(Serialize, Deserialize, AstraType)]
struct Selected {
    id: Option<u64>,
}

#[derive(Serialize, Deserialize, AstraType)]
struct Open {
    open: Vec<u64>,
    closed: Vec<u64>,
}

#[derive(Serialize, Deserialize, AstraType)]
struct Make {
    parent: u64,
    name: String,
}

#[derive(Serialize, Deserialize, AstraType)]
struct Rename {
    id: u64,
    name: String,
    confirm: Option<bool>,
}

#[derive(Serialize, Deserialize, AstraType)]
struct Side {
    id: u64,
    side: String,
}

#[derive(Serialize, Deserialize, AstraType)]
struct Into {
    id: u64,
    parent: u64,
}

#[derive(Serialize, Deserialize, AstraType)]
struct Id {
    id: u64,
}

#[derive(Serialize, Deserialize, AstraType)]
struct Save {
    id: u64,
    text: String,
}

#[derive(Serialize, Deserialize, AstraType)]
struct Path {
    path: String,
}

#[derive(Serialize, Deserialize, AstraType)]
struct On {
    on: bool,
}

#[derive(Serialize, Deserialize, AstraType)]
struct Role {
    role: String,
}

#[derive(Serialize, Deserialize, AstraType)]
struct RunTests {
    filter: Option<String>,
    roles: Option<Vec<String>>,
}

/// A Rust game's tests: the run under way, and what each test came to.
#[derive(Serialize, Deserialize, AstraType)]
pub(crate) struct Tests {
    pub running: bool,
    pub filter: Option<String>,
    pub problem: Option<String>,
    pub cases: Vec<TestCase>,
}

#[derive(Serialize, Deserialize, AstraType)]
pub(crate) struct TestCase {
    pub name: String,
    pub role: String,
    pub outcome: TestOutcome,
    pub message: Option<String>,
    pub file: Option<String>,
    pub line: u64,
    pub column: u64,
}

#[derive(Serialize, Deserialize, AstraType)]
#[serde(rename_all = "lowercase")]
pub(crate) enum TestOutcome {
    Passed,
    Failed,
    Ignored,
}

pub(crate) static CODE: Domain<StudioHost, HostFailure> = Domain {
    name: "Code",
    doc: "Manages Rust source files, project trust, toolchains, rust-analyzer and tests.",
    source: "crates/studio/src/host/code_contract.rs",
    codes: &["malformed", "unreadable"],
    operations: &[
        operation!("code.state" => "state", "Returns the project language and available toolchain.", () => State,
            |host: &StudioHost, (): ()| host.code_answer("code.state", &Value::Null), HostFailure::malformed),
        operation!("code.select" => "select", "The code file the Explorer has chosen.", Selected => Nothing,
            |host: &StudioHost, request: Selected| host.code_answer::<_, Value>("code.select", &request).map(|_| Nothing), HostFailure::malformed),
        operation!("code.tree" => "tree", "The rows to draw: packages and `src/` open unless closed, the rest when open.", Open => Tree,
            |host: &StudioHost, request: Open| host.code_answer("code.tree", &request), HostFailure::malformed),
        operation!("code.create" => "create", "A new module under `parent`, declared and installed there.", Make => Made,
            |host: &StudioHost, request: Make| host.code_answer("code.create", &request), HostFailure::malformed),
        operation!("code.folder" => "folder", "A new folder under `parent`.", Make => Made,
            |host: &StudioHost, request: Make| host.code_answer("code.folder", &request), HostFailure::malformed),
        operation!("code.rename" => "rename", "Renames a file; a module everywhere its paths name it.", Rename => Renamed,
            |host: &StudioHost, request: Rename| {
                let answer: Value = host.code_answer("code.rename", &request)?;
                let tagged = if answer["pending"] == true {
                    json!({ "kind": "pending" })
                } else if answer.get("preview").is_some() {
                    json!({ "kind": "preview", "preview": answer["preview"] })
                } else {
                    json!({
                        "kind": "done",
                        "id": answer["id"],
                        "notFixed": answer["notFixed"],
                        "withoutAnalyzer": answer["withoutAnalyzer"].as_bool().unwrap_or(false),
                    })
                };
                read("code.rename", tagged)
            }, HostFailure::malformed),
        operation!("code.move" => "move", "Moves a module to the server, the client or shared.", Side => Moved,
            |host: &StudioHost, request: Side| host.code_answer("code.move", &request), HostFailure::malformed),
        operation!("code.moveInto" => "moveInto", "Moves a module into another, a folder of modules, src or a package.", Into => Moved,
            |host: &StudioHost, request: Into| host.code_answer("code.moveInto", &request), HostFailure::malformed),
        operation!("code.delete" => "delete", "Puts a file aside into `.asterune/deleted/`.", Id => Deleted,
            |host: &StudioHost, request: Id| host.code_answer("code.delete", &request), HostFailure::malformed),
        operation!("code.save" => "save", "Writes a file's text.", Save => Nothing,
            |host: &StudioHost, request: Save| host.code_answer::<_, Value>("code.save", &request).map(|_| Nothing), HostFailure::malformed),
        operation!("code.find" => "find", "The code file a path names (as rustc and a panic name it).", Path => Made,
            |host: &StudioHost, request: Path| host.code_answer("code.find", &request), HostFailure::malformed),
        operation!("code.reveal" => "reveal", "Shows a file in the file manager.", Id => Nothing,
            |host: &StudioHost, request: Id| host.code_answer::<_, Value>("code.reveal", &request).map(|_| Nothing), HostFailure::malformed),
        operation!("code.trust" => "trust", "Trusts the project: its Rust code runs, and its scripts may reach this computer.", () => State,
            |host: &StudioHost, (): ()| host.code_answer("code.trust", &Value::Null), HostFailure::malformed),
        operation!("code.distrust" => "distrust", "Stops trusting the project's code.", () => State,
            |host: &StudioHost, (): ()| host.code_answer("code.distrust", &Value::Null), HostFailure::malformed),
        operation!("code.install" => "install", "Installs what is missing: Rust itself, else rust-analyzer.", () => Installing,
            |host: &StudioHost, (): ()| host.code_answer("code.install", &Value::Null), HostFailure::malformed),
        operation!("code.analyzer" => "setAnalyzer", "Runs rust-analyzer, or stops it.", On => State,
            |host: &StudioHost, request: On| host.code_answer("code.analyzer", &request), HostFailure::malformed),
        operation!("code.check" => "check", "Checks the game (the background build).", () => Nothing,
            |host: &StudioHost, (): ()| host.code_answer::<_, Value>("code.check", &Value::Null).map(|_| Nothing), HostFailure::malformed),
        operation!("code.role" => "setRole", "Analyses the game as a role.", Role => State,
            |host: &StudioHost, request: Role| host.code_answer("code.role", &request), HostFailure::malformed),
        operation!("code.checkRoles" => "checkRoles", "Checks every role with Cargo in the background.", () => State,
            |host: &StudioHost, (): ()| host.code_answer("code.checkRoles", &Value::Null), HostFailure::malformed),
        operation!("tests.state" => "tests", "The Tests panel's state.", () => Tests,
            |host: &StudioHost, (): ()| host.tests_answer("tests.state", &Value::Null), HostFailure::malformed),
        operation!("tests.run" => "runTests", "Runs the game's tests.", RunTests => Tests,
            |host: &StudioHost, request: RunTests| host.tests_answer("tests.run", &request), HostFailure::malformed),
    ],
    events: &[],
};

impl StudioHost {
    fn code_answer<R: Serialize, T: DeserializeOwned>(
        &self,
        wire: &str,
        request: &R,
    ) -> Result<T, HostFailure> {
        let payload = serde_json::to_value(request).unwrap_or(Value::Null);
        let answer = self
            .code_invoke(wire, &payload)
            .map_err(|problem| HostFailure::new("failed", problem))?;
        read(wire, answer)
    }

    fn tests_answer<R: Serialize, T: DeserializeOwned>(
        &self,
        wire: &str,
        request: &R,
    ) -> Result<T, HostFailure> {
        let payload = serde_json::to_value(request).unwrap_or(Value::Null);
        let answer = self
            .tests_invoke(wire, &payload)
            .map_err(|problem| HostFailure::new("failed", problem))?;
        read(wire, answer)
    }
}
