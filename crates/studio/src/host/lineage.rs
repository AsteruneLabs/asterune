use std::cell::{Cell, RefCell};
use std::collections::{HashSet, VecDeque};

use asterune_game_core::HostFailure;
use asterune_game_core::assets::{self, AssetKind, AssetPath};
use asterune_game_core::baked_lighting::{
    BAKE_STATE_BAKING, BAKE_STATE_NOT_BAKED, BAKE_STATE_STALE,
};
use asterune_game_core::instance::{InstanceArena, InstanceId};
use asterune_game_core::reflection::{self, Variant};
use asterune_luau_contract::{AstraType, Domain, operation};
use serde::{Deserialize, Serialize};

use super::StudioHost;
use super::subject::Subject;
use super::tasks::Begun;
use crate::library;
use crate::tasks::TaskId;

const MAX_LINKS: usize = 40;

pub(crate) const LIGHTMAPS: &str = "generated://lightmaps";

#[derive(Clone, Debug, PartialEq, Serialize, AstraType)]
#[serde(rename_all = "camelCase")]
pub(crate) struct Link {
    pub subject: String,
    pub label: String,
    /// Property path or relationship type (`piece`, `reads`, `map`, `source` or `output`).
    pub relation: String,
    /// An instance's class, for its glyph.
    pub class: Option<String>,
}

#[derive(Serialize, AstraType)]
#[serde(rename_all = "camelCase")]
pub(crate) struct Lineage {
    pub subject: String,
    pub made_from: Vec<Link>,
    pub used_by: Vec<Link>,
    /// Links past the first [`MAX_LINKS`] of each side.
    pub more_made_from: usize,
    pub more_used_by: usize,
    /// Source of generated content. Regeneration overwrites direct edits to the output.
    pub made_by: Option<Link>,
    /// `fresh`, `stale`, `building`, `broken`, or empty when nothing derives
    /// it.
    pub freshness: String,
    /// Why it is stale or broken (`inputs`, `missing`, a bake's problem).
    pub reason: String,
}

#[derive(Serialize, AstraType)]
#[serde(rename_all = "camelCase")]
pub(crate) struct Refresh {
    /// Rebuilds queued, run in dependency order: bakes, then lighting, then
    /// lightmaps.
    pub queued: usize,
}

/// Hash of stale and derived item lists. Refresh these large lists only when the hash changes.
#[derive(Serialize, AstraType)]
#[serde(rename_all = "camelCase")]
pub(crate) struct Digest {
    pub stale: String,
    pub derived: String,
}

fn digest_of<T: Serialize>(list: &[T]) -> String {
    use std::hash::{Hash, Hasher};
    let mut hasher = std::collections::hash_map::DefaultHasher::new();
    serde_json::to_string(list)
        .unwrap_or_default()
        .hash(&mut hasher);
    format!("{:016x}", hasher.finish())
}

/// An instance another made: editing it fights the next regeneration.
#[derive(Clone, Debug, PartialEq, Serialize, AstraType)]
#[serde(rename_all = "camelCase")]
pub(crate) struct Derived {
    pub id: InstanceId,
    pub source: InstanceId,
    /// `piece` (a fracture's) or `copy` (a curve scatter's).
    pub relation: String,
}

#[derive(Deserialize, AstraType)]
struct Of {
    subject: String,
}

#[derive(Deserialize, AstraType)]
struct RefreshRequest {
    subjects: Option<Vec<String>>,
}

#[derive(Clone, Debug, PartialEq)]
enum Stage {
    Export(String),
    Bake(String),
    Lighting,
    Lightmaps,
}

#[derive(Default)]
pub(crate) struct LineageState {
    queue: RefCell<VecDeque<Stage>>,
    running: Cell<Option<TaskId>>,
    derived: RefCell<Option<((u64, u64, u64), std::rc::Rc<Vec<Derived>>)>>,
}

fn instance_link(
    arena: &InstanceArena,
    id: InstanceId,
    relation: impl Into<String>,
) -> Option<Link> {
    let node = arena.get(id)?;
    Some(Link {
        subject: Subject::Instance(id).to_string(),
        label: node.name.clone(),
        relation: relation.into(),
        class: Some(node.class.name().to_owned()),
    })
}

