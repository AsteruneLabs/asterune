use std::collections::{BTreeMap, BTreeSet};
use std::sync::Arc;

use anyhow::{Context, Result, anyhow};
use asterune_game_core::datamodel::{DataModel, RuntimeContext};
use asterune_game_core::enums::MATERIALS;
use asterune_game_core::instance::ecs::DefinitionMessage;
use asterune_game_core::instance::placement::{self, Placement};
use asterune_game_core::instance::{
    ClassId, InstanceArena, InstanceBuilder, InstanceComponent, InstanceId, InstanceNode,
    MaterialVariantComponent,
};
use asterune_game_core::reflection::{ReflectionRegistry, Variant};
use asterune_game_core::serialize::{load_astx, save_astx, save_astx_subtree};
use asterune_game_core::{World, api, instance, place, serialize, world};

use crate::core_scripts::{DefaultDiff, DefaultStatus, DeletedDefault};
use crate::text::English;
use crate::text::{Policy, tr};
use crate::{core_scripts, insert};

pub mod animation;
pub mod animgraph;
pub mod assets;
pub mod changes;
pub mod components;
pub mod composition;
mod curves;
mod editing;
pub use editing::PhysicsMode;
pub mod collaborate;
mod collaborate_regions;
pub mod foliage;
pub mod fracture;
pub mod geometry;
mod history;
mod watch;
pub use collaborate::{Applied, Captured};
pub mod import;
mod properties;
pub mod references;
pub mod scene;
pub mod systems;
pub mod terrain;
mod water;
pub use water::LAID;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct SaveMark {
    document: u64,
    cursor: usize,
    revision: u64,
}

#[derive(Clone, Debug, PartialEq)]
pub struct HistoryEntry {
    pub label: String,
    coalesce_key: Option<String>,
    before: HistoryState,
    after: HistoryState,
    changes: changes::ChangeSet,
    subjects: BTreeSet<InstanceId>,
    joined: bool,
}

#[derive(Clone, Debug, PartialEq)]
enum HistoryState {
    Document(Snapshot),
    Transforms(Vec<(usize, TransformPose)>),
    Terrain(Arc<terrain::TerrainPatch>),
    Foliage(Arc<foliage::FoliagePatch>),
    External(u64),
}

#[derive(Clone)]
struct Snapshot {
    arena: Arc<InstanceArena>,
    unshared_bytes: usize,
}

impl std::fmt::Debug for Snapshot {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Snapshot")
            .field("instances", &self.arena.len())
            .field("unshared_bytes", &self.unshared_bytes)
            .finish()
    }
}

impl PartialEq for Snapshot {
    fn eq(&self, other: &Self) -> bool {
        Arc::ptr_eq(&self.arena, &other.arena) || same_document(&self.arena, &other.arena)
    }
}

pub fn same_document(a: &InstanceArena, b: &InstanceArena) -> bool {
    let differences = a.differences(b);
    differences.only_here.is_empty()
        && differences.only_there.is_empty()
        && differences.written.iter().all(|id| {
            let (Some(left), Some(right)) = (a.get(*id), b.get(*id)) else {
                return false;
            };
            left.class == ClassId::Selection
                || (left.editor_locked == right.editor_locked && place::saved_alike(a, b, *id))
        })
        && a.components_alike(b)
}

fn node_bytes(node: &InstanceNode, previous: Option<&InstanceNode>) -> usize {
    use asterune_game_core::instance::InstanceComponent;
    let held = match &node.component {
        InstanceComponent::Script(script) => script.source.len(),
        InstanceComponent::Object(object) => object
            .geometry
            .as_ref()
            .and_then(|geometry| geometry.source.mesh())
            .filter(|geometry| geometry.is_resident())
            .map_or(0, |geometry| geometry.baked().vertices.len() * 32),
        InstanceComponent::Terrain(terrain) => match previous.map(|previous| &previous.component) {
            Some(InstanceComponent::Terrain(theirs)) => {
                terrain.field.bytes_not_shared_with(&theirs.field)
            }
            _ => terrain.field.bytes(),
        },
        _ => 0,
    };
    std::mem::size_of::<InstanceNode>()
        + node.name.len()
        + node.children.len() * std::mem::size_of::<InstanceId>()
        + node.attributes.len() * 64
        + held
}

