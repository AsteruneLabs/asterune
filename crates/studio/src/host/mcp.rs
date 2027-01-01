use std::cell::{Cell, RefCell};
use std::collections::{BTreeMap, VecDeque};
use std::sync::mpsc::{self, Receiver, TryRecvError};

use anyhow::{Context, Result, anyhow, bail};
use asterune_engine::HostBridge;
use asterune_game_core::WorldRef;
use asterune_game_core::assets::{AssetKind, MaterialTuning};
use asterune_game_core::datamodel::RuntimeContext;
use asterune_game_core::instance::{InstanceArena, InstanceComponent, InstanceId};
use asterune_game_core::scripting::ScriptLogLevel;
use asterune_game_core::{Payload, ScriptHost, World, serialize};
use asterune_luau_contract::AstraType;
use base64::Engine;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use super::agents::{AgentActivity, AgentClient, AgentPresence, AgentStep, AgentsStatus};
use super::{StudioHost, properties, selection::InstanceRef};
use crate::i18n::tr;
use crate::library::{Conflict, MaterialRequest};
use crate::mcp::clients::CLIENTS;
use crate::mcp::{Announcement, Bridge, BridgeConfig, Reply, clients, text_result};
use crate::settings::AGENTS;
use crate::{StudioDocument, i18n, library, mcp, settings};

mod engine_api;

/// An existing instance or a key defined earlier in the same edit.
#[derive(Serialize, Deserialize, AstraType)]
#[serde(tag = "kind", rename_all = "lowercase", deny_unknown_fields)]
pub(super) enum EditReference {
    Id { id: InstanceRef },
    Key { key: String },
}

#[derive(Serialize, Deserialize, AstraType)]
#[serde(tag = "op", rename_all = "lowercase", deny_unknown_fields)]
pub(super) enum EditOperation {
    Create {
        class: String,
        recipe: Option<String>,
        physics: Option<String>,
        components: Option<Vec<String>>,
        parent: Option<EditReference>,
        name: Option<String>,
        #[serde(default, deserialize_with = "asterune_luau_contract::optional_map")]
        properties: Option<BTreeMap<String, Value>>,
        key: Option<String>,
    },
    Component {
        id: EditReference,
        add: Option<Vec<String>>,
        remove: Option<Vec<String>>,
    },
    Set {
        id: EditReference,
        properties: BTreeMap<String, Value>,
    },
    Delete {
        id: EditReference,
    },
    Duplicate {
        id: EditReference,
        key: Option<String>,
    },
    Reparent {
        id: EditReference,
        parent: EditReference,
    },
    Attribute {
        id: EditReference,
        name: String,
        #[serde(default)]
        value: Value,
        colour: Option<bool>,
    },
}
#[derive(Deserialize, AstraType)]
pub(super) struct EditRequest {
    pub label: Option<String>,
    pub operations: Vec<EditOperation>,
    pub select: Option<Vec<EditReference>>,
}

#[derive(Serialize, AstraType)]
pub(super) struct EditOutcome {
    operations: Vec<AppliedOperation>,
    keys: BTreeMap<String, InstanceRef>,
    /// Differences between requested and saved values.
    warnings: Vec<String>,
}

#[derive(Serialize, AstraType)]
struct AppliedOperation {
    index: usize,
    id: InstanceRef,
}

impl EditOperation {
    pub(super) fn touches_source(&self) -> bool {
        match self {
            Self::Create { properties, .. } => properties
                .as_ref()
                .is_some_and(|properties| properties.contains_key("Source")),
            Self::Set { properties, .. } => properties.contains_key("Source"),
            _ => false,
        }
    }
}

fn resolve(
    reference: &EditReference,
    keys: &BTreeMap<String, u64>,
    document: &StudioDocument,
) -> Result<u64> {
    let id = match reference {
        EditReference::Id { id } => document
            .staged_id(id.0)
            .ok_or_else(|| anyhow!("instance {} does not exist", id.0))?,
        EditReference::Key { key } => *keys
            .get(key)
            .ok_or_else(|| anyhow!("unknown operation key {key:?}"))?,
    };
    if document.arena().get(id).is_none() {
        let named = match reference {
            EditReference::Id { id: live } => live.0,
            EditReference::Key { .. } => id,
        };
        bail!("instance {named} does not exist");
    }
    Ok(id)
}
fn put_key(keys: &mut BTreeMap<String, u64>, key: Option<String>, id: u64) -> Result<()> {
    if let Some(key) = key
        && (key.is_empty() || key.len() > 128 || keys.insert(key.clone(), id).is_some())
    {
        bail!("operation key must be unique and contain 1..128 bytes: {key:?}");
    }
    Ok(())
}
fn set_properties(
    document: &mut StudioDocument,
    id: u64,
    values: BTreeMap<String, Value>,
    warnings: &mut Vec<String>,
) -> Result<()> {
    for (name, value) in values {
        if name == "Source" {
            if !value.is_string() {
                bail!("Source must be a string");
            }
        } else {
            let groups = properties::groups(document, Some(id), None);
            let row = groups
                .as_array()
                .into_iter()
                .flatten()
                .flat_map(|g| g.array("properties").into_iter().flatten())
                .find(|row| row["name"] == name || row["label"] == name)
                .ok_or_else(|| anyhow!("unknown property {name}"))?;
            if row["readOnly"] == true {
                match row.text("lockedBecause") {
                    Some(why) => bail!("{name} is read-only: {why}"),
                    None => bail!("{name} is read-only"),
                }
            }
            let number = |v: &Value| {
                v.as_f64()
                    .filter(|n| n.is_finite() && (*n as f32).is_finite())
            };
            let valid = match row.text("kind") {
                Some("bool") => value.is_boolean(),
                Some("text" | "content") => value.is_string(),
                Some("ref") => {
                    value.is_string()
                        || value.is_u64()
                        || value.is_null()
                        || value.get("id").is_some()
                }
                Some("number") => number(&value).is_some_and(|n| {
                    n >= row.number("min").unwrap_or(f64::MIN)
                        && n <= row.number("max").unwrap_or(f64::MAX)
                }),
                Some("select") => row["options"]
                    .as_array()
                    .is_some_and(|choices| choices.contains(&value)),
                Some("udim2") => value.as_array().is_some_and(|parts| {
                    parts.len() == 4 && parts.iter().all(|v| number(v).is_some())
                }),
                Some("vector3" | "color" | "vector2") => value.as_array().is_some_and(|axes| {
                    axes.len() == if row["kind"] == "vector2" { 2 } else { 3 }
                        && axes.iter().all(|v| {
                            number(v).is_some_and(|n| {
                                (row["kind"] != "color" || (0.0..=255.0).contains(&n))
                                    && (!matches!(
                                        name.as_str(),
                                        "Size" | "Geometry.Size" | "Collider.Size"
                                    ) || n > 0.0)
                            })
                        })
                }),
                _ => false,
            };
            if !valid {
                bail!("invalid value for {name}; use get_instance for its type, range and options");
            }
        }
        properties::set(document, id, &name, &value)?;
        if let Some(size) = value.as_array().and_then(|axes| {
            let axes: Vec<f32> = axes
                .iter()
                .filter_map(|axis| Some(axis.as_f64()? as f32))
                .collect();
            axes.try_into().ok()
        }) && let Some(raised) = asterune_game_core::reflection::raised_size(
            &name,
            &asterune_game_core::reflection::Variant::Vector3(size),
        ) {
            warnings.push(format!("{id}: {raised}"));
        }
    }
    Ok(())
}

