mod edits;

use asterune_platform::time::{Duration, Instant};
use std::cell::{Cell, RefCell};
use std::collections::{BTreeMap, HashMap};
use std::path::{Path, PathBuf};

use asterune_game_core::HostFailure;
use asterune_game_core::assets::{self, AssetKind, AssetPath};
use asterune_game_core::instance::InstanceId;
use asterune_luau_contract::{AstraType, Domain, Nothing, operation};
use asterune_texture_graph::{
    Env, Evaluator, ExportFormat, Graph, NODES, Picture, Unmade, Value, ValueKind,
};
use serde::{Deserialize, Serialize};
use serde_json::json;

use super::StudioHost;
use super::file_steps::{FileStep, FileSteps, write_file};
use super::tasks::Begun;
use crate::StudioDocument;
use crate::i18n::tr;
use crate::tasks::{Commit, TaskContext, TaskError, TaskId};
pub(crate) use edits::Edit;

pub(super) const PREFIX: &str = "texgraph:";
const THUMB: u32 = 112;
const RELOAD_EVERY: Duration = Duration::from_millis(120);
const PREVIEW_OWNER: &str = "texgraph";

struct Opened {
    content: String,
    file: PathBuf,
    graph: Graph,
}

#[derive(Default)]
pub(crate) struct GraphState {
    open: RefCell<Option<Opened>>,
    evaluator: RefCell<Evaluator>,
    thumbs: RefCell<BTreeMap<u32, (usize, String)>>,
    issues: RefCell<Vec<(u32, String)>>,
    history: FileSteps,
    coalescing: RefCell<Option<(String, u64)>>,
    serial: Cell<u64>,
    revision: Cell<u64>,
    made_at: Cell<(u64, u64)>,
    thumbs_later: Cell<Option<u64>>,
    showing: RefCell<Vec<Showing>>,
    reload_files: RefCell<std::collections::BTreeSet<String>>,
    reload_due: Cell<Option<Instant>>,
    reloaded: Cell<Option<Instant>>,
    reads: RefCell<HashMap<PathBuf, GraphReads>>,
}

struct Showing {
    graph: Graph,
    node: u32,
    size: (u32, u32),
    key: String,
    label: String,
    evaluator: Evaluator,
    seen: u64,
}

struct GraphReads {
    changed: Option<(asterune_platform::time::SystemTime, u64)>,
    content: String,
    reads: Vec<String>,
}

#[derive(Serialize, AstraType)]
#[serde(rename_all = "camelCase")]
pub(crate) struct ValueSpec {
    name: String,
    /// number, whole, choice, color, bool, text, code, stops or image.
    kind: String,
    min: Option<f64>,
    max: Option<f64>,
    options: Vec<String>,
    default: serde_json::Value,
}

#[derive(Serialize, AstraType)]
#[serde(rename_all = "camelCase")]
pub(crate) struct NodeKind {
    kind: String,
    /// Generate, Adjust, Combine, Filter, Custom or Output.
    category: String,
    doc: String,
    inputs: Vec<String>,
    values: Vec<ValueSpec>,
}

#[derive(Serialize, AstraType)]
#[serde(rename_all = "camelCase")]
pub(crate) struct NodeView {
    id: u32,
    kind: String,
    at: [f32; 2],
    /// Values set on it (a parameter binding is `{ parameter = name }`).
    values: BTreeMap<String, serde_json::Value>,
    /// The node feeding each input, by input name.
    inputs: BTreeMap<String, u32>,
    /// The interface image of its picture.
    thumbnail: Option<String>,
    issue: Option<String>,
    /// An Output node's name.
    output: Option<String>,
}

#[derive(Serialize, AstraType)]
#[serde(rename_all = "camelCase")]
pub(crate) struct ParameterView {
    name: String,
    /// number, color, bool, text or image.
    kind: String,
    default: serde_json::Value,
    min: Option<f64>,
    max: Option<f64>,
}

#[derive(Serialize, AstraType)]
#[serde(rename_all = "camelCase")]
pub(crate) struct ExportView {
    output: String,
    format: String,
    file: String,
    /// The graph changed since it was written.
    stale: bool,
}

#[derive(Serialize, AstraType)]
#[serde(rename_all = "camelCase")]
pub(crate) struct GraphView {
    /// Texture graph asset ID, such as `asset://TextureGraphs/Rock.texgraph`.
    path: String,
    name: String,
    width: u32,
    height: u32,
    seed: u32,
    parameters: Vec<ParameterView>,
    nodes: Vec<NodeView>,
    outputs: Vec<String>,
    exports: Vec<ExportView>,
    /// True while the selection previews this graph's outputs.
    previewing: bool,
    revision: u64,
}

#[derive(Serialize, AstraType)]
#[serde(rename_all = "camelCase")]
pub(crate) struct Edited {
    view: GraphView,
    /// The nodes the edits made.
    made: Vec<u32>,
}

#[derive(Deserialize, AstraType)]
struct OpenRequest {
    path: String,
}

#[derive(Deserialize, AstraType)]
#[serde(rename_all = "camelCase")]
struct EditRequest {
    label: String,
    edits: Vec<Edit>,
    coalesce: Option<String>,
}

#[derive(Clone, Copy, Debug, Deserialize, AstraType)]
pub(crate) enum Template {
    Blank,
    Material,
}

#[derive(Deserialize, AstraType)]
struct CreateRequest {
    name: String,
    folder: Option<String>,
    template: Template,
}

#[derive(Deserialize, AstraType)]
struct ShowRequest {
    node: u32,
}

#[derive(Deserialize, AstraType)]
struct ExportRequest {
    outputs: Vec<String>,
    format: String,
}

/// Image files: written, or being made in the background.
#[derive(Serialize, AstraType)]
#[serde(tag = "kind", rename_all = "camelCase")]
enum Exporting {
    Exported {
        files: Vec<String>,
    },
    Pending {
        #[astra(id = "TaskId")]
        task: TaskId,
    },
}

#[derive(Deserialize, AstraType)]
struct ApplyRequest {
    ids: Vec<InstanceId>,
}

#[derive(Deserialize, AstraType)]
struct PreviewRequest {
    on: bool,
    keep: Option<bool>,
}

#[derive(Serialize, AstraType)]
#[serde(rename_all = "camelCase")]
pub(crate) struct GraphUse {
    /// The graph's content id.
    path: String,
    /// The properties that read it (`Renderable.Surface.ColorMap`).
    properties: Vec<String>,
    parameters: Vec<ParameterView>,
    /// The values this use sets, by parameter (`seed` included).
    values: BTreeMap<String, serde_json::Value>,
}

#[derive(Deserialize, AstraType)]
struct UsesRequest {
    id: InstanceId,
}

#[derive(Deserialize, AstraType)]
struct SetUseRequest {
    id: InstanceId,
    path: String,
    name: String,
    value: serde_json::Value,
}

fn no_graph_open() -> HostFailure {
    HostFailure::new("refused", "no texture graph is open")
}

pub(super) fn read_graph_file(file: &Path) -> Option<Graph> {
    Graph::parse(&asterune_platform::fs::read(file).ok()?).ok()
}

pub(super) fn project_graphs(library: &assets::Library, root: &Path) -> Vec<(AssetPath, Graph)> {
    library
        .assets
        .iter()
        .filter(|found| found.path.kind() == AssetKind::TextureGraph)
        .filter_map(|found| {
            let graph = read_graph_file(&found.path.join(root))?;
            Some((found.path.clone(), graph))
        })
        .collect()
}