fn asset_link(content: &str, relation: impl Into<String>) -> Link {
    let content = content.trim();
    let shown = content.split(['#', '?']).next().unwrap_or(content);
    let label = shown.rsplit('/').next().unwrap_or(shown);
    let label = match content.split_once('#') {
        Some((_, output)) => format!("{label} › {output}"),
        None => label.to_owned(),
    };
    Link {
        subject: content.to_owned(),
        label,
        relation: relation.into(),
        class: None,
    }
}

fn capped(mut links: Vec<Link>) -> (Vec<Link>, usize) {
    links.dedup();
    let more = links.len().saturating_sub(MAX_LINKS);
    links.truncate(MAX_LINKS);
    (links, more)
}

fn fracture_source(arena: &InstanceArena, id: InstanceId) -> Option<InstanceId> {
    let parent = arena.get(id)?.parent?;
    let destructible = arena
        .object(parent)
        .is_some_and(|object| object.destructible().is_some());
    let shaped = arena
        .object(id)
        .is_some_and(|object| object.geometry.is_some());
    (destructible && shaped).then_some(parent)
}

pub(crate) fn derived_source(
    arena: &InstanceArena,
    id: InstanceId,
) -> Option<(InstanceId, &'static str)> {
    if let Some(source) = fracture_source(arena, id) {
        return Some((source, "piece"));
    }
    let parent = arena.get(id)?.parent?;
    arena
        .object(parent)
        .and_then(|object| object.curve_scatter())
        .map(|_| (parent, "copy"))
}

fn bake_freshness(view: &super::bakes::BakeView) -> &'static str {
    if view.running {
        "building"
    } else if view.problem.is_some() {
        "broken"
    } else if view.stale {
        "stale"
    } else {
        "fresh"
    }
}

fn freshness_of(state: u8) -> &'static str {
    match state {
        BAKE_STATE_STALE | BAKE_STATE_NOT_BAKED => "stale",
        BAKE_STATE_BAKING => "building",
        _ => "fresh",
    }
}

impl StudioHost {
    pub(super) fn lineage_of(&self, subject: &str) -> Result<Lineage, HostFailure> {
        let parsed = Subject::parse(subject)
            .ok_or_else(|| HostFailure::new("malformed", format!("{subject} is not a subject")))?;
        let mut lineage = Lineage {
            subject: subject.to_owned(),
            made_from: Vec::new(),
            used_by: Vec::new(),
            more_made_from: 0,
            more_used_by: 0,
            made_by: None,
            freshness: String::new(),
            reason: String::new(),
        };
        let (made_from, used_by) = match parsed {
            Subject::Instance(id) | Subject::Component(id, _) => {
                self.instance_lineage(id, &mut lineage)
            }
            Subject::Asset { path, fragment } => {
                self.asset_lineage(&path, fragment.as_deref(), &mut lineage)
            }
            Subject::Generated(_) if subject.starts_with(LIGHTMAPS) => {
                if let Some(status) = self.lighting.lightmaps.borrow().clone() {
                    lineage.freshness = freshness_of(status.state()).to_owned();
                    if self.tasks.borrow().busy("lightmaps") {
                        lineage.freshness = "building".to_owned();
                    }
                    lineage.reason = status.reason().to_owned();
                }
                (Vec::new(), Vec::new())
            }
            _ => (Vec::new(), Vec::new()),
        };
        (lineage.made_from, lineage.more_made_from) = capped(made_from);
        (lineage.used_by, lineage.more_used_by) = capped(used_by);
        Ok(lineage)
    }