const STEPS_KEPT: usize = 24;

fn step_subject(args: &Value) -> Option<String> {
    if let Some(label) = args["label"].as_str() {
        return Some(label.to_owned());
    }
    if let Some(path) = args["path"].as_str() {
        let file = path.rsplit(['/', '\\']).next().unwrap_or(path);
        return Some(file.to_owned());
    }
    args["name"].as_str().map(str::to_owned)
}

enum PendingTool {
    Render(Receiver<Result<Value>>),
    Import {
        root: std::path::PathBuf,
        files: Receiver<(String, Result<library::Prepared>)>,
        batch: ImportBatch,
    },
}

#[derive(Default)]
struct ImportBatch {
    imported: Vec<Value>,
    failed: Vec<Value>,
}

impl ImportBatch {
    fn add(
        &mut self,
        root: &std::path::Path,
        args: &Value,
        path: &str,
        file: Result<library::Prepared>,
    ) {
        let conflict = if args.flag("replace") {
            Conflict::Replace
        } else {
            Conflict::KeepBoth
        };
        match file.and_then(|prepared| {
            let folder = library::home_folder(root, prepared.kind, args.text("folder").unwrap_or(""));
            library::write(root, &prepared, &folder, None, conflict)
        }) {
            Ok(done) => self.imported.push(json!({"path":path,"contentId":done.path.content_id(),"replaced":done.replaced,"notes":done.notes})),
            Err(error) => self.failed.push(json!({"path":path,"error":format!("{error:#}")})),
        }
    }

    fn result(self) -> Value {
        json!({"imported": self.imported, "failed": self.failed})
    }
}

