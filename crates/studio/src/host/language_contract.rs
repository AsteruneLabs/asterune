use std::collections::BTreeMap;

use asterune_game_core::HostFailure;
use asterune_luau_contract::{AstraType, Domain, Nothing, operation};
use serde::{Deserialize, Serialize, de::DeserializeOwned};
use serde_json::{Value, json};

use super::StudioHost;
use super::document_contract::read;

#[derive(Serialize, Deserialize, AstraType)]
#[serde(rename_all = "camelCase")]
struct Range {
    line: u64,
    column: u64,
    end_line: u64,
    end_column: u64,
}

#[derive(Serialize, Deserialize, AstraType)]
#[serde(rename_all = "camelCase")]
struct Diagnostic {
    line: u64,
    column: u64,
    end_line: u64,
    end_column: u64,
    severity: String,
    code: String,
    message: String,
    tag: Option<String>,
    role: Option<String>,
}

#[derive(Serialize, Deserialize, AstraType)]
#[serde(rename_all = "camelCase")]
struct Diagnostics {
    mode: Option<String>,
    diagnostics: Vec<Diagnostic>,
}

#[derive(Serialize, Deserialize, AstraType)]
#[serde(rename_all = "camelCase")]
struct HighlightToken {
    column: u64,
    length: u64,
    kind: String,
    modifiers: u8,
}

#[derive(Serialize, Deserialize, AstraType)]
#[serde(tag = "kind", rename_all = "camelCase")]
enum Highlights {
    Done {
        lines: BTreeMap<String, Vec<HighlightToken>>,
    },
    Pending,
}

#[derive(Serialize, Deserialize, AstraType)]
#[serde(rename_all = "camelCase")]
struct Edit {
    line: u64,
    column: u64,
    end_line: u64,
    end_column: u64,
    text: String,
}

#[derive(Serialize, Deserialize, AstraType)]
#[serde(rename_all = "camelCase")]
struct CompletionItem {
    label: String,
    kind: String,
    detail: Option<String>,
    documentation: Option<String>,
    insert: String,
    sort: String,
    deprecated: bool,
    class: Option<String>,
    edits: Option<Vec<Edit>>,
    filter: Option<String>,
    /// Rust item origin, such as `(as Into)` or `(use std::fmt)`.
    origin: Option<String>,
}

#[derive(Serialize, Deserialize, AstraType)]
#[serde(rename_all = "camelCase")]
struct Completion {
    line: u64,
    column: u64,
    end_line: u64,
    end_column: u64,
    items: Vec<CompletionItem>,
    context: String,
    language: Option<String>,
}

#[derive(Serialize, Deserialize, AstraType)]
#[serde(rename_all = "camelCase")]
struct Hover {
    kind: String,
    code: String,
    documentation: Option<String>,
    tags: Option<Vec<String>>,
    path: Option<String>,
    language: Option<String>,
    range: Option<Range>,
}

#[derive(Serialize, Deserialize, AstraType)]
#[serde(rename_all = "camelCase")]
struct Signature {
    label: String,
    parameters: Vec<[u64; 2]>,
    documentation: Option<String>,
}

#[derive(Serialize, Deserialize, AstraType)]
#[serde(rename_all = "camelCase")]
struct SignatureHelp {
    signatures: Vec<Signature>,
    active_signature: u64,
    active_parameter: u64,
    anchor_line: u64,
    anchor_column: u64,
    language: Option<String>,
}

#[derive(Serialize, Deserialize, AstraType)]
#[serde(tag = "kind", rename_all = "camelCase")]
enum Definition {
    Source {
        line: u64,
        column: u64,
        #[serde(rename = "endLine")]
        end_line: u64,
        #[serde(rename = "endColumn")]
        end_column: u64,
        id: u64,
        script: Option<String>,
        #[serde(rename = "readOnly")]
        read_only: bool,
    },
    Builtin {
        line: u64,
        column: u64,
        #[serde(rename = "endLine")]
        end_line: u64,
        #[serde(rename = "endColumn")]
        end_column: u64,
        file: String,
    },
    Instance {
        id: u64,
    },
}