fn graph_name(content: &str) -> String {
    AssetPath::parse(content)
        .map(|path| path.stem().to_owned())
        .unwrap_or_default()
}

fn to_json(value: &Value) -> serde_json::Value {
    serde_json::to_value(value).unwrap_or(serde_json::Value::Null)
}

fn parameter_kind(value: &Value) -> &'static str {
    match value {
        Value::Color(_) => "color",
        Value::Bool(_) => "bool",
        Value::Text(text) if text.starts_with(assets::SCHEME) => "image",
        Value::Text(_) | Value::Stops(_) | Value::Parameter { .. } => "text",
        Value::Number(_) => "number",
    }
}

fn parameter_views(graph: &Graph) -> Vec<ParameterView> {
    graph
        .parameters
        .iter()
        .map(|parameter| ParameterView {
            name: parameter.name.clone(),
            kind: parameter_kind(&parameter.default).into(),
            default: to_json(&parameter.default),
            min: parameter.min,
            max: parameter.max,
        })
        .collect()
}

pub(crate) fn catalog() -> Vec<NodeKind> {
    NODES
        .iter()
        .map(|def| NodeKind {
            kind: def.kind.into(),
            category: format!("{:?}", def.category),
            doc: def.doc.into(),
            inputs: def.inputs.iter().map(|name| (*name).to_owned()).collect(),
            values: def
                .values
                .iter()
                .map(|value| {
                    let (kind, min, max, options) = match value.kind {
                        ValueKind::Number { min, max } => {
                            ("number", Some(min), Some(max), Vec::new())
                        }
                        ValueKind::Whole { min, max } => {
                            ("whole", Some(min), Some(max), Vec::new())
                        }
                        ValueKind::Choice { options } => (
                            "choice",
                            None,
                            None,
                            options.iter().map(|option| (*option).to_owned()).collect(),
                        ),
                        ValueKind::Color => ("color", None, None, Vec::new()),
                        ValueKind::Bool => ("bool", None, None, Vec::new()),
                        ValueKind::Text => ("text", None, None, Vec::new()),
                        ValueKind::Code => ("code", None, None, Vec::new()),
                        ValueKind::Stops => ("stops", None, None, Vec::new()),
                        ValueKind::Image => ("image", None, None, Vec::new()),
                    };
                    ValueSpec {
                        name: value.name.into(),
                        kind: kind.into(),
                        min,
                        max,
                        options,
                        default: to_json(&value.default.value()),
                    }
                })
                .collect(),
        })
        .collect()
}

pub(crate) fn template(template: Template) -> Graph {
    let mut graph = Graph::default();
    let edits: serde_json::Value = match template {
        Template::Blank => json!([
            { "op": "add", "kind": "Output", "at": [0, 0] },
        ]),
        Template::Material => json!([
            { "op": "add", "kind": "Noise", "at": [-480, 0], "values": { "scale": 6, "octaves": 5 } },
            { "op": "add", "kind": "Ramp", "at": [-200, -250], "from": 1, "values": { "stops": [
                { "at": 0, "color": [0.18, 0.14, 0.11, 1] },
                { "at": 1, "color": [0.62, 0.55, 0.47, 1] } ] } },
            { "op": "add", "kind": "Output", "at": [80, -250], "from": 2, "values": { "name": "BaseColor" } },
            { "op": "add", "kind": "Normal", "at": [-200, 0], "from": 1 },
            { "op": "add", "kind": "Output", "at": [80, 0], "from": 4, "values": { "name": "Normal", "usage": "Normal" } },
            { "op": "add", "kind": "Levels", "at": [-200, 250], "from": 1, "values": { "outLow": 0.35, "outHigh": 0.85 } },
            { "op": "add", "kind": "Output", "at": [80, 250], "from": 6, "values": { "name": "Roughness", "usage": "Data" } },
            { "op": "expose", "id": 1, "name": "scale", "parameter": "Scale" },
        ]),
    };
    let edits: Vec<Edit> = serde_json::from_value(edits).expect("a template's edits");
    edits::apply(&mut graph, edits).expect("a template applies");
    graph
}

fn query_text(value: &Value) -> Option<String> {
    Some(match value {
        Value::Number(number) => {
            let mut text = format!("{number:.4}");
            while text.contains('.') && (text.ends_with('0') || text.ends_with('.')) {
                text.pop();
            }
            text
        }
        Value::Bool(flag) => if *flag { "1" } else { "0" }.to_owned(),
        Value::Color(color) => {
            let byte = |channel: f32| (channel.clamp(0.0, 1.0) * 255.0).round() as u8;
            let mut text = format!(
                "{:02x}{:02x}{:02x}",
                byte(color[0]),
                byte(color[1]),
                byte(color[2])
            );
            if color[3] < 1.0 {
                text.push_str(&format!("{:02x}", byte(color[3])));
            }
            text
        }
        Value::Text(text) if !text.contains(['&', '=']) => text.clone(),
        _ => return None,
    })
}

pub(crate) fn with_parameter(reference: &str, name: &str, value: Option<&str>) -> String {
    let (base, picked) = assets::split_output(reference.trim());
    let (output, query) = picked.split_once('?').unwrap_or((picked, ""));
    let mut pairs: Vec<(String, String)> = query
        .split('&')
        .filter(|pair| !pair.is_empty())
        .map(|pair| {
            let (key, text) = pair.split_once('=').unwrap_or((pair, ""));
            (key.to_owned(), text.to_owned())
        })
        .filter(|(key, _)| key != name)
        .collect();
    if let Some(value) = value {
        pairs.push((name.to_owned(), value.to_owned()));
        pairs.sort();
    }
    let query: Vec<String> = pairs
        .into_iter()
        .map(|(key, text)| format!("{key}={text}"))
        .collect();
    if query.is_empty() {
        format!("{base}{output}")
    } else {
        format!("{base}{output}?{}", query.join("&"))
    }
}

fn read_graph(content: &str) -> Option<Graph> {
    let (path, located) = assets::locate_content(content).ok()?;
    if path.kind() != AssetKind::TextureGraph {
        return None;
    }
    Graph::parse(&located.read(AssetKind::TextureGraph.max_bytes()).ok()?).ok()
}

pub(super) fn uses_of(document: &StudioDocument, id: InstanceId) -> Vec<GraphUse> {
    let mut found: Vec<GraphUse> = Vec::new();
    for (property, reference) in
        asterune_studio_services::library::references_of(document.arena(), id)
    {
        let (base, _) = assets::split_output(&reference);
        let Ok(path) = AssetPath::parse(base) else {
            continue;
        };
        if path.kind() != AssetKind::TextureGraph {
            continue;
        }
        let content = path.content_id();
        if let Some(existing) = found.iter_mut().find(|each| each.path == content) {
            existing.properties.push(property);
            continue;
        }
        let Some(graph) = read_graph(&content) else {
            continue;
        };
        let (_, picked) = assets::split_output(&reference);
        let query = picked.split_once('?').map_or("", |(_, query)| query);
        let (overrides, _) = asterune_texture_graph::parse_overrides(&graph, query);
        found.push(GraphUse {
            path: content,
            properties: vec![property],
            parameters: parameter_views(&graph),
            values: overrides
                .iter()
                .map(|(name, value)| (name.clone(), to_json(value)))
                .collect(),
        });
    }
    found
}

