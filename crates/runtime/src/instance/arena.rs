mod copies;
mod environment;
mod gui;
mod identity;
mod invariants;
mod journal;
mod metadata;
mod nodes;
mod objects;
mod tree;

pub(crate) use metadata::Census;
pub use objects::BuiltinError;

use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::sync::atomic::{AtomicU32, AtomicU64, Ordering};
use std::sync::{Arc, PoisonError, RwLock, RwLockReadGuard, RwLockWriteGuard};

use super::guid::fresh_unique_id;
use super::{
    ClassId, ComponentData, Guid, GuidGenerator, InstanceComponent, InstanceEvent,
    InstanceEventKind, InstanceId,
};
use crate::gui::{
    GuiLayerComponent, GuiLayoutComponent, GuiLayoutKind, GuiLayoutMemo, GuiObjectComponent,
};
use crate::instance::object::ComponentKind;
use crate::instance::refs;
use crate::phase;
use crate::reflection::{AttributeValue, Variant};
use crate::{api, reflection};

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
#[repr(usize)]
pub enum ComponentClass {
    VisualEffect,
    PhysicsBinding,
    Explosion,
    Sound,
    FaceAppearance,
    Gui,
    Camera,
    Definition,
    RigControl,
    Pathfinding,
    ShaderEffect,
    Foliage,
    Object,
    Environment,
    Volume,
}

#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct TopologyChanges {
    pub moved: Vec<InstanceId>,
    pub overflowed: bool,
}

const TOPOLOGY_JOURNAL_LIMIT: usize = 65_536;

fn is_animation_data(component: &InstanceComponent) -> bool {
    matches!(
        component,
        InstanceComponent::KeyframeSequence(_)
            | InstanceComponent::Keyframe(_)
            | InstanceComponent::Pose(_)
            | InstanceComponent::KeyframeMarker(_)
            | InstanceComponent::AnimationGraph(_)
            | InstanceComponent::RetargetProfile(_)
    )
}

pub(super) fn is_scene_effect(component: &InstanceComponent) -> bool {
    matches!(
        component,
        InstanceComponent::LightingScenario(_) | InstanceComponent::MaterialVariant(_)
    )
}

#[derive(Clone, Copy)]
pub(super) struct Indexed {
    class: Option<ComponentClass>,
    scene_effect: bool,
    kinds: u128,
    environment: bool,
}

const _: () = assert!(ComponentKind::COUNT <= u128::BITS as usize);

impl Indexed {
    pub(super) fn of(node: &InstanceNode) -> Self {
        let kinds = match &node.component {
            InstanceComponent::Object(object) => object
                .kinds()
                .fold(0, |kinds, kind| kinds | 1u128 << kind.index()),
            _ => 0,
        };
        Self {
            class: ComponentClass::of_node(node.class, &node.component),
            scene_effect: is_scene_effect(&node.component),
            kinds,
            environment: matches!(
                node.component,
                InstanceComponent::Environment(_)
                    | InstanceComponent::Camera(_)
                    | InstanceComponent::LightingScenario(_)
            ),
        }
    }
}

const INDEX_EDITS: u32 = 16;

const INLINE_INDEX_LIMIT: usize = 2 * nodes::CHUNK;

fn join_index_chunks<const N: usize>(chunks: Vec<[Vec<InstanceId>; N]>) -> [Vec<InstanceId>; N] {
    let mut groups: [Vec<_>; N] = std::array::from_fn(|kind| {
        Vec::with_capacity(chunks.iter().map(|chunk| chunk[kind].len()).sum())
    });
    for chunk in chunks {
        for (into, from) in groups.iter_mut().zip(chunk) {
            if !from.is_empty() {
                into.extend(from);
            }
        }
    }
    groups
}

pub(super) const CLIENT_IDS: InstanceId = 1 << 52;

#[inline]
fn slot_in(
    nodes: &nodes::NodeTable,
    slots: &super::chunk::SlotMap,
    id: InstanceId,
) -> Option<usize> {
    if let Some(slot) = slots.get(id) {
        return Some(slot as usize);
    }
    let natural = (id as usize).wrapping_sub(1);
    let node = nodes.get(natural)?.as_deref()?;
    (node.id == id).then_some(natural)
}

impl ComponentClass {
    pub const COUNT: usize = 17;

    pub fn of_node(class: ClassId, component: &InstanceComponent) -> Option<Self> {
        if class == ClassId::ComponentDefinition {
            return Some(Self::Definition);
        }
        Self::of(component)
    }