#[derive(Serialize, Deserialize, AstraType)]
#[serde(rename_all = "camelCase")]
struct Reference {
    line: u64,
    column: u64,
    end_line: u64,
    end_column: u64,
    id: u64,
    script: Option<String>,
    write: bool,
    declaration: bool,
    text: String,
}

#[derive(Serialize, Deserialize, AstraType)]
#[serde(tag = "kind", rename_all = "camelCase")]
enum PrepareRename {
    Ready { range: Range, text: String },
    Error { error: String },
    Pending,
}

#[derive(Serialize, Deserialize, AstraType)]
#[serde(rename_all = "camelCase")]
struct RenamedScript {
    id: u64,
    script: Option<String>,
    edits: Vec<Edit>,
    source: String,
}

#[derive(Serialize, Deserialize, AstraType)]
#[serde(tag = "kind", rename_all = "camelCase")]
enum Renamed {
    Done { scripts: Vec<RenamedScript> },
    Absent,
    Error { error: String },
    Pending,
}

#[derive(Serialize, Deserialize, AstraType)]
#[serde(rename_all = "camelCase")]
struct Symbol {
    line: u64,
    column: u64,
    end_line: u64,
    end_column: u64,
    name: String,
    kind: String,
    detail: Option<String>,
    start_line: u64,
    children: Vec<Symbol>,
}

#[derive(Serialize, Deserialize, AstraType)]
#[serde(rename_all = "camelCase")]
struct Fold {
    start: u64,
    end_line: u64,
    kind: Option<String>,
}

#[derive(Serialize, Deserialize, AstraType)]
#[serde(tag = "kind", rename_all = "camelCase")]
enum Formatted {
    Text { text: String },
    Error { error: String },
    Absent,
}

#[derive(Serialize, Deserialize, AstraType)]
#[serde(tag = "kind", rename_all = "camelCase")]
enum Organized {
    Text { text: String },
    Edits { edits: Vec<Edit>, title: String },
    Error { error: String },
    Unchanged,
    Absent,
    Pending,
}

#[derive(Serialize, Deserialize, AstraType)]
#[serde(tag = "kind", rename_all = "camelCase")]
enum Action {
    Edits {
        title: String,
        category: Option<String>,
        edits: Vec<Edit>,
    },
    Resolve {
        title: String,
        category: Option<String>,
        preferred: Option<bool>,
        index: usize,
    },
}

#[derive(Serialize, Deserialize, AstraType)]
#[serde(tag = "kind", rename_all = "camelCase")]
enum Applied {
    Edits { edits: Vec<Edit>, title: String },
    Error { error: String },
    Absent,
    Pending,
}

#[derive(Serialize, Deserialize, AstraType)]
#[serde(tag = "kind", rename_all = "camelCase")]
enum Inlays {
    Done { lines: BTreeMap<String, String> },
    Pending,
}

#[derive(Serialize, Deserialize, AstraType)]
#[serde(rename_all = "camelCase")]
struct FixApplied {
    fixed: String,
}

#[derive(Serialize, Deserialize, AstraType)]
#[serde(rename_all = "camelCase")]
struct ProblemFix {
    id: String,
    label: String,
}

#[derive(Serialize, Deserialize, AstraType)]
#[serde(rename_all = "camelCase")]
struct Problem {
    line: u64,
    column: u64,
    end_line: u64,
    end_column: u64,
    severity: String,
    code: String,
    text: String,
    tag: Option<String>,
    line_text: Option<String>,
    property: Option<String>,
    fixes: Option<Vec<ProblemFix>>,
    message: Option<String>,
    role: Option<String>,
}

#[derive(Serialize, Deserialize, AstraType)]
#[serde(rename_all = "camelCase")]
struct ScriptProblems {
    id: u64,
    script: String,
    class: String,
    path: String,
    mode: Option<String>,
    kind: Option<String>,
    errors: usize,
    warnings: usize,
    infos: usize,
    hints: Option<usize>,
    problems: Vec<Problem>,
}

#[derive(Serialize, Deserialize, AstraType)]
#[serde(rename_all = "camelCase")]
struct Problems {
    scripts: Vec<ScriptProblems>,
    errors: usize,
    warnings: usize,
    infos: usize,
    hints: Option<usize>,
    checked: Option<usize>,
    /// Some scripts answered with their last analysis (the budget ran out):
    /// ask again.
    pending: Option<bool>,
    ms: Option<f64>,
    /// Hash of diagnostic counts and groups.
    digest: Option<String>,
    /// They are still those `since` named: `scripts` is left empty.
    same: Option<bool>,
}