pub(super) fn property_groups(document: &StudioDocument, id: InstanceId) -> Vec<serde_json::Value> {
    uses_of(document, id)
        .into_iter()
        .map(|each| {
            let name = AssetPath::parse(&each.path)
                .map(|path| path.stem().to_owned())
                .unwrap_or_else(|_| each.path.clone());
            let mut rows = vec![json!({
                "name": format!("{PREFIX}{}|seed", each.path),
                "label": "Seed",
                "kind": "number",
                "min": 0,
                "step": 1,
                "value": each.values.get("seed").and_then(serde_json::Value::as_f64).unwrap_or(0.0),
                "doc": "Overrides the graph's seed for this instance.",
            })];
            for parameter in &each.parameters {
                let value = each
                    .values
                    .get(&parameter.name)
                    .unwrap_or(&parameter.default);
                let mut row = json!({
                    "name": format!("{PREFIX}{}|{}", each.path, parameter.name),
                    "label": parameter.name,
                    "kind": match parameter.kind.as_str() {
                        "color" => "color",
                        "bool" => "bool",
                        "number" => "number",
                        _ => "text",
                    },
                    "value": match parameter.kind.as_str() {
                        "color" => json!(value.as_array().map(|channels| channels.iter().take(3)
                            .map(|c| (c.as_f64().unwrap_or(0.0).clamp(0.0, 1.0) * 255.0).round())
                            .collect::<Vec<_>>()).unwrap_or_default()),
                        _ => value.clone(),
                    },
                });
                if let Some(min) = parameter.min {
                    row["min"] = json!(min);
                }
                if let Some(max) = parameter.max {
                    row["max"] = json!(max);
                }
                rows.push(row);
            }
            json!({
                "name": format!("Texture Graph: {name}"),
                "label": format!("Texture graph · {name}"),
                "properties": rows,
                "collapsed": false,
            })
        })
        .collect()
}

fn parameter_value(
    graph: &Graph,
    name: &str,
    wire: &serde_json::Value,
) -> Result<Option<Value>, String> {
    if wire.is_null() {
        return Ok(None);
    }
    if name == "seed" {
        return wire
            .as_f64()
            .map(|seed| Some(Value::Number(seed.round().max(0.0))))
            .ok_or_else(|| "Seed must be a number".to_owned());
    }
    let parameter = graph
        .parameters
        .iter()
        .find(|p| p.name == name)
        .ok_or_else(|| format!("Graph parameter {name} not found"))?;
    let refused = || format!("Invalid value {wire} for {name}");
    Ok(Some(match parameter.default {
        Value::Color(default) => {
            let channels: Vec<f64> = wire
                .as_array()
                .ok_or_else(refused)?
                .iter()
                .filter_map(serde_json::Value::as_f64)
                .collect();
            let scale = if channels.iter().any(|c| *c > 1.0) {
                255.0
            } else {
                1.0
            };
            match channels.as_slice() {
                [r, g, b] => Value::Color([
                    (r / scale) as f32,
                    (g / scale) as f32,
                    (b / scale) as f32,
                    default[3],
                ]),
                [r, g, b, a] => Value::Color([
                    (r / scale) as f32,
                    (g / scale) as f32,
                    (b / scale) as f32,
                    (a / scale) as f32,
                ]),
                _ => return Err(refused()),
            }
        }
        Value::Bool(_) => Value::Bool(wire.as_bool().ok_or_else(refused)?),
        Value::Number(_) => {
            let number = wire.as_f64().ok_or_else(refused)?;
            Value::Number(number.clamp(
                parameter.min.unwrap_or(f64::MIN),
                parameter.max.unwrap_or(f64::MAX),
            ))
        }
        _ => Value::Text(wire.as_str().ok_or_else(refused)?.to_owned()),
    }))
}

pub(super) fn set_use(
    document: &mut StudioDocument,
    id: InstanceId,
    path: &str,
    name: &str,
    wire: &serde_json::Value,
) -> anyhow::Result<()> {
    let graph = read_graph(path).ok_or_else(|| anyhow::anyhow!("{path} is not a texture graph"))?;
    let value = parameter_value(&graph, name, wire).map_err(anyhow::Error::msg)?;
    let text = match &value {
        Some(value) => Some(
            query_text(value)
                .ok_or_else(|| anyhow::anyhow!("Cannot override {name} on individual instances"))?,
        ),
        None => None,
    };
    let changes: Vec<(InstanceId, String, String)> =
        asterune_studio_services::library::references_of(document.arena(), id)
            .into_iter()
            .filter(|(_, reference)| assets::names_entry(reference, path))
            .map(|(property, reference)| {
                (
                    id,
                    property,
                    with_parameter(&reference, name, text.as_deref()),
                )
            })
            .collect();
    if changes.is_empty() {
        anyhow::bail!("This instance does not use {path}");
    }
    asterune_studio_services::library::write_references(document, &format!("Set {name}"), changes)
}

fn thumb_size(graph: &Graph) -> (u32, u32) {
    let scale = THUMB as f32 / graph.width.max(graph.height) as f32;
    (
        ((graph.width as f32 * scale).round() as u32).max(1),
        ((graph.height as f32 * scale).round() as u32).max(1),
    )
}

struct Exports {
    stem: String,
    graph: Graph,
    wanted: Vec<(String, String)>,
    assets_root: PathBuf,
    project_root: PathBuf,
    evaluator: Evaluator,
}

struct MadeExports {
    files: Vec<(PathBuf, Vec<u8>)>,
    exports: Vec<asterune_texture_graph::Export>,
}

impl Exports {
    fn make(&mut self) -> Result<Option<MadeExports>, HostFailure> {
        let hash = self.graph.content_hash();
        let mut made = MadeExports {
            files: Vec::new(),
            exports: Vec::new(),
        };
        for (output, format) in &self.wanted {
            let node = self.graph.output_node(output).ok_or_else(|| {
                HostFailure::new("missing", format!("Graph output {output} not found"))
            })?;
            let (picture, _) = match asterune_texture_graph::evaluate_output(
                &self.graph,
                output,
                &mut self.evaluator,
                &env(),
            ) {
                Ok(done) => done,
                Err(Unmade::Later) => return Ok(None),
                Err(Unmade::Failed(error)) => return Err(HostFailure::new("refused", error)),
            };
            let usage = match node.values.get("usage") {
                Some(Value::Text(usage)) => usage.clone(),
                _ => "Color".to_owned(),
            };
            let format = match format.as_str() {
                "Auto" => ExportFormat::compressed_for(&usage, &picture),
                name => ExportFormat::named(name).ok_or_else(|| {
                    HostFailure::new("malformed", format!("{name} is not an export format"))
                })?,
            };
            let bytes = asterune_texture_graph::export(&picture, format)
                .map_err(|error| HostFailure::new("refused", error))?;
            let stem = &self.stem;
            let file_name = format!("{stem}_{output}.{}", format.extension());
            let (target, shown) = if format == ExportFormat::Exr {
                (
                    self.project_root.join("exports").join(&file_name),
                    format!("exports/{file_name}"),
                )
            } else {
                let folder = format!("{}/{stem}", AssetKind::Image.directory());
                (
                    self.assets_root.join(&folder).join(&file_name),
                    format!("{}{folder}/{file_name}", assets::SCHEME),
                )
            };
            made.files.push((target, bytes));
            made.exports.push(asterune_texture_graph::Export {
                output: output.clone(),
                format: format!("{format:?}"),
                file: shown,
                made_from: hash,
            });
        }
        Ok(Some(made))
    }
}