fn import_paths(args: &Value) -> impl Iterator<Item = &str> {
    args["paths"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(Value::as_str)
}

#[derive(Default)]
pub(super) struct AgentLink {
    bridge: RefCell<Option<Bridge<PendingTool>>>,
    pub(super) console: RefCell<VecDeque<Value>>,
    pub(super) log_sequence: Cell<u64>,
    pub(super) calling: Cell<bool>,
    pub(super) client: RefCell<Option<String>>,
    pub(super) served: Cell<usize>,
    pub(super) steps: RefCell<VecDeque<(AgentStep, asterune_platform::time::Instant)>>,
    pub(super) callers: RefCell<Vec<(String, asterune_platform::time::Instant)>>,
    pub(super) commands: RefCell<Vec<super::agents::CommandInfo>>,
    pub(super) command_requests: Cell<u64>,
    pub(super) command_results: RefCell<VecDeque<super::agents::CommandRan>>,
    pub(super) inspected: RefCell<VecDeque<super::agents::Inspected>>,
    #[cfg(test)]
    pub(super) activity_forced: RefCell<Option<super::agents::AgentActivity>>,
}

pub(super) fn edit(document: &mut StudioDocument, args: &Value) -> Result<Value> {
    fn decode_reference(value: &mut Value) -> Result<()> {
        *value = if let Some(id) = value.as_u64() {
            json!({ "kind": "id", "id": id })
        } else if let Some(key) = value.as_str() {
            json!({ "kind": "key", "key": key })
        } else {
            bail!("expected an instance id or an operation key");
        };
        Ok(())
    }

    let mut args = args.clone();
    if let Some(operations) = args.get_mut("operations").and_then(Value::as_array_mut) {
        for operation in operations {
            for field in ["id", "parent"] {
                if let Some(reference) = operation.get_mut(field).filter(|value| !value.is_null()) {
                    decode_reference(reference)?;
                }
            }
        }
    }
    if let Some(selection) = args.get_mut("select").and_then(Value::as_array_mut) {
        for reference in selection {
            decode_reference(reference)?;
        }
    }
    let edit: EditRequest = serde_json::from_value(args)?;
    let label = edit.label.as_deref().context("missing edit label")?;
    Ok(serde_json::to_value(edit_keyed(
        document,
        label,
        edit.operations,
        edit.select,
        None,
    )?)?)
}

pub(super) fn edit_keyed(
    document: &mut StudioDocument,
    label: &str,
    operations: Vec<EditOperation>,
    selection: Option<Vec<EditReference>>,
    merge: Option<String>,
) -> Result<EditOutcome> {
    let classes = crate::creatable_classes();
    document.transaction_keyed(label, merge, |document| {
        let mut keys = BTreeMap::new();
        let mut results = Vec::new();
        let mut warnings = Vec::new();
        for (index, operation) in operations.into_iter().enumerate() {
            let result = (|| -> Result<AppliedOperation> {
                let id = match operation {
                    EditOperation::Create {
                        class,
                        recipe,
                        physics,
                        components,
                        parent,
                        name,
                        properties,
                        key,
                    } => {
                        let class = classes
                            .iter()
                            .find(|c| c.name == class)
                            .ok_or_else(|| anyhow!("Cannot create class {class}. For spatial objects, use class Object and specify a recipe"))?;
                        let requested = parent
                            .as_ref()
                            .map(|p| resolve(p, &keys, document))
                            .transpose()?;
                        let parent = document.insert_destination(class.id, requested);
                        let id = match recipe {
                            Some(recipe) => {
                                let recipe = asterune_game_core::instance::object::Recipe::from_key(&recipe)
                                    .ok_or_else(|| anyhow!("unknown recipe {recipe}"))?;
                                if class.id != recipe.class() {
                                    bail!(
                                        "recipe {} makes a {}, not a {}",
                                        recipe.key(),
                                        recipe.class().name(),
                                        class.name
                                    );
                                }
                                let id = document.insert_object(recipe, parent)?;
                                if let Some(physics) = &physics {
                                    let mode = crate::document::PhysicsMode::from_name(physics)
                                        .ok_or_else(|| {
                                            anyhow!("Invalid physics mode {physics:?}. Use Static, Dynamic, or Kinematic")
                                        })?;
                                    document.set_physics([id], Some(mode))?;
                                }
                                id
                            }
                            None if physics.is_some() => bail!("Specify a recipe to set the physics mode"),
                            None => document.insert_instance(class.id, parent)?,
                        };
                        for kind in components.unwrap_or_default() {
                            document.add_components(&[id], &kind)?;
                        }
                        if let Some(name) = name {
                            document.rename(id, name)?;
                        }
                        if let Some(properties) = properties {
                            set_properties(document, id, properties, &mut warnings)?;
                        }
                        put_key(&mut keys, key, id)?;
                        id
                    }
                    EditOperation::Component { id, add, remove } => {
                        let id = resolve(&id, &keys, document)?;
                        for kind in remove.unwrap_or_default() {
                            document.remove_components(&[id], &kind, false)?;
                        }
                        for kind in add.unwrap_or_default() {
                            document.add_components(&[id], &kind)?;
                        }
                        id
                    }
                    EditOperation::Set { id, properties } => {
                        let id = resolve(&id, &keys, document)?;
                        set_properties(document, id, properties, &mut warnings)?;
                        id
                    }
                    EditOperation::Delete { id } => {
                        let id = resolve(&id, &keys, document)?;
                        document.delete([id])?;
                        id
                    }
                    EditOperation::Duplicate { id, key } => {
                        let id = document.duplicate(resolve(&id, &keys, document)?)?;
                        put_key(&mut keys, key, id)?;
                        id
                    }
                    EditOperation::Reparent { id, parent } => {
                        let id = resolve(&id, &keys, document)?;
                        let parent = resolve(&parent, &keys, document)?;
                        document.reparent(id, Some(parent))?;
                        id
                    }
                    EditOperation::Attribute {
                        id,
                        name,
                        value,
                        colour,
                    } => {
                        let id = resolve(&id, &keys, document)?;
                        if name.is_empty() || name.len() > 100 {
                            bail!("Attribute names must be 1 to 100 characters long");
                        }
                        if value.is_null() {
                            document.remove_attribute(id, &name)?;
                        } else {
                            let variant = if colour.unwrap_or(false) {
                                super::attributes::colour_from_wire(&value)
                            } else {
                                super::attributes::from_wire(&value)
                            }
                            .ok_or_else(|| {
                                anyhow!("attribute {name} cannot hold {value}; use a boolean, number, string, Vector2, Vector3 or Color")
                            })?;
                            document.set_attribute(id, &name, variant)?;
                        }
                        id
                    }
                };
                Ok(AppliedOperation { index, id: InstanceRef(id) })
            })()
            .map_err(|error| anyhow!("operation {index}: {error:#}"))?;
            results.push(result);
        }
        if let Some(selection) = selection {
            let ids = selection
                .iter()
                .map(|reference| resolve(reference, &keys, document))
                .collect::<Result<Vec<_>>>()?;
            document.set_selection(ids);
        }
        Ok(EditOutcome {
            operations: results,
            keys: keys.into_iter().map(|(key, id)| (key, InstanceRef(id))).collect(),
            warnings,
        })
    })
}
struct AuthoringHistory {
    can_undo: bool,
    can_redo: bool,
    undo_label: Option<String>,
    redo_label: Option<String>,
}

impl AuthoringHistory {
    fn of(document: &StudioDocument) -> Self {
        Self {
            can_undo: document.can_undo(),
            can_redo: document.can_redo(),
            undo_label: document.undo_label().map(str::to_owned),
            redo_label: document.redo_label().map(str::to_owned),
        }
    }
}

impl asterune_game_core::HistoryBackend for AuthoringHistory {
    fn can_undo(&self) -> bool {
        self.can_undo
    }
    fn can_redo(&self) -> bool {
        self.can_redo
    }
    fn undo_label(&self) -> Option<String> {
        self.undo_label.clone()
    }
    fn redo_label(&self) -> Option<String> {
        self.redo_label.clone()
    }
    fn undo(&mut self) -> std::result::Result<Option<String>, String> {
        Err("Undo and Redo are unavailable during an authoring command. You can undo the entire command after it commits".into())
    }
    fn redo(&mut self) -> std::result::Result<Option<String>, String> {
        Err("Undo and Redo are unavailable during an authoring command. You can undo the entire command after it commits".into())
    }
}

pub(super) fn execute(document: &mut StudioDocument, args: &Value) -> Result<Value> {
    let history = AuthoringHistory::of(document);
    document.transaction(args.text("label").unwrap(), |document| {
        let mut arena = document.arena().share();
        arena.reserve_ids(document.arena().next_id());
        let world = WorldRef::new(World::from_instance_arena(RuntimeContext::Studio, arena).map_err(|e| anyhow!("{e:?}"))?);
        let script = ScriptHost::new_studio(world.clone(), "Studio authoring")?;
        script.set_history_backend(Some(Box::new(history)));
        script.set_instruction_budget(u64::MAX);
        script.set_time_limit(Some(authoring_time_limit(args)));
        script.set_state_memory_limit(64 * 1024 * 1024)?;
        script.run_authoring(args.text("code").unwrap())?;
        let logs = script.drain_logs();
        if logs.iter().any(|log| log.level == ScriptLogLevel::Error) {
            bail!("authoring callback failed: {}", logs.iter().map(|log| log.message.as_str()).collect::<Vec<_>>().join("\n"));
        }
        for node in world.borrow().instances().iter() {
            if let InstanceComponent::Object(object) = &node.component
                && (!object.frame.is_finite()
                    || !object.size().is_finite()
                    || (object.geometry.is_some() && object.size().min_element() <= 0.0)
                    || !object.color().iter().all(|channel| channel.is_finite()))
                {
                    bail!("{} has an invalid transform or color; part geometry must be finite and sizes positive", node.name);
                }
        }
        let changed = !asterune_studio_document::same_document(world.borrow().instances(), document.arena());
        if changed {
            let (bytes, ids, next) = {
                let world = world.borrow();
                let instances = world.instances();
                (
                    serialize::save_astx(instances)?,
                    serialize::instance_ids(instances),
                    instances.next_id(),
                )
            };
            let mut replacement = serialize::load_astx_numbered(&bytes, &ids)
                .map_err(|e| anyhow!(e))?;
            replacement.reserve_ids(next);
            document.edit("Astra authoring", |arena| {
                *arena = replacement;
                Ok(())
            })?;
        }
        Ok(json!({"output":logs.iter().map(|log| json!({"level":format!("{:?}",log.level),"text":log.message})).collect::<Vec<_>>(),"instances":document.arena().iter().count()}))
    })
}
fn authoring_time_limit(args: &Value) -> asterune_platform::time::Duration {
    asterune_platform::time::Duration::from_secs_f64(
        args["budget"].as_f64().unwrap_or(10.0).clamp(1.0, 100.0),
    )
}

impl StudioHost {
    fn touched(&self, tool: &str, args: &Value, answer: Option<&Value>) -> Vec<String> {
        let asset = |args: &Value| {
            args["path"]
                .as_str()
                .filter(|path| path.starts_with("asset://"))
                .map(str::to_owned)
        };
        let mut out: Vec<String> = match tool {
            "edit_scene" => {
                let text = answer.and_then(|answer| answer["content"][0]["text"].as_str());
                let outcome: Value = text
                    .and_then(|text| serde_json::from_str(text).ok())
                    .unwrap_or_default();
                let project = self.project.borrow();
                let arena = project.document().arena();
                outcome["operations"]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .filter_map(|operation| operation["id"].as_u64())
                    .filter(|id| arena.get(*id).is_some())
                    .map(|id| format!("instance:{id}"))
                    .collect()
            }
            "texture_graph" | "bake" | "fracture" => {
                let action = args["action"].as_str().unwrap_or_default();
                let changes = match tool {
                    "texture_graph" => {
                        ["create", "edit", "export", "apply", "setUse"].contains(&action)
                    }
                    "bake" => ["material", "set", "run"].contains(&action),
                    _ => ["apply", "remove", "addPoint"].contains(&action),
                };
                if !changes {
                    Vec::new()
                } else if tool == "fracture" {
                    args["id"]
                        .as_u64()
                        .map(|id| format!("instance:{id}"))
                        .into_iter()
                        .collect()
                } else {
                    asset(args).into_iter().collect()
                }
            }
            "act" => args["subject"]
                .as_str()
                .map(str::to_owned)
                .into_iter()
                .collect(),
            _ => Vec::new(),
        };
        out.dedup();
        out.truncate(SUBJECTS_KEPT);
        out
    }
}

const SUBJECTS_KEPT: usize = 32;

const SETTLE_LIMIT: asterune_platform::time::Duration =
    asterune_platform::time::Duration::from_secs(6);

fn ids(args: &Value) -> Vec<u64> {
    args["ids"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(Value::as_u64)
        .collect()
}

impl StudioHost {
    pub fn enable_mcp(&self, config: BridgeConfig) -> Result<u16> {
        if self.agent.bridge.borrow().is_some() {
            bail!("Agent access is already on");
        }
        let mut bridge = Bridge::bind(config)?;
        let project = self.project.borrow();
        bridge.announce(Announcement {
            project: project.manifest().name.clone(),
            path: project.root().to_string_lossy().into_owned(),
            place: project.scene_key().map(str::to_owned),
        })?;
        drop(project);
        let port = bridge.port();
        *self.agent.bridge.borrow_mut() = Some(bridge);
        self.push(json!({
            "kind": "output",
            "text": format!("Agent access enabled on 127.0.0.1:{port}. Configured MCP clients can inspect and edit the open project."),
        }));
        Ok(port)
    }
    pub fn disable_mcp(&self) {
        if self.agent.bridge.borrow_mut().take().is_some() {
            self.collaborate_agents_leave();
            self.push(json!({
                "kind": "output",
                "text": "Agent access disabled. MCP clients can no longer connect to this editor.",
            }));
        }
    }
    pub(super) fn pump_mcp(&self) {
        if let Some(bridge) = self.agent.bridge.borrow_mut().as_mut() {
            bridge.poll_with(|name, args, client, pending| {
                self.poll_tool(name, args, client, pending)
            });
        }
    }

    fn poll_tool(
        &self,
        name: &str,
        args: &Value,
        client: Option<&str>,
        pending: Option<PendingTool>,
    ) -> Reply<PendingTool> {
        let answer = match pending {
            None => {
                let worker = asterune_platform::thread::Builder::new()
                    .name(format!("mcp-{name}"))
                    .stack_size(8 * 1024 * 1024);
                let started = match name {
                    "render_scene" => {
                        let arena = self.project.borrow().document().arena().share();
                        let args = args.clone();
                        let (send, receive) = mpsc::channel();
                        worker
                            .spawn(move || {
                                let _ =
                                    send.send(i18n::in_english(|| Self::render_mcp(&arena, &args)));
                            })
                            .map(|_| PendingTool::Render(receive))
                    }
                    "import_assets" => {
                        let root = library::root(&self.project.borrow());
                        let args = args.clone();
                        let (send, files) = mpsc::sync_channel(1);
                        worker
                            .spawn(move || {
                                i18n::in_english(|| {
                                    for path in import_paths(&args) {
                                        let prepared = library::prepare(std::path::Path::new(path));
                                        if send.send((path.to_owned(), prepared)).is_err() {
                                            break;
                                        }
                                    }
                                })
                            })
                            .map(|_| PendingTool::Import {
                                root,
                                files,
                                batch: ImportBatch::default(),
                            })
                    }
                    _ => return Reply::Ready(self.answer_agent(name, args, client)),
                };
                match started {
                    Ok(pending) => return Reply::Pending(pending),
                    Err(error) => Err(error.to_string()),
                }
            }
            Some(PendingTool::Render(receive)) => match receive.try_recv() {
                Ok(result) => result.map_err(|error| format!("{error:#}")),
                Err(TryRecvError::Empty) => return Reply::Pending(PendingTool::Render(receive)),
                Err(TryRecvError::Disconnected) => Err("Preview worker stopped".into()),
            },
            Some(PendingTool::Import {
                root,
                files,
                mut batch,
            }) => {
                if root != library::root(&self.project.borrow()) {
                    Err("The project changed during import".into())
                } else {
                    match files.try_recv() {
                        Ok((path, prepared)) => {
                            i18n::in_english(|| batch.add(&root, args, &path, prepared));
                            self.bump_asset_library();
                            if batch.imported.len() + batch.failed.len()
                                == args["paths"].as_array().unwrap().len()
                            {
                                Ok(text_result(batch.result()))
                            } else {
                                return Reply::Pending(PendingTool::Import { root, files, batch });
                            }
                        }
                        Err(TryRecvError::Empty) => {
                            return Reply::Pending(PendingTool::Import { root, files, batch });
                        }
                        Err(TryRecvError::Disconnected) => Err("Import worker stopped".into()),
                    }
                }
            }
        };
        self.disk_looks.forget();
        Reply::Ready(self.answer_agent_with(name, args, client, || answer))
    }

    pub(crate) fn answer_agent(
        &self,
        name: &str,
        args: &Value,
        client: Option<&str>,
    ) -> Result<Value, String> {
        self.answer_agent_with(name, args, client, || self.mcp_call(name, args))
    }

    fn answer_agent_with(
        &self,
        name: &str,
        args: &Value,
        client: Option<&str>,
        call: impl FnOnce() -> Result<Value, String>,
    ) -> Result<Value, String> {
        *self.agent.client.borrow_mut() = client.map(clients::display_name);
        self.agent.calling.set(true);
        let answer = self.collaborate_agent_call(name, || i18n::in_english(call));
        self.agent.calling.set(false);
        if name == "project_language" {
            return answer;
        }
        let failed = match &answer {
            Ok(result) => result["isError"] == true,
            Err(_) => true,
        };
        let index = self.agent.served.get() + 1;
        self.agent.served.set(index);
        let agent = self.agent_name();
        let now = asterune_platform::time::Instant::now();
        {
            let mut callers = self.agent.callers.borrow_mut();
            match callers.iter_mut().find(|(name, _)| *name == agent) {
                Some((_, at)) => *at = now,
                None => callers.push((agent.clone(), now)),
            }
        }
        let step = AgentStep {
            index,
            agent,
            tool: name.to_owned(),
            subject: step_subject(args),
            subjects: if failed {
                Vec::new()
            } else {
                self.touched(name, args, answer.as_ref().ok())
            },
            failed,
            ago_millis: 0.0,
        };
        self.collaborate_agent_step(&step);
        let mut steps = self.agent.steps.borrow_mut();
        steps.push_back((step, now));
        while steps.len() > STEPS_KEPT {
            steps.pop_front();
        }
        answer
    }

    pub(crate) fn agent_steps(&self) -> Vec<AgentStep> {
        self.agent
            .steps
            .borrow()
            .iter()
            .map(|(step, at)| AgentStep {
                ago_millis: at.elapsed().as_secs_f64() * 1000.0,
                ..step.clone()
            })
            .collect()
    }

    pub(super) fn agent_caller(&self) -> Option<String> {
        self.agent.calling.get().then(|| self.agent_name())
    }

    fn agent_name(&self) -> String {
        self.agent
            .client
            .borrow()
            .clone()
            .unwrap_or_else(|| i18n::in_english(|| tr!("tasks.labels.agent")))
    }

    fn agent_presence(&self) -> Vec<AgentPresence> {
        let mut agents: Vec<AgentPresence> = self
            .agent
            .callers
            .borrow()
            .iter()
            .map(|(name, at)| AgentPresence {
                name: name.clone(),
                since_millis: Some(at.elapsed().as_secs_f64() * 1000.0),
                tasks: 0,
            })
            .collect();
        for owner in self.tasks.borrow().agent_owners() {
            match agents.iter_mut().find(|agent| agent.name == owner) {
                Some(agent) => agent.tasks += 1,
                None => agents.push(AgentPresence {
                    name: owner,
                    since_millis: None,
                    tasks: 1,
                }),
            }
        }
        agents
    }

    pub(crate) fn agents_status(&self) -> AgentsStatus {
        let bridge = self.agent.bridge.borrow();
        let status = bridge.as_ref().map(Bridge::status);
        drop(bridge);
        let executable = clients::executable().ok();
        let clients = CLIENTS
            .iter()
            .map(|client| {
                let command = client.installed();
                AgentClient {
                    id: client.id.to_owned(),
                    label: client.label.to_owned(),
                    installed: command.as_deref().is_some_and(|command| {
                        executable
                            .as_ref()
                            .is_some_and(|path| path.to_string_lossy() == command)
                    }),
                    command,
                    present: client.present(),
                    path: client.path().map(|path| path.display().to_string()),
                }
            })
            .collect();
        AgentsStatus {
            enabled: status.is_some(),
            snippet: executable.as_ref().map(|path| clients::snippet(path)),
            executable: executable.as_ref().map(|path| path.display().to_string()),
            port: status.as_ref().map(|status| status.port),
            clients,
            served: status
                .as_ref()
                .map(|status| status.served as usize)
                .unwrap_or_default(),
            last_tool: status.as_ref().and_then(|status| status.last_tool.clone()),
            last_seconds: status
                .as_ref()
                .and_then(|status| status.last_seconds)
                .map(|seconds| seconds as f64),
            busy: status
                .as_ref()
                .map(|status| status.clients)
                .unwrap_or_default(),
        }
    }

    pub(crate) fn agents_activity(&self) -> AgentActivity {
        #[cfg(test)]
        if let Some(forced) = self.agent.activity_forced.borrow().clone() {
            return forced;
        }
        let bridge = self.agent.bridge.borrow();
        let activity = bridge.as_ref().map(Bridge::activity);
        drop(bridge);
        let served = self.agent.served.get();
        let agents = self.agent_presence();
        match activity {
            Some((in_flight, since_millis)) => AgentActivity {
                enabled: true,
                in_flight,
                since_millis: since_millis.map(|millis| millis as f64),
                served,
                agents,
            },
            None => AgentActivity {
                enabled: false,
                in_flight: 0,
                since_millis: None,
                served,
                agents,
            },
        }
    }

    pub(crate) fn set_agents_enabled(&self, enabled: bool) -> Result<AgentsStatus> {
        settings::set_deferred(AGENTS, &json!(enabled)).map_err(anyhow::Error::msg)?;
        if enabled {
            self.enable_mcp(BridgeConfig::generated(None))?;
        } else {
            self.disable_mcp();
        }
        Ok(self.agents_status())
    }

    pub(crate) fn install_agent_client(&self, id: &str) -> Result<AgentsStatus> {
        let executable = clients::executable()?;
        let client = clients::find(id).ok_or_else(|| anyhow!("Unsupported MCP client: {id:?}"))?;
        let path = client.install(&executable)?;
        self.push(json!({
            "kind": "output",
            "text": format!("Configured {} in {}. Restart the client to connect to Studio.", client.label, path.display()),
        }));
        Ok(self.agents_status())
    }

    pub(crate) fn mcp_call(&self, name: &str, args: &Value) -> Result<Value, String> {
        if name == "project_language" {
            let rust = self.code().is_rust();
            return Ok(text_result(
                json!({ "language": if rust { "rust" } else { "astra" } }),
            ));
        }
        mcp::validate(name, args)?;
        self.mcp_tool(name, args).map_err(|e| format!("{e:#}"))
    }
    fn mcp_tool(&self, name: &str, args: &Value) -> Result<Value> {
        let invoke = |method: &str, payload: &Value| {
            self.invoke(method, payload).map_err(anyhow::Error::msg)
        };
        let project = |method: &str, payload: &Value| {
            self.synchronize_animation_sessions();
            self.project_invoke(method, payload)
                .map_err(anyhow::Error::msg)
        };
        if !name.starts_with("get_") {
            self.disk_looks.forget();
        }
        let value = match name {
            "commands" => self.agent_commands(args)?,
            "inspect" => {
                let mut call = args.clone();
                call["action"] = json!("inspect");
                self.agent_commands(&call)?
            }
            "act" => {
                let mut call = args.clone();
                call["action"] = json!("act");
                self.agent_commands(&call)?
            }
            "texture_graph" => self.agent_texture_graph(args)?,
            "bake" => self.agent_bake(args)?,
            "fracture" => self.agent_fracture(args)?,
            "get_scene" => {
                let packages: Vec<Value> = self
                    .packages_tree()
                    .packages
                    .iter()
                    .map(|package| {
                        json!({
                            "name": package.name,
                            "version": package.version,
                            "source": package.source,
                            "editable": package.editable,
                            "features": package.features.iter().map(|feature| json!({ "key": feature.key, "on": feature.on })).collect::<Vec<_>>(),
                            "scenes": package.scenes.iter().map(|scene| format!("{}:{}", package.name, scene.key)).collect::<Vec<_>>(),
                            "copies": package.files.iter().filter(|file| file.copy.is_some()).map(|file| file.path.clone()).collect::<Vec<_>>(),
                            "off": package.files.iter().filter(|file| file.off).map(|file| file.path.clone()).collect::<Vec<_>>(),
                        })
                    })
                    .collect();
                let project = self.project.borrow();
                let doc = project.document();
                let query = args.text("query").unwrap_or("").to_lowercase();
                let offset = args.uint("offset").unwrap_or(0) as usize;
                let limit = args.uint("limit").unwrap_or(100) as usize;
                let hidden: std::collections::HashSet<InstanceId> = if query.is_empty() {
                    let arena = doc.arena();
                    let mut hidden = std::collections::HashSet::new();
                    let mut stack = doc.core_defaults();
                    while let Some(id) = stack.pop() {
                        if hidden.insert(id) {
                            stack.extend(arena.children(id));
                        }
                    }
                    hidden
                } else {
                    std::collections::HashSet::new()
                };
                let matching: Vec<_> = doc
                    .arena()
                    .iter()
                    .filter(|n| !hidden.contains(&n.id))
                    .filter(|n| {
                        n.name.to_lowercase().contains(&query)
                            || n.class.name().to_lowercase().contains(&query)
                    })
                    .collect();
                let arena = doc.arena();
                let nodes: Vec<_> = matching
                    .iter()
                    .skip(offset)
                    .take(limit)
                    .map(|n| {
                        let mut node = json!({"id":n.id,"name":n.name,"class":n.class.name(),"parent":n.parent,"children":arena.children(n.id).len()});
                        if let Some(link) = n.scene.as_deref() {
                            node["linked"] = json!({"source":link.source,"missing":link.is_broken()});
                        } else if let Some(copy) = crate::document::scene::instance_of(arena, n.id) {
                            node["linkedCopy"] = json!(copy);
                        }
                        node
                    })
                    .collect();
                let language = if self.code().is_rust() {
                    "rust"
                } else {
                    "astra"
                };
                json!({"project":project.manifest().name,"language":language,"scene":project.scene_key(),"game":project.game().map(|game| game.name.clone()),"pending":project.is_pending(),"loading":self.loading_state(),"dirty":doc.is_dirty(),"root":doc.root(),"selection":doc.selection().collect::<Vec<_>>(),"total":matching.len(),"nextOffset":if offset.saturating_add(limit) < matching.len() {Some(offset+limit)} else {None},"instances":nodes,"packages":packages,"canUndo":doc.can_undo(),"canRedo":doc.can_redo()})
            }
            "get_instance" => {
                let project = self.project.borrow();
                let doc = project.document();
                let id = args.uint("id").unwrap();
                let node = doc
                    .arena()
                    .get(id)
                    .ok_or_else(|| anyhow!("instance {id} does not exist"))?;
                let mut groups = properties::groups(doc, Some(id), None);
                if let Some(overridden) = super::scene_edits::overridden_properties(&project, id) {
                    super::scene_edits::mark_overrides(&mut groups, &overridden);
                }
                json!({"id":id,"name":node.name,"class":node.class.name(),"parent":node.parent,"children":doc.arena().children(id),"linked":super::linked_subject(doc,Some(id)),"properties":groups,"attributes":super::attributes::rows(doc,id),"script":invoke("document.source",args)?})
            }
            "get_api" => {
                let creatable = || self.creatable().iter().map(|class| class.name).collect();
                engine_api::answer(args, self.code().is_rust(), creatable)?
            }
            "edit_scene" | "execute_astra" => {
                let result = {
                    let mut project = self.project.borrow_mut();
                    if name == "edit_scene" {
                        edit(project.document_mut(), args)
                    } else {
                        execute(project.document_mut(), args)
                    }
                }?;
                self.announce_document();
                self.push(
                    json!({"kind":"output","text":format!("MCP: {}",args.text("label").unwrap())}),
                );
                result
            }
            "select_instances" => {
                let selection = ids(args);
                for id in &selection {
                    if self.project.borrow().document().arena().get(*id).is_none() {
                        bail!("instance {id} does not exist");
                    }
                }
                invoke("document.select", args)?
            }
            "analyze_script" => invoke("document.analyze", args)?,
            "playtest" => invoke("process.playtest", args)?,
            "inspect_game" => {
                let mut request = args.clone();
                let action = args.text("action").unwrap_or("state");
                if matches!(action, "tree" | "get" | "set") {
                    self.fresh_live_world(args.text("process"), action == "set")
                        .map_err(anyhow::Error::msg)?;
                }
                let live = |method: &str, payload: &Value| {
                    self.live_invoke(method, payload)
                        .map_err(anyhow::Error::msg)
                };
                match action {
                    "state" => live("live.state", args)?,
                    "scenes" => {
                        let state = live("live.state", args)?;
                        json!({ "processes": state["processes"].as_array().map(|processes| processes.iter().map(|process| json!({ "label": process["label"], "scenes": process["scenes"] })).collect::<Vec<_>>()) })
                    }
                    "unload_scene" | "reload_scene" => {
                        request["op"] = json!(if action == "unload_scene" {
                            "unloadScene"
                        } else {
                            "reloadScene"
                        });
                        live("live.command", &request)?;
                        live("live.state", args)?
                    }
                    "tree" => live("live.tree", args)?,
                    "get" => live("live.properties", args)?,
                    "set" => live("live.set", args)?,
                    op => {
                        request["op"] = json!(op);
                        live("live.command", &request)?;
                        live("live.state", args)?
                    }
                }
            }
            "profile" => self.profile_for_agent(args).map_err(anyhow::Error::msg)?,
            "terrain" => self.terrain_for_agent(args).map_err(anyhow::Error::msg)?,
            "get_console" => {
                self.collect_playtest_output();
                let after = args.uint("after").unwrap_or(0);
                let logs = self.agent.console.borrow();
                json!({"cursor":self.agent.log_sequence.get(),"truncated":logs.front().is_some_and(|entry|entry.uint("sequence").unwrap() > after.saturating_add(1)),"entries":logs.iter().filter(|entry|entry.uint("sequence").unwrap() > after).collect::<Vec<_>>()})
            }
            "list_scenes" => self.scenes_state(),
            "insert_scene" => {
                let id = self
                    .command("insertScene", args)
                    .map_err(anyhow::Error::msg)?;
                json!({"id":id})
            }
            "open_beside" => project("project.openBeside", args)?,
            "close_beside" => {
                project("project.closeBeside", args)?;
                self.scenes_state()
            }
            "make_scene" => {
                if let Some(id) = args.uint("id") {
                    invoke("document.select", &json!({ "ids": [id] }))?;
                }
                project("project.makeScene", args)?
            }
            "scene_overrides" => match args.text("action").unwrap_or("list") {
                "revert" => {
                    project("project.revertOverride", args)?;
                    project("project.sceneOverrides", args)?
                }
                "apply" => project("project.applyOverride", args)?,
                _ => project("project.sceneOverrides", args)?,
            },
            "scene_dependencies" => project("project.sceneDependencies", args)?,
            "find_references" => project("project.findReferences", args)?,
            "packages" => {
                let root = self.project.borrow().root().to_path_buf();
                match args.text("action").unwrap_or("list") {
                    "list" => super::packages::packages_state(&root),
                    "make" => {
                        let list = |key: &str| -> Vec<String> {
                            args.get(key)
                                .and_then(Value::as_array)
                                .into_iter()
                                .flatten()
                                .filter_map(|item| item.as_str().map(str::to_owned))
                                .collect()
                        };
                        super::packages::make(
                            &root,
                            args.text("name").unwrap_or_default(),
                            &list("scenes"),
                            &list("code"),
                        )
                        .map_err(anyhow::Error::msg)?
                    }
                    "add" if args.text("git").is_some() || args.text("path").is_some() => {
                        super::packages::add_from(
                            &root,
                            args.text("git"),
                            args.text("version"),
                            args.text("path"),
                        )
                        .map_err(anyhow::Error::msg)?
                    }
                    "preview" => {
                        super::packages::preview_json(&root, args.text("name"), args.text("to"))
                            .map_err(anyhow::Error::msg)?
                    }
                    "off" | "on" => {
                        let answer = super::packages::switch_off(
                            &root,
                            args.text("target").unwrap_or_default(),
                            args.text("action") == Some("off"),
                        )
                        .map_err(anyhow::Error::msg)?;
                        self.packages_changed();
                        answer
                    }
                    "feature" => {
                        let key = args.text("feature").unwrap_or_default();
                        let on = args.get("on").and_then(Value::as_bool).unwrap_or(true);
                        let scope = args.text("scope").unwrap_or("project");
                        self.package_set_feature(key, scope, on)
                            .map_err(anyhow::Error::msg)?;
                        json!({ "message": format!("{key} is {} for the {}", if on { "on" } else { "off" }, if scope == "scene" { "open scene" } else { "project" }) })
                    }
                    action => super::packages::package_action(
                        &root,
                        action,
                        args.text("name").unwrap_or_default(),
                        args.text("target").unwrap_or_default(),
                    )
                    .map_err(anyhow::Error::msg)?,
                }
            }
            "rename_scene" => project("project.renameScene", args)?,
            "delete_scene" => project("project.deleteScene", args)?,
            "edit_in_context" => match args.text("action").unwrap_or("start") {
                "done" => project("project.finishInContext", &json!({ "apply": true }))?,
                "discard" => project("project.finishInContext", &json!({ "apply": false }))?,
                _ => project("project.editInContext", args)?,
            },
            "unlink" => {
                let selection = ids(args);
                if !selection.is_empty() {
                    invoke("document.select", &json!({ "ids": selection }))?;
                }
                let count = self
                    .command("unlink", &json!({}))
                    .map_err(anyhow::Error::msg)?;
                json!({ "unlinked": count })
            }
            "open_scene" => {
                let answer = invoke("project.openScene", args)?;
                let project = self.project.borrow();
                json!({"switched":answer["switched"],"loading":answer["loading"],"scene":project.scene_key(),"name":project.scene().map(|place| place.title.clone())})
            }
            "save_project" => {
                if args.flag("background") {
                    return Ok(text_result(project("project.save", args)?));
                }
                project("project.save", args)?;
                json!({"saved":true,"written":self.project.borrow().last_written().iter().map(|p|p.display().to_string()).collect::<Vec<_>>()})
            }
            "tasks" => match args.text("action").unwrap_or("list") {
                "list" => invoke("tasks.list", &Value::Null)?,
                "stalls" => invoke("tasks.stalls", &Value::Null)?,
                "get" => {
                    let id = args
                        .uint("id")
                        .ok_or_else(|| anyhow!("tasks get needs an id"))?;
                    self.tasks
                        .borrow()
                        .describe_task(id)
                        .ok_or_else(|| anyhow!("no task {id}"))?
                }
                "cancel" => {
                    let id = args
                        .uint("id")
                        .ok_or_else(|| anyhow!("tasks cancel needs an id"))?;
                    let outcome = invoke("tasks.cancel", &json!({ "id": id }))?;
                    let stopping =
                        matches!(outcome.as_str(), Some("requested" | "alreadyCancelling"));
                    json!({ "cancelled": stopping })
                }
                other => return Err(anyhow!("tasks: unknown action {other:?}")),
            },
            "undo" | "redo" => self.command(name, args).map_err(anyhow::Error::msg)?,
            "list_assets" => {
                let mut listing = invoke("assets.list", &Value::Null)?;
                if let Some(kind) = args.text("kind")
                    && let Some(assets) = listing["assets"].as_array_mut()
                {
                    assets.retain(|asset| asset["kind"] == kind);
                }
                listing
            }
            "import_assets" => {
                let root = library::root(&self.project.borrow());
                let mut batch = ImportBatch::default();
                for path in import_paths(args) {
                    batch.add(
                        &root,
                        args,
                        path,
                        library::prepare(std::path::Path::new(path)),
                    );
                }
                self.bump_asset_library();
                batch.result()
            }
            "import_model" => self.import_model_for_agent(args)?,
            "import_material" => {
                let root = library::root(&self.project.borrow());
                let mut maps = std::collections::BTreeMap::new();
                for (role, path) in args.object("maps").into_iter().flatten() {
                    let Some(path) = path.as_str() else { continue };
                    let prepared = library::prepare_map(std::path::Path::new(path))
                        .with_context(|| format!("the {role} map"))?;
                    maps.insert(role.clone(), prepared);
                }
                let mut tuning = MaterialTuning::default();
                if let Some(tiling) = args.number("tiling") {
                    tuning.tiling = tiling as f32;
                }
                let request = MaterialRequest {
                    name: args.text("name").unwrap_or("Material").to_owned(),
                    folder: library::home_folder(
                        &root,
                        AssetKind::Material,
                        args.text("folder").unwrap_or(""),
                    ),
                    base: args.text("base").unwrap_or("Plastic").to_owned(),
                    maps,
                    tuning,
                };
                let conflict = if args.flag("replace") {
                    Conflict::Replace
                } else {
                    Conflict::KeepBoth
                };
                let done = library::import_material(&root, &request, conflict)?;
                self.bump_asset_library();
                json!({"contentId":done.path.content_id(),"base":request.base,"notes":done.notes})
            }
            "use_asset" => {
                let selection = ids(args);
                if !selection.is_empty() {
                    invoke("document.select", &json!({ "ids": selection }))?;
                }
                self.command("useAsset", args).map_err(anyhow::Error::msg)?
            }
            "render_scene" => {
                return Self::render_mcp(self.project.borrow().document().arena(), args);
            }
            "list_code" | "read_code" | "write_code" | "create_code" | "code_problems" => {
                self.code_for_agent(name, args)?
            }
            _ => bail!("unknown tool {name}"),
        };
        Ok(text_result(value))
    }
    fn code_for_agent(&self, name: &str, args: &Value) -> Result<Value> {
        if !self.code().is_rust() {
            if name == "list_code" {
                return Ok(json!({ "language": "astra", "files": [] }));
            }
            bail!(
                "project uses Astra gameplay scripts and has no Rust code (use Script instances)"
            );
        }
        let find = |path: &str| -> Result<u64> {
            let mut code = self.code();
            let files = code.files.as_mut().expect("rust");
            files
                .locate(std::path::Path::new(path))
                .or_else(|| {
                    let root = self.project.borrow().root().to_path_buf();
                    let full = root.join(path);
                    asterune_platform::fs::is_dir(&full).then(|| files.id(&full))
                })
                .ok_or_else(|| {
                    anyhow!(
                        "{path} is not a project code file (use list_code to list available files)"
                    )
                })
        };
        Ok(match name {
            "list_code" => {
                let mut code = self.code();
                let files = code.files.as_mut().expect("rust");
                let mut open = Vec::new();
                loop {
                    let rows = files.rows(&open, &[]);
                    let more: Vec<u64> = rows
                        .iter()
                        .filter(|row| row.parent && !row.expanded && !open.contains(&row.id))
                        .map(|row| row.id)
                        .collect();
                    if more.is_empty() {
                        break json!({
                            "language": "rust",
                            "files": rows.iter().map(|row| json!({
                                "path": row.path,
                                "kind": row.kind,
                                "side": row.side,
                            })).collect::<Vec<_>>(),
                        });
                    }
                    open.extend(more);
                }
            }
            "read_code" => {
                let path = args.text("path").unwrap_or_default();
                let id = find(path)?;
                let text = self
                    .code()
                    .text(id)
                    .ok_or_else(|| anyhow!("{path} cannot be read as text"))?;
                json!({ "path": path, "text": text })
            }
            "write_code" => {
                let path = args.text("path").unwrap_or_default();
                let id = find(path)?;
                self.invoke(
                    "code.save",
                    &json!({ "id": id, "text": args.text("text").unwrap_or_default() }),
                )
                .map_err(anyhow::Error::msg)?;
                self.push(json!({ "kind": "code", "revision": self.code().revision }));
                json!({ "saved": path, "building": true })
            }
            "create_code" => {
                let parent = find(args.text("parent").unwrap_or_default())?;
                let made = self
                    .invoke(
                        "code.create",
                        &json!({ "parent": parent, "name": args.text("name").unwrap_or_default() }),
                    )
                    .map_err(anyhow::Error::msg)?;
                let id = made["id"].as_u64().unwrap_or_default();
                let code = self.code();
                let files = code.files.as_ref().expect("rust");
                let path = files.path(id).map(|path| files.relative(path));
                drop(code);
                self.push(json!({ "kind": "code", "revision": self.code().revision }));
                json!({ "created": path })
            }
            "code_problems" => {
                let groups = self.code_problem_groups().unwrap_or_default();
                let only = args.text("path");
                json!({
                    "files": groups
                        .into_iter()
                        .filter(|group| only.is_none_or(|path| group["path"] == path))
                        .map(|group| json!({
                            "path": group["path"],
                            "errors": group["errors"],
                            "warnings": group["warnings"],
                            "problems": group["problems"].as_array().cloned().unwrap_or_default().iter().map(|problem| json!({
                                "severity": problem["severity"],
                                "line": problem["line"],
                                "column": problem["column"],
                                "code": problem["code"],
                                "message": problem["message"],
                            })).collect::<Vec<_>>(),
                        }))
                        .collect::<Vec<_>>(),
                })
            }
            _ => unreachable!("a code tool"),
        })
    }

    fn import_model_for_agent(&self, args: &Value) -> Result<Value> {
        use asterune_mesh_import::{Grouping, ImportOptions, Polygons, UpAxis};
        let path = std::path::Path::new(args.text("path").unwrap_or(""));
        let mut options = ImportOptions::default();
        if let Some(scale) = args.number("scale") {
            options.scale = scale as f32;
        }
        options.fit = args.number("fit").map(|fit| fit as f32);
        if let Some(group) = args.text("group") {
            options.grouping = Grouping::from_name(group).ok_or_else(|| {
                anyhow!("invalid grouping {group:?}: expected faithful, material, or single")
            })?;
        }
        options.up = match args.text("up") {
            Some("y" | "Y") => Some(UpAxis::Y),
            Some("z" | "Z") => Some(UpAxis::Z),
            Some(other) => bail!("invalid up axis {other:?}: expected y or z"),
            None => None,
        };
        if args.flag("keepTriangles") {
            options.polygons = Polygons::Keep;
        }
        if let Some(materials) = args["materials"].as_bool() {
            options.materials = materials;
        }
        if let Some(anchored) = args["anchored"].as_bool() {
            options.anchored = anchored;
        }
        if let Some(colliders) = args["colliders"].as_bool() {
            options.colliders = colliders;
        }
        if let Some(skeleton) = args["skeleton"].as_bool() {
            options.skeleton = skeleton;
        }
        options.weld = args.number("weld").map(|weld| weld as f32);
        if let Some(lights) = args["lights"].as_bool() {
            options.lights = lights;
        }
        options.environment = args["environment"].as_bool();
        let plan = asterune_mesh_import::import_path(path, &options)
            .with_context(|| format!("could not import {}", path.display()))?;
        let offset = match args["position"].as_array() {
            Some(position) => {
                let at: Vec<f32> = position
                    .iter()
                    .filter_map(Value::as_f64)
                    .map(|v| v as f32)
                    .collect();
                let [x, y, z] = at[..] else {
                    bail!("position takes three numbers");
                };
                let (min, max) = plan.report.bounds;
                glam::Vec3::new(x, y, z)
                    - glam::Vec3::new((min.x + max.x) * 0.5, min.y, (min.z + max.z) * 0.5)
            }
            None => glam::Vec3::ZERO,
        };
        let imported = {
            let mut project = self.project.borrow_mut();
            let assets_root = library::root(&project);
            let document = project.document_mut();
            let parent = match args.uint("parent") {
                Some(id) => {
                    if document.arena().get(id).is_none() {
                        bail!("instance {id} does not exist");
                    }
                    id
                }
                None => {
                    let root = document.root();
                    document
                        .arena()
                        .child_ids(root)
                        .iter()
                        .copied()
                        .find(|id| {
                            document.arena().get(*id).is_some_and(|node| {
                                node.class == asterune_game_core::instance::ClassId::World
                            })
                        })
                        .unwrap_or(root)
                }
            };
            let origin = document.import_origin(parent, offset);
            document.import_model_with_assets(&plan, Some(parent), origin, Some(&assets_root))?
        };
        if !plan.textures.is_empty() || plan.environment.is_some() {
            self.bump_asset_library();
        }
        self.announce_document();
        self.push(json!({"kind":"output","text":format!("MCP: Import {}", plan.report.name)}));
        Ok(json!({
            "id": imported.root,
            "objects": imported.parts,
            "name": plan.report.name,
            "summary": plan.report.summary(),
            "warnings": plan.report.warnings,
        }))
    }

    fn render_mcp(arena: &InstanceArena, args: &Value) -> Result<Value> {
        let mut selected = ids(args);
        for id in &selected {
            if arena.get(*id).is_none() {
                bail!("instance {id} does not exist");
            }
        }
        if selected.is_empty() {
            selected = arena
                .iter()
                .filter(|n| n.archivable && matches!(n.component, InstanceComponent::Object(_)))
                .map(|n| n.id)
                .collect();
        }
        let serialized_ids: BTreeMap<InstanceId, InstanceId> = arena
            .iter()
            .filter(|node| node.archivable)
            .enumerate()
            .map(|(index, node)| (node.id, index as InstanceId + 1))
            .collect();
        let selected = selected
            .into_iter()
            .map(|id| {
                serialized_ids
                    .get(&id)
                    .copied()
                    .ok_or_else(|| anyhow!("instance {id} is not present in the render snapshot"))
            })
            .collect::<Result<Vec<_>>>()?;
        let width = args.uint("width").unwrap_or(768) as u32;
        let height = args.uint("height").unwrap_or(512) as u32;
        let mut viewport = asterune_engine::EditorViewport::new(width, height)?;
        viewport.set_astx(&serialize::save_astx(arena)?)?;
        viewport.set_selected(selected);
        if !viewport.frame_selected() && !viewport.selected().is_empty() {
            bail!("render selection contains no parts to frame");
        }
        viewport.settle_camera();
        if let Some(view) = args.text("view").filter(|v| *v != "Perspective") {
            let preset = asterune_engine::EditorViewPreset::parse(view)
                .ok_or_else(|| anyhow!("unknown view"))?;
            viewport.set_view_preset(preset);
            viewport.settle_camera();
        }
        let point = |value: &Value| -> Option<glam::Vec3> {
            let values: Vec<f32> = value
                .as_array()?
                .iter()
                .map(|v| v.as_f64().map(|v| v as f32))
                .collect::<Option<_>>()?;
            let point = glam::Vec3::from_slice(values.get(..3)?);
            point.is_finite().then_some(point)
        };
        if !args["camera"].is_null() {
            let (Some(eye), Some(focus)) = (
                point(&args["camera"]["eye"]),
                point(&args["camera"]["focus"]),
            ) else {
                bail!("camera needs eye and focus, each [x, y, z]");
            };
            viewport.look_at(eye, focus);
        }
        viewport.set_grid_visible(args.flag("grid"));
        viewport.set_selected(std::iter::empty::<InstanceId>());
        viewport.warm_particles(1.5)?;
        let frame = viewport.render_settled(SETTLE_LIMIT)?;
        let mut png = std::io::Cursor::new(Vec::new());
        image::RgbaImage::from_raw(frame.width, frame.height, frame.rgba)
            .ok_or_else(|| anyhow!("invalid engine frame"))?
            .write_to(&mut png, image::ImageFormat::Png)?;
        Ok(
            json!({"content":[{"type":"image","mimeType":"image/png","data":base64::engine::general_purpose::STANDARD.encode(png.into_inner())}],"isError":false}),
        )
    }
}

#[cfg(test)]
mod tests;