#[derive(Serialize, Deserialize, AstraType)]
#[serde(rename_all = "camelCase")]
struct ExcerptLine {
    line: u64,
    text: String,
}

#[derive(Serialize, Deserialize, AstraType)]
#[serde(rename_all = "camelCase")]
struct Excerpt {
    lines: Vec<ExcerptLine>,
    count: usize,
}

#[derive(Serialize, Deserialize, AstraType)]
#[serde(rename_all = "camelCase")]
struct Builtin {
    name: String,
    source: String,
}

#[derive(Serialize, Deserialize, AstraType)]
#[serde(tag = "kind", rename_all = "camelCase")]
enum CompletionReply {
    Done { value: Option<Completion> },
    Pending,
}

#[derive(Serialize, Deserialize, AstraType)]
#[serde(tag = "kind", rename_all = "camelCase")]
enum HoverReply {
    Done { value: Option<Hover> },
    Pending,
}

#[derive(Serialize, Deserialize, AstraType)]
#[serde(tag = "kind", rename_all = "camelCase")]
enum SignatureReply {
    Done { value: Option<SignatureHelp> },
    Pending,
}

#[derive(Serialize, Deserialize, AstraType)]
#[serde(tag = "kind", rename_all = "camelCase")]
enum Definitions {
    Done { rows: Vec<Definition> },
    Pending,
}

#[derive(Serialize, Deserialize, AstraType)]
#[serde(tag = "kind", rename_all = "camelCase")]
enum References {
    Done { rows: Vec<Reference> },
    Pending,
}

#[derive(Serialize, Deserialize, AstraType)]
#[serde(tag = "kind", rename_all = "camelCase")]
enum Symbols {
    Done { rows: Vec<Symbol> },
    Pending,
}

#[derive(Serialize, Deserialize, AstraType)]
#[serde(tag = "kind", rename_all = "camelCase")]
enum Folds {
    Done { rows: Vec<Fold> },
    Pending,
}

#[derive(Serialize, Deserialize, AstraType)]
#[serde(tag = "kind", rename_all = "camelCase")]
enum Actions {
    Done { rows: Vec<Action> },
    Pending,
}

#[derive(Serialize, Deserialize, AstraType)]
#[serde(rename_all = "camelCase")]
struct Sync {
    id: u64,
    source: Option<String>,
}

#[derive(Serialize, Deserialize, AstraType)]
#[serde(rename_all = "camelCase")]
struct Id {
    id: u64,
}

#[derive(Serialize, Deserialize, AstraType)]
#[serde(rename_all = "camelCase")]
struct At {
    id: u64,
    line: u64,
    column: u64,
}

#[derive(Serialize, Deserialize, AstraType)]
#[serde(rename_all = "camelCase")]
struct Window {
    id: u64,
    from: Option<u64>,
    to: Option<u64>,
}

#[derive(Serialize, Deserialize, AstraType)]
#[serde(rename_all = "camelCase")]
struct InlayWindow {
    id: u64,
    from: u64,
    to: u64,
}

#[derive(Serialize, Deserialize, AstraType)]
#[serde(rename_all = "camelCase")]
struct Rename {
    id: u64,
    line: u64,
    column: u64,
    name: String,
}

#[derive(Serialize, Deserialize, AstraType)]
#[serde(rename_all = "camelCase")]
struct Format {
    id: u64,
    indent: Option<String>,
}

#[derive(Serialize, Deserialize, AstraType)]
#[serde(rename_all = "camelCase")]
struct Selection {
    id: u64,
    line: u64,
    column: u64,
    end_line: u64,
    end_column: u64,
}

#[derive(Serialize, Deserialize, AstraType)]
#[serde(rename_all = "camelCase")]
struct Resolve {
    id: u64,
    index: usize,
}

#[derive(Serialize, Deserialize, AstraType)]
#[serde(rename_all = "camelCase")]
struct Fix {
    id: u64,
    fix: String,
}

/// How long checking scripts again may take, in milliseconds.
#[derive(Serialize, Deserialize, AstraType)]
#[serde(rename_all = "camelCase")]
struct ProblemsOf {
    budget: Option<f64>,
    since: Option<String>,
}