    fn instance_lineage(&self, id: InstanceId, lineage: &mut Lineage) -> (Vec<Link>, Vec<Link>) {
        let project = self.project.borrow();
        let document = project.document();
        let arena = document.arena();
        let mut made_from = Vec::new();
        let mut used_by = Vec::new();
        if arena.get(id).is_none() {
            lineage.freshness = "broken".to_owned();
            lineage.reason = "missing".to_owned();
            return (made_from, used_by);
        }
        if let Some((source, relation)) = derived_source(arena, id) {
            lineage.made_by = instance_link(arena, source, relation);
            made_from.extend(instance_link(arena, source, relation));
        }
        for slot in reflection::reference_slots(arena, id) {
            if let Variant::Instance(Some(target)) = slot.value
                && target != id
            {
                made_from.extend(instance_link(arena, target, slot.name));
            }
        }
        for (property, value) in library::references_of(arena, id) {
            made_from.push(asset_link(&value, property));
        }
        for user in self.users_of_one(document, id) {
            used_by.extend(instance_link(arena, user.holder, user.via));
        }
        if arena
            .object(id)
            .is_some_and(|object| object.destructible().is_some())
        {
            for piece in crate::document::fracture::pieces_of(document, id) {
                used_by.extend(instance_link(arena, piece, "piece"));
            }
        }
        if let Some(status) = self
            .lighting
            .statuses
            .borrow()
            .iter()
            .filter(|status| status.id == id)
            .max_by_key(|status| matches!(status.state, BAKE_STATE_STALE | BAKE_STATE_NOT_BAKED))
        {
            lineage.freshness = freshness_of(status.state).to_owned();
            lineage.reason = status.reason.clone();
        }
        (made_from, used_by)
    }

    fn asset_lineage(
        &self,
        path: &str,
        fragment: Option<&str>,
        lineage: &mut Lineage,
    ) -> (Vec<Link>, Vec<Link>) {
        let mut made_from = Vec::new();
        let mut used_by = Vec::new();
        let content = path.to_owned();
        if let Some(fragment) = fragment {
            made_from.push(asset_link(
                &content,
                if fragment.starts_with("node=") {
                    "node"
                } else {
                    "output"
                },
            ));
        }
        let users_of = match fragment {
            Some(output) if !output.starts_with("node=") => format!("{content}#{output}"),
            _ => content.clone(),
        };
        {
            let project = self.project.borrow();
            let arena = project.document().arena();
            let (properties, scripts) = self
                .references
                .index_of(project.document())
                .users(arena, &users_of);
            for (id, property) in properties {
                used_by.extend(instance_link(arena, id, property));
            }
            for id in scripts {
                used_by.extend(instance_link(arena, id, "script"));
            }
        }
        let root = self.assets_root();
        let Ok(asset) = AssetPath::parse(&content) else {
            return (made_from, used_by);
        };
        match asset.kind() {
            AssetKind::TextureGraph if fragment.is_none() => {
                if let Some(graph) = super::texture_graph::read_graph_file(&asset.join(&root)) {
                    for read in graph.reads() {
                        made_from.push(asset_link(&read, "reads"));
                    }
                    for export in &graph.exports {
                        used_by.push(asset_link(&export.file, "export"));
                    }
                }
            }
            AssetKind::Material => {
                if let Ok(material) = assets::MaterialAsset::read(&asset.join(&root)) {
                    for (map, file) in material.maps.files() {
                        made_from.push(asset_link(&format!("{content}/{file}"), map));
                    }
                }
            }
            AssetKind::Bake => {
                if let Ok(view) = self.view_bake(&content) {
                    lineage.freshness = bake_freshness(&view).to_owned();
                    lineage.reason = view.problem.clone().unwrap_or_default();
                    for (relation, source) in [
                        ("low", &view.low),
                        ("high", &view.high),
                        ("target", &view.target),
                    ] {
                        if let Some(source) = source
                            && let Ok(id) = self.resolve_source(source)
                        {
                            let project = self.project.borrow();
                            made_from.extend(instance_link(
                                project.document().arena(),
                                id,
                                relation,
                            ));
                        }
                    }
                    for output in &view.outputs {
                        used_by.push(asset_link(&output.file, output.map.clone()));
                    }
                }
            }
            _ => {}
        }
        let graphs = if matches!(asset.kind(), AssetKind::Image | AssetKind::TextureGraph) {
            super::texture_graph::project_graphs(&self.disk_looks.assets(&root), &root)
        } else {
            Vec::new()
        };
        if asset.kind() == AssetKind::Image {
            for (path, graph) in &graphs {
                if let Some(export) = graph.exports.iter().find(|export| export.file == content) {
                    let maker = path.content_id();
                    lineage.made_by = Some(asset_link(&maker, "export"));
                    made_from.push(asset_link(&format!("{maker}#{}", export.output), "export"));
                    lineage.freshness = if export.made_from == graph.content_hash() {
                        "fresh"
                    } else {
                        "stale"
                    }
                    .to_owned();
                    break;
                }
            }
        }
        if asset.kind() == AssetKind::Image {
            for bake in self.list_bakes() {
                if bake.outputs.iter().any(|output| output.file == content) {
                    lineage.made_by = Some(asset_link(&bake.path, "output"));
                    made_from.push(asset_link(&bake.path, "output"));
                    lineage.freshness = bake_freshness(&bake).to_owned();
                    break;
                }
            }
        }
        for (path, graph) in &graphs {
            let reads = path.content_id() != content
                && graph
                    .reads()
                    .iter()
                    .any(|read| read.trim().split('#').next() == Some(content.as_str()));
            if reads {
                used_by.push(asset_link(&path.content_id(), "reads"));
            }
        }
        (made_from, used_by)
    }