    fn of(component: &InstanceComponent) -> Option<Self> {
        match component {
            InstanceComponent::Object(_) => Some(Self::Object),
            InstanceComponent::Light(_)
            | InstanceComponent::Particle(_)
            | InstanceComponent::LightingScenario(_)
            | InstanceComponent::MaterialVariant(_)
            | InstanceComponent::Beam(_)
            | InstanceComponent::Trail(_) => Some(Self::VisualEffect),
            InstanceComponent::Joint(_)
            | InstanceComponent::Constraint(_)
            | InstanceComponent::PartLink(_) => Some(Self::PhysicsBinding),
            InstanceComponent::Explosion(_) => Some(Self::Explosion),
            InstanceComponent::Sound(_) | InstanceComponent::SoundGroup(_) => Some(Self::Sound),
            InstanceComponent::FaceAppearance(_) => Some(Self::FaceAppearance),
            InstanceComponent::GuiLayer(_) | InstanceComponent::GuiObject(_) => Some(Self::Gui),
            InstanceComponent::Camera(_) => Some(Self::Camera),
            InstanceComponent::Environment(_) => Some(Self::Environment),
            InstanceComponent::RigControl(_) => Some(Self::RigControl),
            InstanceComponent::Pathfinding(_) => Some(Self::Pathfinding),
            InstanceComponent::ShaderEffect(_) | InstanceComponent::ShaderSource(_) => {
                Some(Self::ShaderEffect)
            }
            InstanceComponent::Foliage(_) => Some(Self::Foliage),
            _ => None,
        }
    }
}

#[derive(Clone, Debug)]
pub struct InstanceNode {
    pub id: InstanceId,
    pub class: ClassId,
    pub name: String,
    pub archivable: bool,
    pub parent: Option<InstanceId>,
    pub children: Vec<InstanceId>,
    pub destroyed: bool,
    pub component: InstanceComponent,
    pub guid: Guid,
    pub unique_id: Option<u64>,
    pub scene: Option<Box<crate::scene::SceneLink>>,
    pub parent_locked: bool,
    pub editor_locked: bool,
    pub origin: InstanceOrigin,
    pub attributes: BTreeMap<String, Variant>,
    pub tags: BTreeSet<String>,
    mutation_revision: Revision,
}

#[derive(Debug, Default)]
struct Revision(AtomicU64);

impl Revision {
    fn new(value: u64) -> Self {
        Self(AtomicU64::new(value))
    }

    #[inline]
    fn get(&self) -> u64 {
        self.0.load(Ordering::Relaxed)
    }

    #[inline]
    fn set(&self, value: u64) {
        self.0.store(value, Ordering::Relaxed);
    }
}

impl Clone for Revision {
    fn clone(&self) -> Self {
        Self::new(self.get())
    }
}

#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct ArenaDifferences {
    pub written: Vec<InstanceId>,
    pub only_here: Vec<InstanceId>,
    pub only_there: Vec<InstanceId>,
}

impl ArenaDifferences {
    pub fn is_empty(&self) -> bool {
        self.written.is_empty() && self.only_here.is_empty() && self.only_there.is_empty()
    }

    pub fn len(&self) -> usize {
        self.written.len() + self.only_here.len() + self.only_there.len()
    }