#[derive(Serialize, Deserialize, AstraType)]
#[serde(rename_all = "camelCase")]
struct Around {
    id: u64,
    line: u64,
    before: u64,
    after: u64,
}

#[derive(Serialize, Deserialize, AstraType)]
#[serde(rename_all = "camelCase")]
struct File {
    file: String,
}

pub(crate) static LANGUAGE: Domain<StudioHost, HostFailure> = Domain {
    name: "Language",
    doc: "Provides code analysis and editing for Astra and Rust.",
    source: "crates/studio/src/host/language_contract.rs",
    codes: &["malformed", "unreadable"],
    operations: &[
        operation!("lang.sync" => "sync", "Tracks the text in an open editor.", Sync => Nothing,
            |host: &StudioHost, request: Sync| host.language_answer("lang.sync", &request), HostFailure::malformed),
        operation!("lang.close" => "close", "Drops the editor's live text.", Id => Nothing,
            |host: &StudioHost, request: Id| host.language_answer("lang.close", &request), HostFailure::malformed),
        operation!("lang.diagnostics" => "diagnostics", "Problems in a script and its analysis mode.", Id => Diagnostics,
            |host: &StudioHost, request: Id| host.language_answer("lang.diagnostics", &request), HostFailure::malformed),
        operation!("lang.highlights" => "highlights", "Colour tokens by their line number.", Window => Highlights,
            |host: &StudioHost, request: Window| host.language_answer("lang.highlights", &request), HostFailure::malformed),
        operation!("lang.complete" => "complete", "Completions and the text they replace.", At => CompletionReply,
            |host: &StudioHost, request: At| host.language_answer("lang.complete", &request), HostFailure::malformed),
        operation!("lang.hover" => "hover", "Type and documentation under the pointer.", At => HoverReply,
            |host: &StudioHost, request: At| host.language_answer("lang.hover", &request), HostFailure::malformed),
        operation!("lang.signature" => "signature", "Signatures of the call at the caret.", At => SignatureReply,
            |host: &StudioHost, request: At| host.language_answer("lang.signature", &request), HostFailure::malformed),
        operation!("lang.definition" => "definition", "Locations the name resolves to.", At => Definitions,
            |host: &StudioHost, request: At| host.language_answer("lang.definition", &request), HostFailure::malformed),
        operation!("lang.references" => "references", "Uses of the name in the project.", At => References,
            |host: &StudioHost, request: At| host.language_answer("lang.references", &request), HostFailure::malformed),
        operation!("lang.occurrences" => "occurrences", "Uses of the name in this script.", At => References,
            |host: &StudioHost, request: At| host.language_answer("lang.occurrences", &request), HostFailure::malformed),
        operation!("lang.prepareRename" => "prepareRename", "The name and range that can be renamed.", At => PrepareRename,
            |host: &StudioHost, request: At| host.language_answer("lang.prepareRename", &request), HostFailure::malformed),
        operation!("lang.rename" => "rename", "Edits to rename a name across scripts.", Rename => Renamed,
            |host: &StudioHost, request: Rename| host.language_answer("lang.rename", &request), HostFailure::malformed),
        operation!("lang.symbols" => "symbols", "The declaration outline.", Id => Symbols,
            |host: &StudioHost, request: Id| host.language_answer("lang.symbols", &request), HostFailure::malformed),
        operation!("lang.folds" => "folds", "Line ranges that can be folded.", Id => Folds,
            |host: &StudioHost, request: Id| host.language_answer("lang.folds", &request), HostFailure::malformed),
        operation!("lang.format" => "format", "Formats the open text.", Format => Formatted,
            |host: &StudioHost, request: Format| host.language_answer("lang.format", &request), HostFailure::malformed),
        operation!("lang.organizeImports" => "organizeImports", "Reorders imports.", Id => Organized,
            |host: &StudioHost, request: Id| host.language_answer("lang.organizeImports", &request), HostFailure::malformed),
        operation!("lang.actions" => "actions", "Quick fixes and refactors for the selection.", Selection => Actions,
            |host: &StudioHost, request: Selection| host.language_answer("lang.actions", &request), HostFailure::malformed),
        operation!("lang.applyAction" => "applyAction", "Resolves and applies a code action.", Resolve => Applied,
            |host: &StudioHost, request: Resolve| host.language_answer("lang.applyAction", &request), HostFailure::malformed),
        operation!("lang.inlays" => "inlays", "Type and argument hints by line.", InlayWindow => Inlays,
            |host: &StudioHost, request: InlayWindow| host.language_answer("lang.inlays", &request), HostFailure::malformed),
        operation!("lang.fixProblem" => "fixProblem", "Carries out a problem's fix.", Fix => FixApplied,
            |host: &StudioHost, request: Fix| host.language_answer("lang.fixProblem", &request), HostFailure::malformed),
        operation!("lang.problems" => "problems", "Problems grouped by script: with a budget, scripts left once it is spent answer with their last analysis and `pending` says to ask again.", ProblemsOf => Problems,
            |host: &StudioHost, request: ProblemsOf| host.language_answer("lang.problems", &request), HostFailure::malformed),
        operation!("lang.excerpt" => "excerpt", "Lines of source around a problem.", Around => Option<Excerpt>,
            |host: &StudioHost, request: Around| host.language_answer("lang.excerpt", &request), HostFailure::malformed),
        operation!("lang.builtin" => "builtin", "A read-only definition file.", File => Option<Builtin>,
            |host: &StudioHost, request: File| host.language_answer("lang.builtin", &request), HostFailure::malformed),
    ],
    events: &[],
};