impl Snapshot {
    fn of(arena: InstanceArena, previous: Option<&Snapshot>) -> Self {
        let unshared_bytes = match previous {
            Some(previous) => {
                let differences = arena.differences(&previous.arena);
                differences
                    .written
                    .iter()
                    .chain(&differences.only_here)
                    .filter_map(|id| arena.get(*id).map(|node| (node, previous.arena.get(*id))))
                    .map(|(node, before)| node_bytes(node, before))
                    .sum()
            }
            None => 0,
        };
        Self {
            arena: Arc::new(arena),
            unshared_bytes,
        }
    }
}

#[derive(Clone, Debug)]
pub struct Preview {
    pub serial: u64,
    pub label: String,
    pub owner: String,
    base: Snapshot,
    base_selection: Vec<InstanceId>,
    changes: changes::ChangeSet,
    subjects: BTreeSet<InstanceId>,
    touched: bool,
    view_only: bool,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PreviewEnd {
    pub serial: u64,
    pub owner: String,
    pub reason: String,
}

pub const MAX_HISTORY_ENTRIES: usize = 512;

pub const MAX_HISTORY_BYTES: usize = 256 * 1024 * 1024;

#[derive(Clone, Debug, PartialEq)]
enum TransformPose {
    Object {
        frame: instance::object::Pose,
        size: Option<glam::Vec3>,
        collider_size: Option<glam::Vec3>,
    },
    Placed(Placement),
}

impl TransformPose {
    fn read(object: &instance::object::ObjectComponent) -> Self {
        Self::Object {
            frame: object.frame,
            size: object.geometry.as_ref().map(|geometry| geometry.size),
            collider_size: object
                .collider
                .as_ref()
                .and_then(|collider| match collider.source {
                    instance::object::ColliderSource::Primitive { size, .. } => Some(size),
                    _ => None,
                }),
        }
    }
    fn read_node(component: &InstanceComponent) -> Option<Self> {
        match component {
            InstanceComponent::Object(object) => Some(Self::read(object)),
            other => placement::stored_placement(other).map(Self::Placed),
        }
    }
    fn write(&self, component: &mut InstanceComponent) -> bool {
        match (self, component) {
            (
                Self::Object {
                    frame,
                    size,
                    collider_size,
                },
                InstanceComponent::Object(object),
            ) => {
                object.frame = *frame;
                if let (Some(size), Some(geometry)) = (size, object.geometry.as_mut()) {
                    geometry.size = *size;
                }
                if let (Some(size), Some(collider)) = (collider_size, object.collider.as_mut())
                    && let instance::object::ColliderSource::Primitive { size: held, .. } =
                        &mut collider.source
                {
                    *held = *size;
                }
                true
            }
            (Self::Placed(placed), component @ InstanceComponent::Camera(_)) => {
                placement::set_stored_placement(component, placed)
            }
            _ => false,
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub enum ScriptProperty {
    Source(String),
    Disabled(bool),
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum TransformProperty {
    Position,
    Rotation,
    Size,
}

impl TransformProperty {
    pub fn from_name(name: &str) -> Option<Self> {
        match name {
            "Position" => Some(Self::Position),
            "Rotation" => Some(Self::Rotation),
            "Size" => Some(Self::Size),
            _ => None,
        }
    }

    fn label(self) -> &'static str {
        match self {
            Self::Position => "Move",
            Self::Rotation => "Rotate",
            Self::Size => "Resize",
        }
    }
}

pub type StudioDocument = Document<English>;

pub struct Document<P: Policy = English> {
    policy: std::marker::PhantomData<fn() -> P>,
    arena: InstanceArena,
    root: InstanceId,
    core_installed: bool,
    native_components: Vec<String>,
    package_components: Vec<(String, String)>,
    selection: Vec<InstanceId>,
    component_focus: Vec<(InstanceId, String)>,
    selection_writes: u64,
    history: Vec<HistoryEntry>,
    history_cursor: usize,
    steps_recorded: u64,
    snapshot: Option<Snapshot>,
    saved_cursor: Option<usize>,
    external_moved: Option<(u64, bool)>,
    batch: Option<String>,
    batch_serial: u64,
    transform_gesture: Option<(String, String)>,
    clipboard: Vec<Vec<u8>>,
    component_clipboard: Vec<composition::ComponentClip>,
    component_clipboard_revision: u64,
    revision: u64,
    load_token: u64,
    staged_ids: Option<BTreeMap<InstanceId, InstanceId>>,
    definition_log: Vec<DefinitionMessage>,
    definitions_said: std::collections::BTreeSet<String>,
    watch: watch::Watch,
    terrain_stroke: Option<terrain::TerrainStroke>,
    foliage_stroke: Option<foliage::FoliageStroke>,
    change_log: changes::ChangeLog,
    prints: Option<changes::Prints>,
    rebuild_mark: Option<u64>,
    rebuild_changes: Option<changes::ChangeSet>,
    preview: Option<Preview>,
    previewing: bool,
    preview_serial: u64,
    preview_end: Option<PreviewEnd>,
    scene_root: Option<u64>,
    locked: Option<String>,
    collaborate: Option<Box<collaborate::Bridge>>,
}

impl<P: Policy> Document<P> {
    pub fn blank() -> Self {
        let mut document = Self::from_arena(DataModel::new(RuntimeContext::Studio).instances)
            .expect("a Studio DataModel always has one root");
        document.install_core_scripts();
        document
    }

    pub fn new_scene() -> Self {
        let mut document = Self::from_arena(asterune_game_core::project::new_place_arena(
            RuntimeContext::Studio,
        ))
        .expect("a Studio DataModel always has one root");
        document.install_core_scripts();
        document
    }

    pub fn install_core_scripts(&mut self) {
        core_scripts::install(&mut self.arena, self.root);
        self.core_installed = true;
    }

    pub fn define_native_components(
        &mut self,
        definitions: Vec<asterune_game_core::instance::ecs::ComponentDef>,
    ) -> Vec<String> {
        let names = definitions.iter().map(|def| def.name.clone()).collect();
        let before = std::mem::replace(&mut self.native_components, names);
        self.define_outside(before, definitions)
    }

    pub fn define_package_components(
        &mut self,
        mut definitions: Vec<(String, asterune_game_core::instance::ecs::ComponentDef)>,
    ) -> Vec<String> {
        definitions.retain(|(_, def)| self.arena.definition_of(&def.name).is_none());
        let names = definitions
            .iter()
            .map(|(package, def)| (def.name.clone(), package.clone()))
            .collect();
        let before = std::mem::replace(&mut self.package_components, names);
        self.define_outside(
            before.into_iter().map(|(name, _)| name).collect(),
            definitions.into_iter().map(|(_, def)| def).collect(),
        )
    }

    fn define_outside(
        &mut self,
        before: Vec<String>,
        definitions: Vec<asterune_game_core::instance::ecs::ComponentDef>,
    ) -> Vec<String> {
        let mut problems = Vec::new();
        for gone in &before {
            if !self.native_components.contains(gone)
                && self.package_of_component(gone).is_none()
                && self.arena.definition_of(gone).is_none()
                && let Some(key) = self.arena.component_key(gone)
            {
                let _ = self.arena.undefine_component(key);
            }
        }
        for definition in definitions {
            let name = definition.name.clone();
            if self.arena.definition_of(&name).is_some() {
                problems.push(format!(
                    "{name}: the project definition overrides the scene's ComponentDefinition at runtime"
                ));
                continue;
            }
            let same = self
                .arena
                .component_key(&name)
                .and_then(|key| self.arena.components().definition(key))
                .is_some_and(|known| **known == definition);
            if !same && let Err(error) = self.arena.define_component(definition) {
                problems.push(format!("{name}: {error}"));
            }
        }
        self.revision += 1;
        problems
    }

    pub fn package_of_component(&self, name: &str) -> Option<&str> {
        self.package_components
            .iter()
            .find(|(component, _)| component == name)
            .map(|(_, package)| package.as_str())
    }

    pub fn native_components(&self) -> &[String] {
        &self.native_components
    }

    pub fn core_defaults(&self) -> Vec<InstanceId> {
        core_scripts::pruned(&self.arena, self.root)
    }

    pub fn core_default_status(&self, id: InstanceId) -> Option<DefaultStatus> {
        core_scripts::default_status(&self.arena, self.root, id)
    }

    pub fn deleted_core_defaults(&self) -> Vec<DeletedDefault> {
        if !self.core_installed {
            return Vec::new();
        }
        core_scripts::deleted_defaults(&self.arena, self.root)
    }

    pub fn core_default_diff(&self, id: InstanceId) -> Option<DefaultDiff> {
        core_scripts::diff_against_default(&self.arena, self.root, id)
    }

    pub fn reset_core_default(&mut self, id: InstanceId) -> Result<()> {
        let root = self.root;
        self.edit("Reset to Engine Default", move |arena| {
            core_scripts::reset_to_default::<P>(arena, root, id)
        })
    }

    pub fn restore_core_default(&mut self, core_id: &str) -> Result<InstanceId> {
        let root = self.root;
        let core_id = core_id.to_owned();
        self.edit("Restore Engine Default", move |arena| {
            core_scripts::restore_default::<P>(arena, root, &core_id)
        })
    }

    pub fn to_astx_authored(&self) -> Result<Vec<u8>> {
        serialize::save_astx_excluding(&self.arena, &self.core_defaults()).with_context(|| {
            tr!(
                P,
                "document.labels.document_exceeds_serialization_size_limit"
            )
        })
    }

    pub fn set_scene_root(&mut self, unique_id: Option<u64>) {
        self.scene_root = unique_id;
    }

    pub fn scene_root(&self) -> Option<InstanceId> {
        self.arena.find_by_unique_id(self.scene_root?)
    }

    pub fn insert_destination(
        &self,
        class: ClassId,
        selection: Option<InstanceId>,
    ) -> Option<InstanceId> {
        crate::insert::destination_in_scene(&self.arena, class, selection, self.scene_root())
    }

    pub fn from_astx(bytes: &[u8]) -> Result<Self> {
        let arena = load_astx(bytes).map_err(|error| anyhow!(error))?;
        Self::from_arena(arena)
    }

    pub fn from_arena(mut arena: InstanceArena) -> Result<Self> {
        let root = find_root::<P>(&arena)?;
        asterune_game_core::layout::ensure_scene_ids(&mut arena);
        if let Some(world_root) = arena.find_first_child_of_class(root, ClassId::World, false) {
            world::settle_world_membership(&mut arena, world_root);
        }
        let watch = watch::Watch::new(&arena);
        Ok(Self {
            policy: std::marker::PhantomData,
            arena,
            root,
            core_installed: false,
            native_components: Vec::new(),
            package_components: Vec::new(),
            selection: Vec::new(),
            component_focus: Vec::new(),
            selection_writes: 0,
            history: Vec::new(),
            history_cursor: 0,
            steps_recorded: 0,
            snapshot: None,
            saved_cursor: Some(0),
            external_moved: None,
            batch: None,
            batch_serial: 0,
            transform_gesture: None,
            clipboard: Vec::new(),
            component_clipboard: Vec::new(),
            component_clipboard_revision: 0,
            revision: 0,
            load_token: instance::fresh_unique_id(),
            staged_ids: None,
            definition_log: Vec::new(),
            definitions_said: Default::default(),
            watch,
            terrain_stroke: None,
            locked: None,
            collaborate: None,
            foliage_stroke: None,
            change_log: Default::default(),
            prints: None,
            rebuild_mark: None,
            rebuild_changes: None,
            preview: None,
            previewing: false,
            preview_serial: 0,
            preview_end: None,
            scene_root: None,
        })
        .map(|mut document| {
            document.sync_definitions();
            document.sync_ground();
            document.arena.drain_events();
            document
        })
    }

    fn sync_definitions(&mut self) {
        if !self.watch.take_definitions_changed(&self.arena) {
            return;
        }
        for message in self.arena.sync_component_definitions() {
            if self.definitions_said.insert(message.text.clone()) {
                self.definition_log.push(message);
            }
        }
    }

    pub fn take_definition_messages(&mut self) -> Vec<DefinitionMessage> {
        std::mem::take(&mut self.definition_log)
    }

    pub fn staged_id(&self, live: InstanceId) -> Option<InstanceId> {
        match &self.staged_ids {
            Some(ids) => ids.get(&live).copied(),
            None => Some(live),
        }
    }

    pub fn adopt_unique_ids(&mut self, ids: &[(InstanceId, u64)]) {
        let mut adopted = false;
        for (id, unique) in ids {
            if self
                .arena
                .get(*id)
                .is_some_and(|node| node.unique_id.is_none())
            {
                let _ = self.arena.set_unique_id(*id, Some(*unique));
                adopted = true;
            }
        }
        if adopted {
            self.snapshot = None;
        }
    }

    pub fn load_token(&self) -> u64 {
        self.load_token
    }

    pub fn revision(&self) -> u64 {
        self.revision
    }

    pub fn arena(&self) -> &InstanceArena {
        &self.arena
    }

    pub fn shared_arena(&self) -> Option<Arc<InstanceArena>> {
        let snapshot = self.snapshot.as_ref()?;
        (snapshot.arena.mutation_mark() == self.arena.mutation_mark()
            && snapshot.arena.topology_revision() == self.arena.topology_revision()
            && snapshot.arena.next_id() == self.arena.next_id())
        .then(|| Arc::clone(&snapshot.arena))
    }

    pub fn root(&self) -> InstanceId {
        self.root
    }

    pub fn selection(&self) -> impl ExactSizeIterator<Item = InstanceId> + '_ {
        self.selection.iter().copied()
    }

    pub fn primary(&self) -> Option<InstanceId> {
        self.selection.first().copied()
    }

    pub fn set_selection(&mut self, ids: impl IntoIterator<Item = InstanceId>) {
        self.component_focus.clear();
        let mut seen = BTreeSet::new();
        self.selection = ids
            .into_iter()
            .filter(|id| self.arena.get(*id).is_some() && seen.insert(*id))
            .collect();
        self.sync_selection_service();
    }

    pub fn focus_components(&mut self, rows: Vec<(InstanceId, String)>, targets: &[InstanceId]) {
        self.set_selection(
            rows.iter()
                .map(|(id, _)| *id)
                .chain(targets.iter().copied()),
        );
        self.component_focus = rows
            .into_iter()
            .filter(|(id, name)| self.has_named_component(*id, name))
            .collect();
    }

    pub fn component_focus(&self) -> &[(InstanceId, String)] {
        &self.component_focus
    }

    pub fn clear_selection(&mut self) {
        self.component_focus.clear();
        self.selection.clear();
        self.sync_selection_service();
    }

    pub fn to_astx(&self) -> Result<Vec<u8>> {
        save_astx(&self.arena).with_context(|| {
            tr!(
                P,
                "document.labels.document_exceeds_serialization_size_limit"
            )
        })
    }

    fn prune_selection(&mut self) {
        self.selection.retain(|id| self.arena.get(*id).is_some());
        self.sync_selection_service();
    }

    fn sync_selection_service(&mut self) {
        let Some(service) = self
            .arena
            .iter()
            .find(|node| node.class == ClassId::Selection)
            .map(|node| node.id)
        else {
            return;
        };
        let current = matches!(
            self.arena.get(service).map(|node| &node.component),
            Some(InstanceComponent::SelectionService(selection)) if selection.selected == self.selection
        );
        if !current {
            let before = self.arena.global_mutation_revision();
            if let Some(node) = self.arena.get_mut(service)
                && let InstanceComponent::SelectionService(selection) = &mut node.component
            {
                selection.selected = self.selection.clone();
            }
            let moved = self.arena.global_mutation_revision().wrapping_sub(before);
            self.selection_writes = self.selection_writes.wrapping_add(moved);
        }
    }

    pub fn content_revision(&self) -> u64 {
        self.arena
            .global_mutation_revision()
            .wrapping_sub(self.selection_writes)
    }
}

fn validate_scalar<P: Policy>(value: f32, name: &str) -> Result<f32> {
    if !value.is_finite() {
        return Err(anyhow!(
            "{}",
            tr!(P, "document.errors.name_must_finite", name = name)
        ));
    }
    Ok(value)
}

fn clone_subtree_remapped<P: Policy>(
    arena: &mut InstanceArena,
    id: InstanceId,
) -> Result<InstanceId> {
    let source_ids = std::iter::once(id)
        .chain(arena.descendants(id))
        .collect::<Vec<_>>();
    let clone = arena.clone_instance(id).map_err(|error| {
        anyhow!(
            "{}",
            tr!(
                P,
                "document.actions.copy_failed_error",
                error = format!("{:?}", error)
            )
        )
    })?;
    let clone_ids = std::iter::once(clone)
        .chain(arena.descendants(clone))
        .collect::<Vec<_>>();
    let id_map = source_ids
        .into_iter()
        .zip(clone_ids.iter().copied())
        .collect::<BTreeMap<_, _>>();
    for clone_id in clone_ids {
        if let Some(node) = arena.get_mut(clone_id) {
            remap_supported_references(&mut node.component, &id_map);
        }
    }
    Ok(clone)
}

fn name_inserted<P: Policy>(
    arena: &mut InstanceArena,
    parent: InstanceId,
    inserted: InstanceId,
    source: &str,
) -> anyhow::Result<()> {
    let name = unique_sibling_name(arena, Some(parent), inserted, source);
    arena.set_name(inserted, name).map_err(|error| {
        anyhow::anyhow!(
            "{}",
            tr!(
                P,
                "document.errors.failed_name_inserted_instance_error",
                error = format!("{:?}", error)
            )
        )
    })
}

fn parent_inserted_error<P: Policy>(error: impl std::fmt::Debug) -> anyhow::Error {
    anyhow::anyhow!(
        "{}",
        tr!(
            P,
            "document.errors.failed_parent_inserted_instance_error",
            error = format!("{:?}", error)
        )
    )
}

fn unique_sibling_name(
    arena: &InstanceArena,
    parent: Option<InstanceId>,
    except: InstanceId,
    source: &str,
) -> String {
    let taken = arena
        .iter()
        .filter(|node| node.parent == parent && node.id != except)
        .map(|node| node.name.as_str())
        .collect::<BTreeSet<_>>();
    if !taken.contains(source) {
        return source.to_owned();
    }
    (2..)
        .map(|index| format!("{source} {index}"))
        .find(|name| !taken.contains(name.as_str()))
        .unwrap()
}

fn unique_copy_name(arena: &InstanceArena, parent: Option<InstanceId>, source: &str) -> String {
    let sibling_names = arena
        .iter()
        .filter(|node| node.parent == parent)
        .map(|node| node.name.as_str())
        .collect::<BTreeSet<_>>();
    let base = format!("{source} Copy");
    if !sibling_names.contains(base.as_str()) {
        return base;
    }
    (2..)
        .map(|index| format!("{source} Copy {index}"))
        .find(|name| !sibling_names.contains(name.as_str()))
        .unwrap()
}

fn remap_supported_references(
    component: &mut InstanceComponent,
    ids: &BTreeMap<InstanceId, InstanceId>,
) {
    instance::remap_instance_refs(component, |id| Some(ids.get(&id).copied().unwrap_or(id)));
}

fn clear_supported_references_to(arena: &mut InstanceArena, destroyed: &BTreeSet<InstanceId>) {
    let live = arena.iter().map(|node| node.id).collect::<Vec<_>>();
    for id in live {
        let names_destroyed = arena.get(id).is_some_and(|node| {
            let mut component = node.component.clone();
            let mut found = false;
            instance::visit_instance_refs(&mut component, |id| found |= destroyed.contains(id));
            found
        });
        if names_destroyed && let Some(node) = arena.get_mut(id) {
            instance::remap_instance_refs(&mut node.component, |id| {
                (!destroyed.contains(&id)).then_some(id)
            });
        }
    }
}

fn validate_vec3<P: Policy>(value: [f32; 3], name: &str) -> Result<()> {
    for axis in value {
        validate_scalar::<P>(axis, name)?;
    }
    Ok(())
}

fn find_root<P: Policy>(arena: &InstanceArena) -> Result<InstanceId> {
    let mut roots = arena
        .iter()
        .filter(|node| node.class == ClassId::DataModel && node.parent.is_none());
    let root = roots
        .next()
        .ok_or_else(|| anyhow!("{}", tr!(P, "document.messages.place_no_data_model_root")))?
        .id;
    if roots.next().is_some() {
        return Err(anyhow!(
            "{}",
            tr!(P, "document.messages.place_multiple_data_model_roots")
        ));
    }
    Ok(root)
}

#[cfg(test)]
mod tests;