    pub fn ids(&self) -> impl Iterator<Item = InstanceId> + '_ {
        self.written
            .iter()
            .chain(&self.only_here)
            .chain(&self.only_there)
            .copied()
    }
}

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub enum InstanceOrigin {
    #[default]
    Authored,
    EngineDefault,
    ToolTrusted,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum SaveFilter {
    SaveWorld,
    SaveGame,
    SaveAll,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum AncestorQuery<'a> {
    Named(&'a str),
    OfClass(&'a str),
    WhichIsA(&'a str),
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum ArenaError {
    Missing,
    ParentDestroyed,
    Cycle,
    ParentLocked,
    InvalidParent,
    InvalidAttributeName,
    InvalidAttributeValue,
    InvalidTagName,
    NotArchivable,
    DuplicateId,
}

impl std::fmt::Display for ArenaError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(match self {
            Self::Missing => "the instance no longer exists",
            Self::ParentDestroyed => "the new parent is destroyed",
            Self::Cycle => "an instance cannot be made a descendant of itself",
            Self::ParentLocked => "the instance's parent is locked",
            Self::InvalidParent => "the instance cannot be parented there",
            Self::InvalidAttributeName => "not a valid attribute name",
            Self::InvalidAttributeValue => "not a value an attribute can hold",
            Self::InvalidTagName => "not a valid tag name",
            Self::NotArchivable => "the instance is not Archivable and cannot be cloned",
            Self::DuplicateId => "the arena already holds an instance with that id",
        })
    }
}

impl std::error::Error for ArenaError {}

#[derive(Clone, Copy, Debug)]
pub struct ArenaCheckpoint {
    next_id: InstanceId,
    events: usize,
    focus_requests: usize,
}

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub enum ExternalRefs {
    #[default]
    Clear,
    Resolve,
}

fn next_identity() -> u64 {
    static NEXT: AtomicU64 = AtomicU64::new(1);
    NEXT.fetch_add(1, Ordering::Relaxed)
}

pub struct InstanceArena {
    pub(super) nodes: nodes::NodeTable,
    vacant: super::chunk::Stack<u32>,
    slots: super::chunk::SlotMap,
    next_id: InstanceId,
    events: Vec<InstanceEvent>,
    topology_revision: u64,
    gui_topology_revision: u64,
    mutation_revision: u64,
    class_revision: [u64; ComponentClass::COUNT],
    class_topology_revision: [u64; ComponentClass::COUNT],
    builtin_topology_revision: u64,
    scene_effect_revision: u64,
    collision_revision: u64,
    animation_revision: u64,
    guids: GuidGenerator,
    tag_index: BTreeMap<String, BTreeSet<InstanceId>>,
    tag_revision: u64,
    metadata_journal: Option<Vec<InstanceId>>,
    topology_journal: Option<TopologyChanges>,
    pub(super) components: super::ecs::ComponentStore,
    unique_ids: super::chunk::IdMap<InstanceId>,
    destroyed_count: usize,
    doomed: Vec<InstanceId>,
    reclaimable: Vec<InstanceId>,
    lifecycle_subject: Option<InstanceId>,
    component_index: RwLock<[Arc<Vec<InstanceId>>; ComponentClass::COUNT]>,
    component_index_revisions: [AtomicU64; ComponentClass::COUNT],
    index_edits: AtomicU32,
    focus_requests: Vec<(InstanceId, i8)>,
    gui_layouts: RwLock<GuiLayoutMemo>,
    identity: u64,
    gui_write_trace: Option<HashMap<InstanceId, u32>>,
    system_fonts: bool,
    pub(super) poses: crate::instance::object::PoseTable,
    pub(super) builtin_log: objects::ComponentLog,
    builtin_stamps: u64,
    motion_writes: u64,
    builtin_index: RwLock<[Arc<Vec<InstanceId>>; ComponentKind::COUNT]>,
    builtin_index_revision: AtomicU64,
    frames_to_convert: Vec<InstanceId>,
}

impl Default for InstanceArena {
    fn default() -> Self {
        Self::new()
    }
}

#[derive(Clone, Copy, Default)]
pub struct IdHasher(u64);

impl std::hash::Hasher for IdHasher {
    #[inline]
    fn finish(&self) -> u64 {
        self.0
    }
    #[inline]
    fn write(&mut self, bytes: &[u8]) {
        for byte in bytes {
            self.write_u64(u64::from(*byte));
        }
    }
    #[inline]
    fn write_u64(&mut self, value: u64) {
        self.0 = (self.0 ^ value).wrapping_mul(0x9E37_79B9_7F4A_7C15);
    }
    #[inline]
    fn write_u32(&mut self, value: u32) {
        self.write_u64(u64::from(value));
    }
    #[inline]
    fn write_usize(&mut self, value: usize) {
        self.write_u64(value as u64);
    }
}

pub type BuildIdHasher = std::hash::BuildHasherDefault<IdHasher>;

fn read<T>(lock: &RwLock<T>) -> RwLockReadGuard<'_, T> {
    lock.read().unwrap_or_else(|poisoned| poisoned.into_inner())
}

fn write<T>(lock: &RwLock<T>) -> RwLockWriteGuard<'_, T> {
    lock.write()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
}

pub(crate) struct LoadedNode {
    pub id: InstanceId,
    pub frame_in_world: Option<bool>,
    pub class: ClassId,
    pub name: String,
    pub component: InstanceComponent,
    pub archivable: bool,
    pub locked: bool,
    pub unique_id: Option<u64>,
    pub scene: Option<Box<crate::scene::SceneLink>>,
    pub attributes: BTreeMap<String, Variant>,
}

impl InstanceNode {
    pub fn data<T: ComponentData>(&self) -> Option<&T> {
        T::of(&self.component)
    }

    pub fn mutation_revision(&self) -> u64 {
        self.mutation_revision.get()
    }

    pub fn gui_layer(&self) -> Option<&GuiLayerComponent> {
        match &self.component {
            InstanceComponent::GuiLayer(layer) => Some(layer),
            _ => None,
        }
    }

    pub fn gui_layer_mut(&mut self) -> Option<&mut GuiLayerComponent> {
        match &mut self.component {
            InstanceComponent::GuiLayer(layer) => Some(layer),
            _ => None,
        }
    }
}

impl InstanceArena {
    pub fn new() -> Self {
        Self {
            nodes: nodes::NodeTable::default(),
            vacant: Default::default(),
            slots: Default::default(),
            next_id: 1,
            events: Vec::new(),
            topology_revision: 0,
            gui_topology_revision: 0,
            mutation_revision: 0,
            class_revision: [0; ComponentClass::COUNT],
            class_topology_revision: [0; ComponentClass::COUNT],
            builtin_topology_revision: 0,
            scene_effect_revision: 0,
            collision_revision: 0,
            animation_revision: 0,
            guids: GuidGenerator::new(),
            tag_index: BTreeMap::new(),
            tag_revision: 0,
            metadata_journal: None,
            topology_journal: None,
            components: super::ecs::ComponentStore::new(),
            unique_ids: Default::default(),
            component_index: RwLock::new(std::array::from_fn(|_| Arc::new(Vec::new()))),
            component_index_revisions: std::array::from_fn(|_| AtomicU64::new(u64::MAX)),
            index_edits: AtomicU32::new(0),
            destroyed_count: 0,
            doomed: Vec::new(),
            reclaimable: Vec::new(),
            lifecycle_subject: None,
            focus_requests: Vec::new(),
            gui_layouts: RwLock::new(GuiLayoutMemo::default()),
            identity: next_identity(),
            gui_write_trace: None,
            system_fonts: false,
            poses: Default::default(),
            builtin_log: objects::ComponentLog::starting_at(0),
            builtin_stamps: 0,
            motion_writes: 0,
            builtin_index: RwLock::new(std::array::from_fn(|_| Arc::new(Vec::new()))),
            builtin_index_revision: AtomicU64::new(u64::MAX),
            frames_to_convert: Vec::new(),
        }
    }

    /// Lets text made from now on use the operating system's fonts while they are switched on.
    pub fn use_system_fonts(&mut self) {
        self.system_fonts = true;
    }

    pub fn uses_system_fonts(&self) -> bool {
        self.system_fonts
    }

    pub fn share(&self) -> InstanceArena {
        Self {
            nodes: self.nodes.clone(),
            vacant: self.vacant.clone(),
            slots: self.slots.clone(),
            next_id: self.next_id,
            events: Vec::new(),
            topology_revision: self.topology_revision,
            gui_topology_revision: self.gui_topology_revision,
            mutation_revision: self.mutation_revision,
            class_revision: self.class_revision,
            class_topology_revision: self.class_topology_revision,
            builtin_topology_revision: self.builtin_topology_revision,
            scene_effect_revision: self.scene_effect_revision,
            collision_revision: self.collision_revision,
            animation_revision: self.animation_revision,
            guids: self.guids.clone(),
            tag_index: self.tag_index.clone(),
            tag_revision: self.tag_revision,
            metadata_journal: None,
            topology_journal: None,
            components: self.components.share(),
            unique_ids: self.unique_ids.clone(),
            destroyed_count: self.destroyed_count,
            doomed: self.doomed.clone(),
            reclaimable: self.reclaimable.clone(),
            lifecycle_subject: None,
            component_index: RwLock::new(read(&self.component_index).clone()),
            component_index_revisions: std::array::from_fn(|index| {
                AtomicU64::new(self.component_index_revisions[index].load(Ordering::Acquire))
            }),
            index_edits: AtomicU32::new(0),
            focus_requests: Vec::new(),
            gui_layouts: RwLock::new(Default::default()),
            identity: next_identity(),
            gui_write_trace: None,
            system_fonts: self.system_fonts,
            poses: self.poses.share(),
            builtin_log: objects::ComponentLog::starting_at(self.mutation_revision),
            builtin_stamps: self.builtin_stamps,
            motion_writes: self.motion_writes,
            builtin_index: RwLock::new(read(&self.builtin_index).clone()),
            builtin_index_revision: AtomicU64::new(
                self.builtin_index_revision.load(Ordering::Acquire),
            ),
            frames_to_convert: Vec::new(),
        }
    }

    pub fn shares_node(&self, other: &InstanceArena, id: InstanceId) -> bool {
        match (self.shared_node(id), other.shared_node(id)) {
            (Some(mine), Some(theirs)) => Arc::ptr_eq(mine, theirs),
            (None, None) => true,
            _ => false,
        }
    }

    pub fn shares_nodes_with(&self, other: &InstanceArena) -> bool {
        let length = self.nodes.len().min(other.nodes.len());
        (0..length.div_ceil(nodes::CHUNK)).any(|chunk| self.nodes.shares_chunk(&other.nodes, chunk))
            || (0..length).any(|slot| {
                matches!(
                    (self.nodes.get(slot).and_then(Option::as_ref), other.nodes.get(slot).and_then(Option::as_ref)),
                    (Some(mine), Some(theirs)) if Arc::ptr_eq(mine, theirs)
                )
            })
    }

    pub fn same_node(&self, other: &InstanceArena, id: InstanceId) -> bool {
        match (self.shared_node(id), other.shared_node(id)) {
            (Some(mine), Some(theirs)) => Arc::ptr_eq(mine, theirs),
            _ => false,
        }
    }

    fn shared_node(&self, id: InstanceId) -> Option<&Arc<InstanceNode>> {
        self.nodes
            .get(self.slot_of(id)?)?
            .as_ref()
            .filter(|node| !node.destroyed)
    }

    pub fn differences(&self, other: &InstanceArena) -> ArenaDifferences {
        type Recent = Vec<(nodes::TableMark, nodes::TableMark, ArenaDifferences)>;
        thread_local! {
            static RECENT: std::cell::RefCell<Recent> = const { std::cell::RefCell::new(Vec::new()) };
        }
        let known = RECENT.with(|recent| {
            recent.borrow().iter().find_map(|(here, there, found)| {
                (self.nodes.is(here) && other.nodes.is(there)).then(|| found.clone())
            })
        });
        if let Some(found) = known {
            return found;
        }
        let found = self.differences_scanned(other);
        RECENT.with(|recent| {
            let mut recent = recent.borrow_mut();
            if recent.len() >= 4 {
                recent.remove(0);
            }
            recent.push((self.nodes.mark(), other.nodes.mark(), found.clone()));
        });
        found
    }

    fn differences_scanned(&self, other: &InstanceArena) -> ArenaDifferences {
        let mut differences = ArenaDifferences::default();
        let mut skip_to = 0;
        let length = self.nodes.len().max(other.nodes.len());
        for slot in 0..length {
            if slot % nodes::CHUNK == 0
                && self.nodes.shares_chunk(&other.nodes, slot / nodes::CHUNK)
            {
                let end = (slot + nodes::CHUNK).min(length);
                if self.nodes.len() >= end && other.nodes.len() >= end {
                    skip_to = end;
                }
            }
            if slot < skip_to {
                continue;
            }
            let mine = self.nodes.get(slot).and_then(Option::as_ref);
            let theirs = other.nodes.get(slot).and_then(Option::as_ref);
            if let (Some(mine), Some(theirs)) = (mine, theirs)
                && Arc::ptr_eq(mine, theirs)
            {
                continue;
            }
            if let Some(node) = mine
                && !node.destroyed
            {
                match other.shared_node(node.id) {
                    Some(theirs) if Arc::ptr_eq(node, theirs) => {}
                    Some(_) => differences.written.push(node.id),
                    None => differences.only_here.push(node.id),
                }
            }
            if let Some(node) = theirs
                && !node.destroyed
                && self.shared_node(node.id).is_none()
            {
                differences.only_there.push(node.id);
            }
        }
        differences
    }

    pub fn node_handle(&self, id: InstanceId) -> Option<Arc<InstanceNode>> {
        self.shared_node(id).cloned()
    }

    fn fresh_node(
        &mut self,
        id: InstanceId,
        class: ClassId,
        name: String,
        component: InstanceComponent,
    ) -> InstanceNode {
        let component = match (class, component) {
            (ClassId::Object, InstanceComponent::None) => {
                InstanceComponent::Object(Default::default())
            }
            (_, mut component) => {
                if self.system_fonts
                    && let InstanceComponent::GuiObject(gui) = &mut component
                    && let Some(text) = &mut gui.text
                {
                    text.system_font = true;
                }
                component
            }
        };
        InstanceNode {
            id,
            class,
            name,
            archivable: true,
            parent: None,
            children: Vec::new(),
            destroyed: false,
            component,
            guid: self.guids.allocate(),
            unique_id: None,
            scene: None,
            parent_locked: false,
            editor_locked: false,
            origin: InstanceOrigin::Authored,
            attributes: BTreeMap::new(),
            tags: BTreeSet::new(),
            mutation_revision: Revision::new(self.mutation_revision),
        }
    }

    pub fn allocate(
        &mut self,
        class: ClassId,
        name: impl Into<String>,
        component: InstanceComponent,
    ) -> InstanceId {
        phase::note_datamodel_write(class.name());
        let id = self.next_id;
        self.next_id += 1;
        let node = self.fresh_node(id, class, name.into(), component);
        let indexed = Indexed::of(&node);
        self.put(node)
            .expect("an id past every id ever issued is free");
        self.topology_revision = self.topology_revision.wrapping_add(1);
        self.note_node_inserted(id, indexed);
        self.note_animation_topology(id);
        self.note_new_shader(indexed.class);
        id
    }

    pub(super) fn note_node_inserted(&mut self, id: InstanceId, indexed: Indexed) {
        self.edit_indexes(id, indexed, true);
    }

    pub(super) fn note_node_destroyed(&mut self, id: InstanceId, indexed: Indexed) {
        self.edit_indexes(id, indexed, false);
    }

    fn edit_indexes(&mut self, id: InstanceId, indexed: Indexed, insert: bool) {
        if indexed.scene_effect {
            self.scene_effect_revision = self.scene_effect_revision.wrapping_add(1);
        }
        let edits = self.index_edits.get_mut();
        *edits = edits.saturating_add(1);
        let in_place = *edits <= INDEX_EDITS;
        let (nodes, slots) = (&self.nodes, &self.slots);
        let edit = |ids: &mut Arc<Vec<InstanceId>>| {
            let slot = slot_in(nodes, slots, id);
            let at = ids.partition_point(|other| slot_in(nodes, slots, *other) < slot);
            let ids = Arc::make_mut(ids);
            if insert {
                ids.insert(at, id);
            } else if ids.get(at) == Some(&id) {
                ids.remove(at);
            }
        };
        if let Some(class) = indexed.class {
            let class = class as usize;
            let before = self.class_topology_revision[class];
            let after = before.wrapping_add(1);
            self.class_topology_revision[class] = after;
            let held = self.component_index_revisions[class].get_mut();
            if in_place && *held == before {
                let index = self.component_index.get_mut();
                edit(&mut index.unwrap_or_else(PoisonError::into_inner)[class]);
                *held = after;
            }
        }
        if indexed.kinds == 0 && !indexed.environment {
            return;
        }
        let before = self.builtin_topology_revision;
        let after = before.wrapping_add(1);
        self.builtin_topology_revision = after;
        let held = self.builtin_index_revision.get_mut();
        if in_place && !indexed.environment && *held == before {
            let index = self.builtin_index.get_mut();
            let index = index.unwrap_or_else(PoisonError::into_inner);
            for (kind, ids) in index.iter_mut().enumerate() {
                if indexed.kinds & 1 << kind != 0 {
                    edit(ids);
                }
            }
            *held = after;
        }
    }

    pub(super) fn note_index_read(&self) {
        if self.index_edits.load(Ordering::Relaxed) != 0 {
            self.index_edits.store(0, Ordering::Relaxed);
        }
    }

    pub(super) fn bump_all_class_topologies(&mut self) {
        for rev in &mut self.class_topology_revision {
            *rev = rev.wrapping_add(1);
        }
        self.builtin_topology_revision = self.builtin_topology_revision.wrapping_add(1);
        self.scene_effect_revision = self.scene_effect_revision.wrapping_add(1);
    }

    fn note_new_shader(&mut self, class: Option<ComponentClass>) {
        if class == Some(ComponentClass::ShaderEffect) {
            self.mutation_revision = self.mutation_revision.wrapping_add(1);
            self.class_revision[ComponentClass::ShaderEffect as usize] = self.mutation_revision;
        }
    }

    pub fn insert_with_id(
        &mut self,
        id: InstanceId,
        class: ClassId,
        name: impl Into<String>,
        component: InstanceComponent,
    ) -> Result<(), ArenaError> {
        if self.slot_of(id).is_some() {
            return Err(ArenaError::DuplicateId);
        }
        self.next_id = self.next_id.max(id.saturating_add(1));
        let node = self.fresh_node(id, class, name.into(), component);
        let indexed = Indexed::of(&node);
        self.put(node)?;
        self.topology_revision = self.topology_revision.wrapping_add(1);
        self.note_node_inserted(id, indexed);
        self.note_animation_topology(id);
        self.note_new_shader(indexed.class);
        Ok(())
    }

    pub(crate) fn insert_loaded(&mut self, loaded: Vec<LoadedNode>) -> Result<(), InstanceId> {
        use rayon::prelude::*;
        let (scope, first_guid) = self.guids.reserve(loaded.len() as u64);
        let revision = self.mutation_revision;
        let nodes: Vec<(Arc<InstanceNode>, bool)> = loaded
            .into_par_iter()
            .enumerate()
            .with_min_len(256)
            .map(|(index, loaded)| {
                let component = loaded.component;
                let convert = match (&component, loaded.frame_in_world) {
                    (InstanceComponent::Object(object), Some(world)) => {
                        object.world_authoritative() != world
                    }
                    _ => false,
                };
                let node = Arc::new(InstanceNode {
                    id: loaded.id,
                    class: loaded.class,
                    name: loaded.name,
                    archivable: loaded.archivable,
                    parent: None,
                    children: Vec::new(),
                    destroyed: false,
                    component,
                    guid: super::guid::Guid {
                        scope: scope.clone(),
                        index: first_guid + index as u64,
                    },
                    unique_id: loaded.unique_id,
                    scene: loaded.scene,
                    parent_locked: false,
                    editor_locked: loaded.locked,
                    origin: InstanceOrigin::Authored,
                    attributes: loaded.attributes,
                    tags: BTreeSet::new(),
                    mutation_revision: Revision::new(revision),
                });
                (node, convert)
            })
            .collect();
        let (nodes, convert): (Vec<Arc<InstanceNode>>, Vec<bool>) = nodes.into_iter().unzip();
        self.frames_to_convert.extend(
            nodes
                .iter()
                .zip(&convert)
                .filter(|(_, convert)| **convert)
                .map(|(node, _)| node.id),
        );
        let top = nodes.iter().map(|node| node.id).max().unwrap_or(0);
        let natural_slots = self.nodes.is_empty()
            && top
                < (nodes.len() as InstanceId)
                    .saturating_mul(2)
                    .saturating_add(1024);
        if natural_slots {
            self.nodes.resize(top as usize);
        } else {
            self.nodes.reserve(nodes.len());
        }
        let mut shaders = false;
        for mut node in nodes {
            let id = node.id;
            if natural_slots {
                let slot = (id as usize).wrapping_sub(1);
                if id == 0 || self.nodes[slot].is_some() {
                    return Err(id);
                }
            } else if self.slot_of(id).is_some() {
                return Err(id);
            }
            if let Some(unique_id) = node.unique_id {
                if self.unique_ids.contains_key(&unique_id) {
                    Arc::get_mut(&mut node).expect("made here").unique_id = None;
                } else {
                    self.unique_ids.insert(unique_id, id);
                }
            }
            self.next_id = self.next_id.max(id.saturating_add(1));
            let object = matches!(node.component, InstanceComponent::Object(_));
            let animation = is_animation_data(&node.component);
            shaders |= matches!(node.component, InstanceComponent::ShaderSource(_));
            let natural = (id as usize).wrapping_sub(1);
            if natural_slots {
                self.nodes[natural] = Some(node);
            } else {
                let slot = match self.vacant.pop() {
                    Some(slot) => {
                        self.nodes[slot as usize] = Some(node);
                        slot as usize
                    }
                    None => {
                        self.nodes.push(Some(node));
                        self.nodes.len() - 1
                    }
                };
                if slot != natural {
                    self.slots.insert(id, slot as u32);
                }
            }
            if object {
                self.mutation_revision = self.mutation_revision.wrapping_add(1);
                let revision = self.mutation_revision;
                self.log_object_write_all(revision, id);
            }
            if animation {
                self.animation_revision = self.animation_revision.wrapping_add(1);
            }
        }
        if natural_slots {
            self.vacant.extend(
                (0..self.nodes.len())
                    .rev()
                    .filter(|slot| self.nodes[*slot].is_none())
                    .map(|slot| slot as u32),
            );
        }
        self.topology_revision = self.topology_revision.wrapping_add(1);
        self.bump_all_class_topologies();
        if shaders {
            self.note_new_shader(Some(ComponentClass::ShaderEffect));
        }
        Ok(())
    }

    fn put(&mut self, node: InstanceNode) -> Result<(), ArenaError> {
        let id = node.id;
        if self.slot_of(id).is_some() {
            return Err(ArenaError::DuplicateId);
        }
        let natural = (id as usize).wrapping_sub(1);
        let slot = match self.vacant.pop() {
            Some(slot) => {
                self.nodes[slot as usize] = Some(Arc::new(node));
                slot as usize
            }
            None => {
                self.nodes.push(Some(Arc::new(node)));
                self.nodes.len() - 1
            }
        };
        if slot != natural {
            self.slots.insert(id, slot as u32);
        }
        self.log_part_membership(id);
        Ok(())
    }

    #[inline]
    pub(super) fn slot_of(&self, id: InstanceId) -> Option<usize> {
        slot_in(&self.nodes, &self.slots, id)
    }

    #[inline]
    pub(super) fn node(&self, id: InstanceId) -> Option<&InstanceNode> {
        self.nodes.get(self.slot_of(id)?)?.as_deref()
    }

    #[inline]
    fn node_mut(&mut self, id: InstanceId) -> Option<&mut InstanceNode> {
        let slot = self.slot_of(id)?;
        self.nodes.get_mut(slot)?.as_mut().map(Arc::make_mut)
    }

    #[inline]
    pub(super) fn live(&self, id: InstanceId) -> Option<&InstanceNode> {
        self.node(id).filter(|node| !node.destroyed)
    }

    pub fn departed(&self, id: InstanceId) -> Option<&InstanceNode> {
        self.node(id).filter(|node| node.destroyed)
    }

    #[inline]
    pub fn get(&self, id: InstanceId) -> Option<&InstanceNode> {
        let node = self.node(id)?;
        if !node.destroyed || self.in_lifecycle_view(node) {
            Some(node)
        } else {
            None
        }
    }

    pub(super) fn in_lifecycle_view(&self, node: &InstanceNode) -> bool {
        let Some(subject) = self.lifecycle_subject else {
            return false;
        };
        let mut cursor = Some(node.id);
        while let Some(current) = cursor {
            if current == subject {
                return true;
            }
            cursor = self.node(current).and_then(|node| node.parent);
        }
        false
    }

    pub fn set_lifecycle_subject(&mut self, subject: Option<InstanceId>) -> Option<InstanceId> {
        std::mem::replace(&mut self.lifecycle_subject, subject)
    }

    pub fn get_including_destroyed(&self, id: InstanceId) -> Option<&InstanceNode> {
        self.node(id)
    }

    pub fn get_mut(&mut self, id: InstanceId) -> Option<&mut InstanceNode> {
        self.get_mut_with_gui_sizes(id, false)
    }

    pub fn component<T: ComponentData>(&self, id: InstanceId) -> Option<&T> {
        T::of(&self.get(id)?.component)
    }

    pub fn component_mut<T: ComponentData>(&mut self, id: InstanceId) -> Option<&mut T> {
        T::of_mut(&mut self.get_mut(id)?.component)
    }

    pub fn iter(&self) -> impl Iterator<Item = &InstanceNode> {
        self.nodes
            .iter()
            .flatten()
            .map(|node| &**node)
            .filter(|n| !n.destroyed)
    }

    pub fn len(&self) -> usize {
        self.nodes.len() - self.vacant.len() - self.destroyed_count
    }

    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }

    pub fn capacity(&self) -> usize {
        self.nodes.len()
    }

    pub fn tombstone_count(&self) -> usize {
        self.destroyed_count
    }

    pub fn component_ids(&self, class: ComponentClass) -> Arc<Vec<InstanceId>> {
        self.note_index_read();
        let index = class as usize;
        if self.component_index_revisions[index].load(Ordering::Acquire)
            == self.class_topology_revision[index]
        {
            return Arc::clone(&read(&self.component_index)[index]);
        }
        self.rebuild_stale_component_index();
        Arc::clone(&read(&self.component_index)[index])
    }

    fn rebuild_stale_component_index(&self) {
        let mut stale = [false; ComponentClass::COUNT];
        let mut any_stale = false;
        for (class_idx, flag) in stale.iter_mut().enumerate() {
            if self.component_index_revisions[class_idx].load(Ordering::Acquire)
                != self.class_topology_revision[class_idx]
            {
                *flag = true;
                any_stale = true;
            }
        }
        if !any_stale {
            return;
        }
        phase::note_cache_rebuild("the component index");
        use rayon::prelude::*;
        type Groups = [Vec<InstanceId>; ComponentClass::COUNT];
        let append = |groups: &mut Groups, chunk: &[nodes::Slot]| {
            for node in chunk.iter().flatten().filter(|node| !node.destroyed) {
                if let Some(class) = ComponentClass::of_node(node.class, &node.component)
                    && stale[class as usize]
                {
                    groups[class as usize].push(node.id);
                }
            }
        };
        let groups = if self.nodes.len() <= INLINE_INDEX_LIMIT {
            let mut groups = std::array::from_fn(|_| Vec::new());
            for slice in self.nodes.slices() {
                append(&mut groups, slice);
            }
            groups
        } else {
            let chunks: Vec<Groups> = self
                .nodes
                .par_slices()
                .map(|chunk| {
                    let mut groups = std::array::from_fn(|_| Vec::new());
                    append(&mut groups, chunk);
                    groups
                })
                .collect();
            join_index_chunks(chunks)
        };
        let mut index = write(&self.component_index);
        for (class, ids) in groups.into_iter().enumerate() {
            if stale[class] {
                index[class] = Arc::new(ids);
                self.component_index_revisions[class]
                    .store(self.class_topology_revision[class], Ordering::Release);
            }
        }
    }

    pub fn ids_where(&self, keep: impl Fn(&InstanceNode) -> bool + Sync) -> Vec<InstanceId> {
        use rayon::prelude::*;
        self.nodes
            .par_slices()
            .map(|chunk| {
                chunk
                    .iter()
                    .flatten()
                    .filter(|node| !node.destroyed && keep(node))
                    .map(|node| node.id)
                    .collect::<Vec<_>>()
            })
            .collect::<Vec<_>>()
            .concat()
    }

    pub fn warm_component_index(&self) {
        self.rebuild_stale_component_index();
        let _ = self.builtin_ids(ComponentKind::Movement);
    }
}

const _: () = {
    const fn assert_sync<T: Sync>() {}
    let _ = assert_sync::<InstanceArena>;
};

#[cfg(test)]
mod tests;