fn env() -> Env<'static> {
    Env {
        load: &asterune_texture_graph::load_project_image,
        shader: asterune_texture_graph::shader_runner(),
    }
}

pub(super) fn view_picture(picture: &Picture) -> super::image_view::Picture {
    let texels: Vec<[f32; 4]> = picture
        .texels
        .iter()
        .map(|texel| texel.to_array())
        .collect();
    let hdr = texels
        .iter()
        .any(|texel| texel[..3].iter().any(|value| *value > 1.0));
    super::image_view::Picture {
        width: picture.width,
        height: picture.height,
        hdr,
        texels,
    }
}

impl StudioHost {
    pub(crate) fn open_texture_graph(&self, content: &str) -> Result<GraphView, HostFailure> {
        let path = AssetPath::parse(content)
            .map_err(|error| HostFailure::new("missing", error.to_string()))?;
        if path.kind() != AssetKind::TextureGraph {
            return Err(HostFailure::new(
                "refused",
                format!("{} is not a texture graph", path.name()),
            ));
        }
        let file = path.join(&self.assets_root());
        let bytes = asterune_platform::fs::read(&file)
            .map_err(|error| HostFailure::new("missing", format!("{}: {error}", path.name())))?;
        let graph = Graph::parse(&bytes)
            .map_err(|error| HostFailure::new("unreadable", format!("{}: {error}", path.name())))?;
        let same = self
            .texgraphs
            .open
            .borrow()
            .as_ref()
            .is_some_and(|open| open.content == path.content_id());
        if !same {
            self.end_graph_preview(false);
            self.retire_thumbs();
        }
        *self.texgraphs.open.borrow_mut() = Some(Opened {
            content: path.content_id(),
            file,
            graph,
        });
        self.refresh_graph();
        Ok(self.graph_view())
    }

    fn retire_thumbs(&self) {
        for (_, (_, id)) in std::mem::take(&mut *self.texgraphs.thumbs.borrow_mut()) {
            asterune_engine::retire_generated_image(&id);
        }
    }

    fn close_texture_graph(&self) {
        self.end_graph_preview(false);
        self.retire_thumbs();
        *self.texgraphs.open.borrow_mut() = None;
        self.bump_graph_revision();
    }

    fn bump_graph_revision(&self) {
        self.texgraphs
            .revision
            .set(self.texgraphs.revision.get() + 1);
    }

    fn refresh_graph(&self) {
        let open = self.texgraphs.open.borrow();
        let Some(open) = open.as_ref() else {
            return;
        };
        self.texgraphs.made_at.set(library_moment());
        let made = assets::made_count();
        let mut done = self.texgraphs.evaluator.borrow_mut().evaluate(
            &open.graph,
            &[],
            thumb_size(&open.graph),
            &Default::default(),
            &env(),
        );
        let mut thumbs = self.texgraphs.thumbs.borrow_mut();
        thumbs.retain(|id, (_, content)| {
            let kept = done.pictures.contains_key(id) || done.waiting.contains(id);
            if !kept {
                asterune_engine::retire_generated_image(content);
            }
            kept
        });
        for (id, picture) in &done.pictures {
            let made_from = std::sync::Arc::as_ptr(picture) as usize;
            if thumbs.get(id).is_some_and(|(from, _)| *from == made_from) {
                continue;
            }
            let serial = self.texgraphs.serial.get() + 1;
            self.texgraphs.serial.set(serial);
            let content = format!(
                "{}texgraph/{id}/{serial}",
                asterune_engine::GENERATED_SCHEME
            );
            asterune_engine::publish_generated_image(
                &content,
                picture.width,
                picture.height,
                picture.to_rgba8(),
            );
            if let Some((_, old)) = thumbs.insert(*id, (made_from, content)) {
                asterune_engine::retire_generated_image(&old);
            }
        }
        let mut issues = self.texgraphs.issues.borrow_mut();
        issues.retain(|(id, _)| done.waiting.contains(id));
        issues.append(&mut done.issues);
        self.texgraphs
            .thumbs_later
            .set((!done.waiting.is_empty()).then_some(made));
        drop((thumbs, issues));
        self.bump_graph_revision();
    }

    fn graph_view_or_failure(&self) -> Result<GraphView, HostFailure> {
        if self.texgraphs.open.borrow().is_none() {
            return Err(no_graph_open());
        }
        Ok(self.graph_view())
    }

    fn graph_view(&self) -> GraphView {
        let open = self.texgraphs.open.borrow();
        let open = open.as_ref().expect("an open graph");
        let graph = &open.graph;
        let thumbs = self.texgraphs.thumbs.borrow();
        let issues = self.texgraphs.issues.borrow();
        let hash = graph.content_hash();
        let previewing = self
            .project
            .borrow()
            .document()
            .preview()
            .is_some_and(|preview| preview.owner == PREVIEW_OWNER);
        GraphView {
            path: open.content.clone(),
            name: graph_name(&open.content),
            width: graph.width,
            height: graph.height,
            seed: graph.seed,
            parameters: parameter_views(graph),
            nodes: graph
                .nodes
                .iter()
                .map(|node| NodeView {
                    id: node.id,
                    kind: node.kind.clone(),
                    at: node.position,
                    values: node
                        .values
                        .iter()
                        .map(|(name, value)| (name.clone(), to_json(value)))
                        .collect(),
                    inputs: node.inputs.clone(),
                    thumbnail: thumbs.get(&node.id).map(|(_, content)| content.clone()),
                    issue: issues
                        .iter()
                        .find(|(id, _)| *id == node.id)
                        .map(|(_, text)| text.clone()),
                    output: (node.kind == "Output")
                        .then(|| asterune_texture_graph::output_name(node)),
                })
                .collect(),
            outputs: graph.outputs(),
            exports: graph
                .exports
                .iter()
                .map(|export| ExportView {
                    output: export.output.clone(),
                    format: export.format.clone(),
                    file: export.file.clone(),
                    stale: export.made_from != hash,
                })
                .collect(),
            previewing,
            revision: self.texgraphs.revision.get(),
        }
    }

    fn record_files(&self, label: &str, coalesce: Option<&str>, step: FileStep) {
        if step.files.iter().all(|(_, before, after)| before == after) {
            return;
        }
        let previewing = self.suspend_graph_preview();
        let mut project = self.project.borrow_mut();
        let document = project.document_mut();
        let continued = match (coalesce, &*self.texgraphs.coalescing.borrow()) {
            (Some(key), Some((held, token)))
                if key == held && document.last_external() == Some(*token) =>
            {
                Some(*token)
            }
            _ => None,
        };
        let history = &self.texgraphs.history;
        let unfolded = match continued {
            Some(token) => history.fold(token, step).err(),
            None => Some(step),
        };
        if let Some(step) = unfolded {
            let token = history.record(document, label, step);
            *self.texgraphs.coalescing.borrow_mut() = coalesce.map(|key| (key.to_owned(), token));
        }
        drop(project);
        if previewing {
            self.begin_graph_preview();
        }
    }

    fn reload_pictures(&self, files: &[PathBuf], dragging: bool) {
        let root = self.assets_root();
        self.texgraphs
            .reload_files
            .borrow_mut()
            .extend(files.iter().filter_map(|file| content_of(&root, file)));
        let mut known = self.texgraphs.reads.borrow_mut();
        for file in files {
            known.remove(file);
        }
        drop(known);
        let now = Instant::now();
        let ready = self
            .texgraphs
            .reloaded
            .get()
            .is_none_or(|last| now.duration_since(last) >= RELOAD_EVERY);
        if !dragging || ready {
            let changed = std::mem::take(&mut *self.texgraphs.reload_files.borrow_mut());
            assets::touch_assets(with_readers(
                &root,
                changed,
                &mut self.texgraphs.reads.borrow_mut(),
            ));
            self.texgraphs.reloaded.set(Some(now));
            self.texgraphs.reload_due.set(None);
        } else {
            self.texgraphs.reload_due.set(Some(now + RELOAD_EVERY));
        }
    }