    pub(super) fn lineage_derived(&self) -> Vec<Derived> {
        let project = self.project.borrow();
        let document = project.document();
        let arena = document.arena();
        let key = (
            document.load_token(),
            document.revision(),
            arena.global_mutation_revision(),
        );
        if let Some((known, derived)) = &*self.lineage.derived.borrow()
            && *known == key
        {
            return derived.as_ref().clone();
        }
        use asterune_game_core::instance::object::ComponentKind;
        let mut candidates: Vec<InstanceId> =
            [ComponentKind::Destructible, ComponentKind::CurveScatter]
                .into_iter()
                .flat_map(|kind| arena.builtin_ids(kind).as_ref().clone())
                .flat_map(|maker| arena.children(maker).to_vec())
                .collect();
        candidates.sort_unstable();
        candidates.dedup();
        let derived: Vec<Derived> = candidates
            .into_iter()
            .filter_map(|id| {
                derived_source(arena, id).map(|(source, relation)| Derived {
                    id,
                    source,
                    relation: relation.to_owned(),
                })
            })
            .collect();
        *self.lineage.derived.borrow_mut() = Some((key, std::rc::Rc::new(derived.clone())));
        derived
    }

    pub(super) fn lineage_digest(&self) -> Digest {
        Digest {
            stale: digest_of(&self.lineage_stale()),
            derived: digest_of(&self.lineage_derived()),
        }
    }

    /// Everything stale that a rebuild brings up to date.
    pub(super) fn lineage_stale(&self) -> Vec<Link> {
        self.stale_links(&self.stale_exports())
    }

    fn stale_links(&self, exports: &[(String, String)]) -> Vec<Link> {
        let mut stale = Vec::new();
        for (_, file) in exports {
            stale.push(asset_link(file, "export"));
        }
        for bake in self.list_bakes() {
            if bake.stale && !bake.running && bake.problem.is_none() {
                stale.push(asset_link(&bake.path, "bake"));
            }
        }
        {
            let project = self.project.borrow();
            let arena = project.document().arena();
            let mut told = HashSet::new();
            for status in self.lighting.statuses.borrow().iter() {
                if matches!(status.state, BAKE_STATE_STALE | BAKE_STATE_NOT_BAKED)
                    && told.insert(status.id)
                {
                    stale.extend(instance_link(arena, status.id, "lighting"));
                }
            }
        }
        if let Some(status) = self.lighting.lightmaps.borrow().clone()
            && status.state() == BAKE_STATE_STALE
        {
            stale.push(Link {
                subject: LIGHTMAPS.to_owned(),
                label: crate::i18n::tr!("inspector.place.lightmaps"),
                relation: "lightmaps".to_owned(),
                class: None,
            });
        }
        stale
    }