impl StudioHost {
    fn language_answer<R: Serialize, T: DeserializeOwned>(
        &self,
        wire: &str,
        request: &R,
    ) -> Result<T, HostFailure> {
        let payload = serde_json::to_value(request).unwrap_or(Value::Null);
        let answer = self
            .lang_invoke(wire, &payload)
            .map_err(|problem| HostFailure::new("failed", problem))?;
        read(wire, reply(wire, answer))
    }
}

fn reply(wire: &str, mut answer: Value) -> Value {
    if answer["kind"] == "pending" {
        return answer;
    }
    match wire {
        "lang.sync" | "lang.close" => serde_json::to_value(Nothing).expect("unit reply"),
        "lang.diagnostics" if !answer.is_object() => json!({ "diagnostics": [] }),
        "lang.highlights" | "lang.inlays" => {
            json!({ "kind": "done", "lines": answer.get_mut("lines").map_or_else(|| json!({}), Value::take) })
        }
        "lang.hover" => {
            if let Some(line) = answer.get("line") {
                let range = json!({
                    "line": line, "column": answer["column"],
                    "endLine": answer["endLine"], "endColumn": answer["endColumn"],
                });
                answer["range"] = range;
            }
            json!({ "kind": "done", "value": answer })
        }
        "lang.complete" | "lang.signature" => json!({ "kind": "done", "value": answer }),
        "lang.definition" | "lang.references" | "lang.occurrences" | "lang.symbols"
        | "lang.folds" | "lang.actions" => {
            let rows = if answer.is_array() { answer } else { json!([]) };
            json!({ "kind": "done", "rows": rows })
        }
        "lang.prepareRename" => {
            if answer.is_null() || answer.get("text").is_some_and(Value::is_null) {
                json!({ "kind": "error", "error": crate::i18n::tr!("shell.labels.no_renamable_selection") })
            } else if answer.get("error").is_some() {
                json!({ "kind": "error", "error": answer["error"] })
            } else {
                json!({
                    "kind": "ready", "text": answer["text"],
                    "range": {
                        "line": answer["line"], "column": answer["column"],
                        "endLine": answer["endLine"], "endColumn": answer["endColumn"],
                    },
                })
            }
        }
        "lang.rename" | "lang.format" | "lang.organizeImports" | "lang.applyAction" => {
            let kind = if answer.is_null() {
                "absent"
            } else if answer.get("error").is_some() {
                "error"
            } else if answer.get("scripts").is_some() {
                "done"
            } else if answer.get("edits").is_some() {
                "edits"
            } else if answer["text"].is_string() {
                "text"
            } else {
                "unchanged"
            };
            if answer.is_null() {
                answer = json!({});
            }
            answer["kind"] = json!(kind);
            answer
        }
        _ => answer,
    }
}