    pub(super) fn pump_texture_graphs(&self) {
        if let Some(due) = self.texgraphs.reload_due.get()
            && Instant::now() >= due
        {
            self.reload_pictures(&[], false);
        }
        let made = assets::made_count();
        let later = self.texgraphs.thumbs_later.get();
        if self.texgraphs.open.borrow().is_some()
            && (self.texgraphs.made_at.get() != library_moment()
                || later.is_some_and(|seen| seen != made))
        {
            self.refresh_graph();
        }
        let due: Vec<Showing> = self
            .texgraphs
            .showing
            .borrow_mut()
            .extract_if(.., |showing| showing.seen != made)
            .collect();
        for showing in due {
            self.show_picture(showing);
        }
    }

    fn edit_texture_graph(&self, request: EditRequest) -> Result<Edited, HostFailure> {
        let (file, before, mut graph) = {
            let open = self.texgraphs.open.borrow();
            let open = open.as_ref().ok_or_else(no_graph_open)?;
            (open.file.clone(), open.graph.to_json(), open.graph.clone())
        };
        let made = edits::apply(&mut graph, request.edits)
            .map_err(|error| HostFailure::new("refused", error))?;
        let after = graph.to_json();
        if after == before {
            return Ok(Edited {
                view: self.graph_view(),
                made,
            });
        }
        write_file(&file, after.as_bytes()).map_err(|error| HostFailure::new("refused", error))?;
        if let Some(open) = self.texgraphs.open.borrow_mut().as_mut() {
            open.graph = graph;
        }
        self.record_files(
            &request.label,
            request.coalesce.as_deref(),
            FileStep {
                files: vec![(
                    file.clone(),
                    Some(before.into_bytes()),
                    Some(after.into_bytes()),
                )],
            },
        );
        self.reload_pictures(&[file], request.coalesce.is_some());
        self.refresh_graph();
        Ok(Edited {
            view: self.graph_view(),
            made,
        })
    }

    pub(super) fn texture_graph_history_moved(&self, token: u64, undone: bool) -> bool {
        let Some(step) =
            self.put_files_back(&self.texgraphs.history, token, undone, "Texture Graph")
        else {
            return false;
        };
        *self.texgraphs.coalescing.borrow_mut() = None;
        let reopen = self.texgraphs.open.borrow().as_ref().and_then(|open| {
            step.files
                .iter()
                .any(|(path, _, _)| *path == open.file)
                .then(|| open.content.clone())
        });
        if let Some(content) = reopen
            && self.open_texture_graph(&content).is_err()
        {
            self.close_texture_graph();
        }
        let files: Vec<PathBuf> = step.files.iter().map(|(path, _, _)| path.clone()).collect();
        self.reload_pictures(&files, false);
        self.assets_changed(Some(AssetKind::TextureGraph));
        true
    }

    fn create_texture_graph(&self, request: CreateRequest) -> Result<GraphView, HostFailure> {
        let stem: String = request
            .name
            .trim()
            .chars()
            .filter(|c| c.is_alphanumeric() || matches!(c, ' ' | '-' | '_'))
            .collect();
        let stem = if stem.trim().is_empty() {
            "Texture Graph".to_owned()
        } else {
            stem.trim().to_owned()
        };
        let folder = request
            .folder
            .unwrap_or_else(|| AssetKind::TextureGraph.directory().to_owned());
        let root = self.assets_root();
        let mut name = format!("{stem}.texgraph");
        let mut count = 2;
        while asterune_platform::fs::exists(root.join(&folder).join(&name)) {
            name = format!("{stem} {count}.texgraph");
            count += 1;
        }
        let content = format!("{}{}/{}", assets::SCHEME, folder.trim_matches('/'), name);
        let path = AssetPath::parse(&content)
            .map_err(|error| HostFailure::new("refused", error.to_string()))?;
        let file = path.join(&root);
        let text = template(request.template).to_json();
        write_file(&file, text.as_bytes()).map_err(|error| HostFailure::new("refused", error))?;
        self.record_files(
            &format!("New texture graph {stem}"),
            None,
            FileStep {
                files: vec![(file, None, Some(text.into_bytes()))],
            },
        );
        self.assets_changed(Some(AssetKind::TextureGraph));
        self.open_texture_graph(&path.content_id())
    }

    fn show_graph_node(&self, node: u32) -> Result<String, HostFailure> {
        let open = self.texgraphs.open.borrow();
        let open = open.as_ref().ok_or_else(no_graph_open)?;
        let found = open
            .graph
            .node(node)
            .ok_or_else(|| HostFailure::new("missing", format!("Node {node} not found")))?;
        let limit = 2048.0 / open.graph.width.max(open.graph.height) as f32;
        let scale = limit.min(1.0);
        let size = (
            ((open.graph.width as f32 * scale) as u32).max(1),
            ((open.graph.height as f32 * scale) as u32).max(1),
        );
        let name = graph_name(&open.content);
        let label = match &found.kind[..] {
            "Output" => format!("{name} · {}", asterune_texture_graph::output_name(found)),
            kind => format!("{name} · {kind} {node}"),
        };
        let key = format!("texgraph/{node}");
        let mut showing = self.texgraphs.showing.borrow_mut();
        showing.retain(|before| before.key != key);
        drop(showing);
        Ok(self.show_picture(Showing {
            graph: open.graph.clone(),
            node,
            size,
            key,
            label,
            evaluator: Evaluator::new(),
            seen: 0,
        }))
    }

    fn show_picture(&self, mut showing: Showing) -> String {
        showing.seen = assets::made_count();
        let done = showing.evaluator.evaluate(
            &showing.graph,
            &[showing.node],
            showing.size,
            &Default::default(),
            &env(),
        );
        if let Some(picture) = done.pictures.get(&showing.node) {
            return self.publish_image(&showing.key, &showing.label, view_picture(picture));
        }
        let source = self.announce_image(&showing.key, &showing.label);
        self.texgraphs.showing.borrow_mut().push(showing);
        source
    }

    fn export_texture_graph(
        &self,
        request: ExportRequest,
    ) -> Result<Begun<Vec<String>>, HostFailure> {
        let (content, file, graph) = {
            let open = self.texgraphs.open.borrow();
            let open = open.as_ref().ok_or_else(no_graph_open)?;
            (open.content.clone(), open.file.clone(), open.graph.clone())
        };
        let outputs: Vec<String> = if request.outputs.is_empty() {
            graph.outputs()
        } else {
            request.outputs.clone()
        };
        if outputs.is_empty() {
            return Err(HostFailure::new(
                "refused",
                "Add an output to the texture graph before exporting",
            ));
        }
        let wanted = outputs
            .into_iter()
            .map(|output| (output, request.format.clone()))
            .collect();
        self.write_exports(&content, file, graph, wanted)
    }

    pub(super) fn stale_exports(&self) -> Vec<(String, String)> {
        let mut stale = Vec::new();
        let root = self.assets_root();
        for (path, graph) in project_graphs(&self.disk_looks.assets(&root), &root) {
            let hash = graph.content_hash();
            for export in graph
                .exports
                .iter()
                .filter(|export| export.made_from != hash)
            {
                stale.push((path.content_id(), export.file.clone()));
            }
        }
        stale
    }