    pub(super) fn lineage_refresh(&self, only: Option<Vec<String>>) -> Refresh {
        let wanted = |subject: &str| {
            only.as_ref()
                .is_none_or(|only| only.iter().any(|one| one == subject))
        };
        let stale_exports = self.stale_exports();
        let mut exports: Vec<Stage> = Vec::new();
        for (graph, file) in &stale_exports {
            let stage = Stage::Export(graph.clone());
            if wanted(file) && !exports.contains(&stage) {
                exports.push(stage);
            }
        }
        let mut bakes = Vec::new();
        let mut lighting = false;
        let mut lightmaps = false;
        for link in self.stale_links(&stale_exports) {
            if !wanted(&link.subject) {
                continue;
            }
            match link.relation.as_str() {
                "bake" => bakes.push(Stage::Bake(link.subject)),
                "lighting" => lighting = true,
                "lightmaps" => lightmaps = true,
                _ => {}
            }
        }
        let mut queue = self.lineage.queue.borrow_mut();
        for stage in exports
            .into_iter()
            .chain(bakes)
            .chain(lighting.then_some(Stage::Lighting))
            .chain(lightmaps.then_some(Stage::Lightmaps))
        {
            if !queue.contains(&stage) {
                queue.push_back(stage);
            }
        }
        let queued = queue.len();
        drop(queue);
        self.pump_lineage();
        Refresh { queued }
    }

    pub(super) fn pump_lineage(&self) {
        if let Some(task) = self.lineage.running.get()
            && self.tasks.borrow().is_live(task)
        {
            return;
        }
        self.lineage.running.set(None);
        loop {
            let Some(stage) = self.lineage.queue.borrow_mut().pop_front() else {
                return;
            };
            let started = match stage {
                Stage::Export(content) => match self.export_again(&content) {
                    Ok(Begun::Pending(task)) => Some(task),
                    Ok(Begun::Done(_)) => None,
                    Err(error) => {
                        tracing::warn!("Failed to re-export {content}: {error:?}");
                        None
                    }
                },
                Stage::Bake(content) => self.run_bake(&content).map(|started| started.task).ok(),
                Stage::Lighting => self.bake_stale_lighting().ok(),
                Stage::Lightmaps => self
                    .bake_lightmaps(super::lighting::chosen_quality(), false)
                    .ok(),
            };
            if let Some(task) = started {
                self.lineage.running.set(Some(task));
                return;
            }
        }
    }
}

pub(crate) static LINEAGE: Domain<StudioHost, HostFailure> = Domain {
    name: "Lineage",
    doc: "Tracks asset dependencies and identifies outputs that need rebuilding.",
    source: "crates/studio/src/host/lineage.rs",
    codes: &["malformed"],
    operations: &[
        operation!("lineage.of" => "of", "A subject's links both ways, what made it, and how fresh it is.", Of => Lineage,
            |host: &StudioHost, request: Of| host.lineage_of(&request.subject), HostFailure::malformed),
        operation!("lineage.stale" => "stale", "Everything stale that a rebuild brings up to date.", () => Vec<Link>,
            |host: &StudioHost, (): ()| Ok::<_, HostFailure>(host.lineage_stale()), HostFailure::malformed),
        operation!("lineage.digest" => "digest", "Hashes of the stale and derived lists, which move when they do.", () => Digest,
            |host: &StudioHost, (): ()| Ok::<_, HostFailure>(host.lineage_digest()), HostFailure::malformed),
        operation!("lineage.derived" => "derived", "Every instance another made (fracture pieces, curve scatter copies) and what made it.", () => Vec<Derived>,
            |host: &StudioHost, (): ()| Ok::<_, HostFailure>(host.lineage_derived()), HostFailure::malformed),
        operation!("lineage.refresh" => "refresh", "Rebuilds what is stale (or only `subjects`) in dependency order, one task after another.", RefreshRequest => Refresh,
            |host: &StudioHost, request: RefreshRequest| Ok::<_, HostFailure>(host.lineage_refresh(request.subjects)), HostFailure::malformed),
    ],
    events: &[],
};