    pub(super) fn export_again(&self, content: &str) -> Result<Begun<Vec<String>>, HostFailure> {
        let path = AssetPath::parse(content)
            .map_err(|error| HostFailure::new("malformed", error.to_string()))?;
        let file = path.join(&self.assets_root());
        let graph = read_graph_file(&file).ok_or_else(|| {
            HostFailure::new("missing", format!("{content} is not a texture graph"))
        })?;
        let hash = graph.content_hash();
        let wanted: Vec<(String, String)> = graph
            .exports
            .iter()
            .filter(|export| export.made_from != hash)
            .map(|export| (export.output.clone(), export.format.clone()))
            .collect();
        if wanted.is_empty() {
            return Ok(Begun::Done(Vec::new()));
        }
        self.write_exports(content, file, graph, wanted)
    }

    fn write_exports(
        &self,
        content: &str,
        file: PathBuf,
        graph: Graph,
        wanted: Vec<(String, String)>,
    ) -> Result<Begun<Vec<String>>, HostFailure> {
        let mut exports = Exports {
            stem: graph_name(content),
            graph,
            wanted,
            assets_root: self.assets_root(),
            project_root: self.project.borrow().root().to_path_buf(),
            evaluator: Evaluator::new(),
        };
        if let Some(made) = exports.make()? {
            return self.finish_exports(content, &file, made).map(Begun::Done);
        }
        let failed = |failure: HostFailure| TaskError::failed(failure.message);
        let title = tr!("tasks.titles.exporting_name", name = exports.stem.as_str());
        let content = content.to_owned();
        let task = self.run_document_task_waiting(
            self.task("texgraph.export", title).icon("export").writes(),
            move |_: &StudioHost| {
                Ok(move |_: TaskContext| async move {
                    loop {
                        let seen = assets::made_count();
                        if let Some(made) = exports.make().map_err(failed)? {
                            return Ok(made);
                        }
                        assets::made_after(seen).await;
                    }
                })
            },
            move |host: &StudioHost, made: MadeExports| {
                let written = host.finish_exports(&content, &file, made).map_err(failed)?;
                Ok(Commit::said(tr!(
                    "texgraph.messages.exported_count",
                    count = written.len()
                )))
            },
        );
        Ok(Begun::Pending(task))
    }

    fn finish_exports(
        &self,
        content: &str,
        file: &Path,
        made: MadeExports,
    ) -> Result<Vec<String>, HostFailure> {
        let mut next = read_graph_file(file).ok_or_else(|| {
            HostFailure::new("missing", format!("{content} is not a texture graph"))
        })?;
        let mut files = made.files;
        let mut written = Vec::new();
        for export in made.exports {
            written.push(export.file.clone());
            next.exports
                .retain(|old| !(old.output == export.output && old.format == export.format));
            next.exports.push(export);
        }
        files.push((file.to_path_buf(), next.to_json().into_bytes()));
        let mut step = FileStep { files: Vec::new() };
        let mut refused = None;
        for (target, bytes) in files {
            let before = asterune_platform::fs::read(&target).ok();
            if let Err(error) = write_file(&target, &bytes) {
                refused = Some(HostFailure::new("refused", error));
                break;
            }
            step.files.push((target, before, Some(bytes)));
        }
        if refused.is_none()
            && let Some(open) = self.texgraphs.open.borrow_mut().as_mut()
            && open.content == content
        {
            open.graph = next;
        }
        let files: Vec<PathBuf> = step.files.iter().map(|(path, _, _)| path.clone()).collect();
        self.record_files(&format!("Export {}", graph_name(content)), None, step);
        self.reload_pictures(&files, false);
        self.assets_changed(Some(AssetKind::Image));
        self.bump_graph_revision();
        match refused {
            Some(failure) => Err(failure),
            None => Ok(written),
        }
    }

    fn apply_texture_graph(&self, ids: Vec<InstanceId>) -> Result<Vec<InstanceId>, HostFailure> {
        let content = self
            .texgraphs
            .open
            .borrow()
            .as_ref()
            .map(|open| open.content.clone())
            .ok_or_else(no_graph_open)?;
        self.end_graph_preview(false);
        let path = AssetPath::parse(&content)
            .map_err(|error| HostFailure::new("refused", error.to_string()))?;
        let root = self.assets_root();
        let mut project = self.project.borrow_mut();
        let document = project.document_mut();
        let targets: Vec<InstanceId> = if ids.is_empty() {
            document.selection().collect()
        } else {
            ids
        };
        let applied = document
            .use_asset(&root, &path, &targets)
            .map_err(|error| HostFailure::new("refused", format!("{error:#}")))?;
        drop(project);
        self.announce_document();
        Ok(applied.changed.into_iter().chain(applied.created).collect())
    }

    fn begin_graph_preview(&self) -> bool {
        let Some(content) = self
            .texgraphs
            .open
            .borrow()
            .as_ref()
            .map(|open| open.content.clone())
        else {
            return false;
        };
        let Ok(path) = AssetPath::parse(&content) else {
            return false;
        };
        let root = self.assets_root();
        let mut project = self.project.borrow_mut();
        let document = project.document_mut();
        let targets: Vec<InstanceId> = document.selection().collect();
        if targets.is_empty()
            || document
                .preview_begin("Preview texture graph", PREVIEW_OWNER)
                .is_err()
        {
            return false;
        }
        let shown =
            document.preview_apply(true, |document| document.use_asset(&root, &path, &targets));
        if shown.is_err() {
            let _ = document.preview_cancel();
            return false;
        }
        drop(project);
        self.announce_document();
        true
    }

    fn end_graph_preview(&self, keep: bool) -> bool {
        let mut project = self.project.borrow_mut();
        let document = project.document_mut();
        if !document
            .preview()
            .is_some_and(|preview| preview.owner == PREVIEW_OWNER)
        {
            return false;
        }
        let _ = if keep {
            document.preview_commit()
        } else {
            document.preview_cancel()
        };
        drop(project);
        self.announce_document();
        true
    }

    fn suspend_graph_preview(&self) -> bool {
        let mut project = self.project.borrow_mut();
        let document = project.document_mut();
        if document
            .preview()
            .is_some_and(|preview| preview.owner == PREVIEW_OWNER)
        {
            let _ = document.preview_cancel();
            return true;
        }
        false
    }

    fn preview_texture_graph(&self, request: PreviewRequest) -> bool {
        if request.on {
            self.end_graph_preview(false);
            let shown = self.begin_graph_preview();
            self.bump_graph_revision();
            shown
        } else {
            self.end_graph_preview(request.keep.unwrap_or(false));
            self.bump_graph_revision();
            false
        }
    }

    pub(super) fn set_graph_use(
        &self,
        id: InstanceId,
        path: &str,
        name: &str,
        value: &serde_json::Value,
    ) -> Result<(), HostFailure> {
        let mut project = self.project.borrow_mut();
        set_use(project.document_mut(), id, path, name, value)
            .map_err(|error| HostFailure::new("refused", format!("{error:#}")))?;
        drop(project);
        self.announce_document();
        Ok(())
    }

    pub(super) fn agent_texture_graph(
        &self,
        args: &serde_json::Value,
    ) -> anyhow::Result<serde_json::Value> {
        use asterune_game_core::Payload;
        let failed = |error: HostFailure| anyhow::anyhow!("{}", error.message);
        let action = args.text("action").unwrap_or("view");
        if let Some(path) = args.text("path")
            && action != "create"
            && action != "nodes"
        {
            let open = self
                .texgraphs
                .open
                .borrow()
                .as_ref()
                .map(|open| open.content.clone());
            let wanted = AssetPath::parse(path)
                .map(|path| path.content_id())
                .unwrap_or_else(|_| path.to_owned());
            if open.as_deref() != Some(wanted.as_str()) {
                self.open_texture_graph(&wanted).map_err(failed)?;
            }
        }
        let view = |host: &Self| -> anyhow::Result<serde_json::Value> {
            Ok(serde_json::to_value(
                host.graph_view_or_failure().map_err(failed)?,
            )?)
        };
        Ok(match action {
            "nodes" => serde_json::to_value(catalog())?,
            "view" => view(self)?,
            "create" => {
                let template = match args.text("template") {
                    Some("Blank") => Template::Blank,
                    _ => Template::Material,
                };
                let made = self
                    .create_texture_graph(CreateRequest {
                        name: args.text("name").unwrap_or("Texture Graph").to_owned(),
                        folder: args.text("folder").map(str::to_owned),
                        template,
                    })
                    .map_err(failed)?;
                serde_json::to_value(made)?
            }
            "edit" => {
                let edits: Vec<Edit> =
                    serde_json::from_value(args.get("edits").cloned().unwrap_or_default())
                        .map_err(|error| anyhow::anyhow!("edits: {error}"))?;
                let edited = self
                    .edit_texture_graph(EditRequest {
                        label: args
                            .text("label")
                            .unwrap_or("Edit texture graph")
                            .to_owned(),
                        edits,
                        coalesce: None,
                    })
                    .map_err(failed)?;
                serde_json::to_value(edited)?
            }
            "export" => {
                let outputs = args
                    .get("outputs")
                    .and_then(serde_json::Value::as_array)
                    .map(|items| {
                        items
                            .iter()
                            .filter_map(|item| item.as_str().map(str::to_owned))
                            .collect()
                    })
                    .unwrap_or_default();
                let written = self
                    .export_texture_graph(ExportRequest {
                        outputs,
                        format: args.text("format").unwrap_or("Png").to_owned(),
                    })
                    .map_err(failed)?;
                match written {
                    Begun::Done(written) => json!({ "written": written }),
                    Begun::Pending(task) => json!({ "task": task }),
                }
            }
            "apply" => {
                let changed = self.apply_texture_graph(args.ids("ids")).map_err(failed)?;
                json!({ "changed": changed })
            }
            "show" => {
                let node = args
                    .uint("node")
                    .ok_or_else(|| anyhow::anyhow!("show requires a node ID"))?
                    as u32;
                json!({ "source": self.show_graph_node(node).map_err(failed)? })
            }
            "uses" => {
                let id = args
                    .uint("id")
                    .ok_or_else(|| anyhow::anyhow!("uses requires an instance ID"))?;
                serde_json::to_value(uses_of(self.project.borrow().document(), id))?
            }
            "setUse" => {
                let id = args
                    .uint("id")
                    .ok_or_else(|| anyhow::anyhow!("setUse requires an instance ID"))?;
                let path = args
                    .text("path")
                    .ok_or_else(|| anyhow::anyhow!("setUse requires a texture graph path"))?;
                let name = args
                    .text("name")
                    .ok_or_else(|| anyhow::anyhow!("setUse requires a parameter name"))?;
                let value = args.get("value").cloned().unwrap_or_default();
                self.set_graph_use(id, path, name, &value).map_err(failed)?;
                json!({ "ok": true })
            }
            other => anyhow::bail!("texture_graph has no action {other}"),
        })
    }
}

pub(crate) static TEXTURE_GRAPH: Domain<StudioHost, HostFailure> = Domain {
    name: "TextureGraph",
    doc: "Edits texture graphs with undo, previews outputs and exports textures.",
    source: "crates/studio/src/host/texture_graph.rs",
    codes: &["malformed", "missing", "unreadable", "refused"],
    operations: &[
        operation!("texgraph.catalog" => "catalog", "Every kind of node: its inputs and values.", () => Vec<NodeKind>,
            |_: &StudioHost, (): ()| Ok::<_, HostFailure>(catalog()), HostFailure::malformed),
        operation!("texgraph.open" => "open", "Opens a graph (its content id) in the panel.", OpenRequest => GraphView,
            |host: &StudioHost, request: OpenRequest| host.open_texture_graph(&request.path), HostFailure::malformed),
        operation!("texgraph.view" => "view", "The open graph, or nothing.", () => Option<GraphView>,
            |host: &StudioHost, (): ()| Ok::<_, HostFailure>(host.graph_view_or_failure().ok()), HostFailure::malformed),
        operation!("texgraph.revision" => "revision", "Moves on whenever the open graph or its pictures change.", () => u64,
            |host: &StudioHost, (): ()| Ok::<_, HostFailure>(host.texgraphs.revision.get()), HostFailure::malformed),
        operation!("texgraph.close" => "close", "Closes the open graph.", () => Nothing,
            |host: &StudioHost, (): ()| { host.close_texture_graph(); Ok::<_, HostFailure>(Nothing) }, HostFailure::malformed),
        operation!("texgraph.edit" => "edit", "Changes the open graph: one undo step (one per drag with `coalesce`).", EditRequest => Edited,
            |host: &StudioHost, request: EditRequest| host.edit_texture_graph(request), HostFailure::malformed),
        operation!("texgraph.create" => "create", "Creates and opens a graph asset from a template in one undo step.", CreateRequest => GraphView,
            |host: &StudioHost, request: CreateRequest| host.create_texture_graph(request), HostFailure::malformed),
        operation!("texgraph.show" => "show", "A node's picture in the 2D view's sources: its source.", ShowRequest => String,
            |host: &StudioHost, request: ShowRequest| host.show_graph_node(request.node), HostFailure::malformed),
        operation!("texgraph.export" => "export", "Writes outputs to image files (one undo step): what was written, or the task that will.", ExportRequest => Exporting,
            |host: &StudioHost, request: ExportRequest| host.export_texture_graph(request).map(|begun| match begun {
                Begun::Done(files) => Exporting::Exported { files },
                Begun::Pending(task) => Exporting::Pending { task },
            }), HostFailure::malformed),
        operation!("texgraph.apply" => "apply", "Puts the graph's outputs on Objects' surface maps (one undo step).", ApplyRequest => Vec<InstanceId>,
            |host: &StudioHost, request: ApplyRequest| host.apply_texture_graph(request.ids), HostFailure::malformed),
        operation!("texgraph.preview" => "preview", "Shows the graph on the selection out of history, or ends that.", PreviewRequest => bool,
            |host: &StudioHost, request: PreviewRequest| Ok::<_, HostFailure>(host.preview_texture_graph(request)), HostFailure::malformed),
        operation!("texgraph.uses" => "uses", "The graphs an instance reads and the parameters it sets.", UsesRequest => Vec<GraphUse>,
            |host: &StudioHost, request: UsesRequest| Ok::<_, HostFailure>(uses_of(host.project.borrow().document(), request.id)), HostFailure::malformed),
        operation!("texgraph.setUse" => "setUse", "Sets a parameter for an instance's use of a graph (one undo step).", SetUseRequest => Nothing,
            |host: &StudioHost, request: SetUseRequest| host.set_graph_use(request.id, &request.path, &request.name, &request.value).map(|()| Nothing), HostFailure::malformed),
    ],
    events: &[],
};

fn library_moment() -> (u64, u64) {
    (assets::library_generation(), assets::touched_count())
}

fn content_of(root: &Path, file: &Path) -> Option<String> {
    let relative = file.strip_prefix(root).ok()?;
    let parts: Option<Vec<&str>> = relative
        .components()
        .map(|part| part.as_os_str().to_str())
        .collect();
    let path = AssetPath::parse(&format!("{}{}", assets::SCHEME, parts?.join("/"))).ok()?;
    Some(path.content_id())
}

fn with_readers(
    root: &Path,
    changed: std::collections::BTreeSet<String>,
    known: &mut HashMap<PathBuf, GraphReads>,
) -> Vec<String> {
    let mut seen = std::collections::HashSet::new();
    let mut folders = vec![root.to_path_buf()];
    while let Some(folder) = folders.pop() {
        let Ok(entries) = asterune_platform::fs::read_dir(&folder) else {
            continue;
        };
        for entry in entries.flatten() {
            let path = entry.path();
            if entry.file_type().is_ok_and(|kind| kind.is_dir()) {
                folders.push(path);
                continue;
            }
            if path
                .extension()
                .is_none_or(|extension| extension != "texgraph")
            {
                continue;
            }
            let stamp = entry
                .metadata()
                .ok()
                .and_then(|meta| Some((meta.modified().ok()?, meta.len())));
            if stamp.is_none() || known.get(&path).is_none_or(|held| held.changed != stamp) {
                let Some(content) = content_of(root, &path) else {
                    continue;
                };
                let reads = read_graph_file(&path)
                    .map(|graph| graph.reads())
                    .unwrap_or_default();
                known.insert(
                    path.clone(),
                    GraphReads {
                        changed: stamp,
                        content,
                        reads,
                    },
                );
            }
            seen.insert(path);
        }
    }
    known.retain(|path, _| seen.contains(path));
    let mut touched = changed;
    loop {
        let before = touched.len();
        for graph in known.values() {
            if graph.reads.iter().any(|read| touched.contains(read)) {
                touched.insert(graph.content.clone());
            }
        }
        if touched.len() == before {
            return touched.into_iter().collect();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn reading(image: &str) -> String {
        let mut graph = Graph::default();
        graph.nodes.push(asterune_texture_graph::Node {
            id: 1,
            kind: "Image".to_owned(),
            position: [0.0, 0.0],
            values: [("image".to_owned(), Value::Text(image.to_owned()))].into(),
            inputs: Default::default(),
        });
        graph.to_json()
    }

    #[test]
    fn readers_follow_graphs_changed_outside_studio() {
        let root = asterune_testkit::scratch_path("graph-readers");
        asterune_platform::fs::create_dir_all(&root).unwrap();
        let base = "asset://Base.texgraph";
        let reader = root.join("Reader.texgraph");
        let readers = |known: &mut HashMap<PathBuf, GraphReads>| {
            with_readers(&root, [base.to_owned()].into(), known)
        };
        let mut known = HashMap::new();
        asterune_platform::fs::write(&reader, reading("asset://Other.texgraph#Out")).unwrap();
        assert_eq!(readers(&mut known), vec![base.to_owned()]);
        asterune_platform::thread::sleep(asterune_platform::time::Duration::from_millis(20));
        asterune_platform::fs::write(&reader, reading("asset://Base.texgraph#Out")).unwrap();
        assert_eq!(
            readers(&mut known),
            vec![base.to_owned(), "asset://Reader.texgraph".to_owned()]
        );
        asterune_platform::fs::remove_file(&reader).unwrap();
        assert_eq!(readers(&mut known), vec![base.to_owned()]);
        assert!(known.is_empty(), "a gone graph is forgotten");
        asterune_platform::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn reference_parameters_round_trip() {
        let base = "asset://TextureGraphs/Rock.texgraph#BaseColor";
        let tinted = with_parameter(base, "Tint", Some("ff0000"));
        assert_eq!(
            tinted,
            "asset://TextureGraphs/Rock.texgraph#BaseColor?Tint=ff0000"
        );
        let both = with_parameter(&tinted, "Scale", Some("4"));
        assert_eq!(
            both,
            "asset://TextureGraphs/Rock.texgraph#BaseColor?Scale=4&Tint=ff0000"
        );
        assert_eq!(
            with_parameter(&both, "Tint", Some("00ff00")),
            "asset://TextureGraphs/Rock.texgraph#BaseColor?Scale=4&Tint=00ff00",
            "a value replaces its old one"
        );
        assert_eq!(
            with_parameter(&with_parameter(&both, "Tint", None), "Scale", None),
            base,
            "cleared back to the plain output"
        );
        assert_eq!(
            with_parameter("asset://TextureGraphs/Rock.texgraph", "seed", Some("3")),
            "asset://TextureGraphs/Rock.texgraph?seed=3"
        );
    }

    #[test]
    fn query_text_round_trips() {
        let graph = Graph {
            parameters: vec![
                asterune_texture_graph::Parameter {
                    name: "Tint".into(),
                    default: Value::Color([0.0; 4]),
                    min: None,
                    max: None,
                },
                asterune_texture_graph::Parameter {
                    name: "Scale".into(),
                    default: Value::Number(1.0),
                    min: Some(0.0),
                    max: Some(10.0),
                },
            ],
            ..Graph::default()
        };
        let color = Value::Color([1.0, 0.5, 0.0, 0.5]);
        let query = format!(
            "Tint={}&Scale={}",
            query_text(&color).unwrap(),
            query_text(&Value::Number(2.25)).unwrap()
        );
        let (overrides, _) = asterune_texture_graph::parse_overrides(&graph, &query);
        let Value::Color(read) = overrides["Tint"] else {
            panic!("a colour")
        };
        assert!((read[1] - 0.5).abs() < 1.0 / 255.0 && (read[3] - 0.5).abs() < 1.0 / 255.0);
        assert_eq!(overrides["Scale"], Value::Number(2.25));
    }

    #[test]
    fn property_colors_use_bytes_and_agent_colors_use_fractions() {
        let graph = Graph {
            parameters: vec![asterune_texture_graph::Parameter {
                name: "Tint".into(),
                default: Value::Color([0.0, 0.0, 0.0, 0.75]),
                min: None,
                max: None,
            }],
            ..Graph::default()
        };
        assert_eq!(
            parameter_value(&graph, "Tint", &json!([255, 0, 51])).unwrap(),
            Some(Value::Color([1.0, 0.0, 0.2, 0.75])),
            "0..255 from Properties, its alpha kept"
        );
        assert_eq!(
            parameter_value(&graph, "Tint", &json!([0.5, 0.5, 0.5])).unwrap(),
            Some(Value::Color([0.5, 0.5, 0.5, 0.75]))
        );
        assert_eq!(
            parameter_value(&graph, "Tint", &serde_json::Value::Null).unwrap(),
            None
        );
        assert!(parameter_value(&graph, "Nope", &json!(1)).is_err());
    }

    #[test]
    fn material_template_fills_three_surface_maps() {
        let graph = template(Template::Material);
        assert_eq!(
            graph.surface_outputs(),
            vec![
                ("ColorMap", "BaseColor".to_owned()),
                ("NormalMap", "Normal".to_owned()),
                ("RoughnessMap", "Roughness".to_owned()),
            ]
        );
        assert_eq!(graph.parameters[0].name, "Scale");
    }
}
