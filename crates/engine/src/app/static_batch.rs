use std::rc::Rc;

use asterune_game_core::Drawable;
use asterune_game_core::baked_lighting::ProbeGridOrCube;
use asterune_game_core::enums::{MATERIAL_WATER, RENDER_LAYER_DEFAULT};
use asterune_game_core::instance::geometry::deform::SkinPose;
use asterune_game_core::instance::object::Shape;
use asterune_game_core::instance::{BakedGeometry, BuildIdHasher, RenderVertex};
use glam::{Quat, Vec3};

use crate::app::mesh_override::{
    CustomMeshRequest, MeshRenderOverride, block_geometry, part_custom_mesh, part_geometry,
    part_mesh_override, part_model_matrix,
};
use crate::app::presentation::geometry_sync::surface_geometry_key;
use crate::app::presentation::lod_sync::MODEL_LOD_IMPOSTOR;
use crate::app::presentation::surface_sync::{
    FarPart, SurfaceMapsRequest, part_far_look, part_surface_appearance,
};
use crate::app::state::EngineState;
use crate::mesh::{block_subdivisions, truss_size_key};
use crate::render::{
    BoundingSphere, Geometry, STATIC_CELL_SIZE, StaticBatchGroup, StaticCellInput, StaticInstance,
};

#[derive(Clone)]
pub(super) struct PartRenderState {
    pub(super) id: u64,
    pub(super) revision: u64,
    pub(super) visual_revision: u64,
    pub(super) position: Vec3,
    pub(super) rotation: Quat,
    pub(super) size: Vec3,
    pub(super) shape: Shape,
    pub(super) color: [f32; 4],
    pub(super) transparency: f32,
    pub(super) reflectance: f32,
    pub(super) cast_shadow: bool,
    pub(super) render_layer: u8,
    pub(super) visibility_mask: u32,
    pub(super) material: u8,
    pub(super) material_asset: String,
    pub(super) material_variant: String,
    pub(super) anchored: bool,
    pub(super) batchable: bool,
    pub(super) mesh: Option<MeshRenderOverride>,
    pub(super) custom: Option<CustomMeshRequest>,
    pub(super) geometry: Option<std::sync::Arc<BakedGeometry>>,
    pub(super) geometry_scale: Vec3,
    pub(super) geometry_texture: String,
    pub(super) posed: Option<Posed>,
    pub(super) body: bool,
    pub(super) surface: Option<SurfaceMapsRequest>,
    pub(super) far: Option<Box<FarPart>>,
    pub(super) lod: PartLod,
    pub(super) lightmap: Option<usize>,
}

#[derive(Clone)]
pub(super) enum Posed {
    Vertices(std::sync::Arc<Vec<RenderVertex>>),
    Skin(std::sync::Arc<SkinPose>),
}

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub(crate) struct PartLod {
    pub(crate) mode: u8,
    pub(crate) range: f32,
    pub(crate) model: Option<u64>,
}

pub(crate) fn part_lod(world: &asterune_game_core::World, part: u64) -> PartLod {
    let instances = world.instances();
    let mut cursor = instances.parent_object(part);
    while let Some(id) = cursor {
        if let Some(group) = instances.object(id).and_then(|object| object.lod_group())
            && (group.mode != 0 || group.visibility_range > 0.0)
        {
            return PartLod {
                mode: group.mode,
                range: group.visibility_range,
                model: Some(id),
            };
        }
        cursor = instances.parent_object(id);
    }
    PartLod::default()
}

pub(crate) fn part_in_body(world: &asterune_game_core::World, part: u64) -> bool {
    let instances = world.instances();
    let mut cursor = Some(part);
    while let Some(id) = cursor {
        if instances
            .object(id)
            .is_some_and(|object| object.movement().is_some())
        {
            return true;
        }
        cursor = instances.parent_object(id);
    }
    false
}

fn part_under(world: &asterune_game_core::World, part: u64, roots: &[u64]) -> bool {
    let mut cursor = Some(part);
    while let Some(id) = cursor {
        if roots.contains(&id) {
            return true;
        }
        cursor = world.instances().parent_object(id);
    }
    false
}

const NO_SNAPSHOT: u32 = u32::MAX;

fn part_pose(world: &asterune_game_core::World, part: u64, gpu_skinning: bool) -> Option<Posed> {
    gpu_skinning
        .then(|| world.skin_pose(part))
        .flatten()
        .map(|pose| Posed::Skin(std::sync::Arc::new(pose)))
        .or_else(|| world.posed_geometry(part).map(Posed::Vertices))
}

fn project_part_render_state(
    world: &asterune_game_core::World,
    part: &Drawable,
    gpu_skinning: bool,
    lightmaps: Option<&ProbeGridOrCube>,
    hidden: &[u64],
) -> Option<PartRenderState> {
    if !hidden.is_empty() && part_under(world, part.id, hidden) {
        return None;
    }
    let look = part.renderable;
    let finite = |value: f32| if value.is_finite() { value } else { 0.0 };
    let transparency = finite(look.transparency);
    if transparency >= 0.999 {
        return None;
    }
    let custom = part_custom_mesh(world, part.id);
    let mesh = part.mesh();
    let [r, g, b, _] = look.color;
    let posed = mesh.and_then(|_| part_pose(world, part.id, gpu_skinning));
    let body = posed.is_some() || part_in_body(world, part.id);
    Some(PartRenderState {
        id: part.id,
        revision: 0,
        visual_revision: 0,
        position: part.world.position,
        rotation: part.world.rotation,
        size: part.size(),
        shape: part.shape(),
        color: [r, g, b, 1.0].map(finite),
        transparency,
        reflectance: finite(look.reflectance),
        cast_shadow: look.cast_shadow,
        render_layer: look.render_layer,
        visibility_mask: look.visibility_mask,
        material: look.material,
        material_asset: look.material_asset().to_owned(),
        material_variant: look.material_variant().to_owned(),
        anchored: world.is_fixed(part.id),
        batchable: false,
        mesh: part_mesh_override(world, part.id),
        geometry: mesh.map(|geometry| std::sync::Arc::clone(geometry.baked())),
        geometry_scale: mesh.map_or(Vec3::ONE, |geometry| geometry.scale_for(part.size())),
        geometry_texture: if mesh.is_some() {
            look.texture().to_owned()
        } else {
            String::new()
        },
        posed,
        body,
        custom,
        surface: part_surface_appearance(world, part.id),
        far: mesh
            .and_then(|_| part_far_look(world, part.id))
            .map(Box::new),
        lod: part_lod(world, part.id),
        lightmap: lightmaps.and_then(|bake| crate::lightmaps::lightmapped(world, part.id, bake)),
    })
}

#[derive(Default)]
pub(super) struct PartRenderCache {
    ids: Vec<u64>,
    stale: Vec<bool>,
    slots: Vec<u32>,
    pub(super) snapshots: Vec<PartRenderState>,
    snapshot_slots: Vec<u32>,
    dead_slots: usize,
    restless: std::collections::HashMap<u64, u32, BuildIdHasher>,
    rigged: std::collections::HashSet<u64, BuildIdHasher>,
    stability: Vec<(StaticPartSignature, u64)>,
    settling: Vec<u64>,
    in_settling: std::collections::HashSet<u64, BuildIdHasher>,
    pub(super) static_dirty: bool,
    pub(super) membership_dirty: bool,
    pub(super) geometry_dirty: bool,
    topology: u64,
    populated: bool,
    slot_of: std::collections::HashMap<u64, usize, BuildIdHasher>,
    log_revision: u64,
    pose_revision: u64,
    frame: u64,
    alive: Vec<bool>,
    live: usize,
    pub(super) categories: SnapshotCategories,
    categories_dirty: bool,
    pub(super) gpu_skinning: bool,
    blended: std::collections::HashSet<u64, BuildIdHasher>,
    #[cfg(feature = "render-reflections")]
    mirrors: std::collections::HashSet<u64, BuildIdHasher>,
    lod_groups: std::sync::Arc<Vec<u64>>,
    movers: std::sync::Arc<Vec<u64>>,
    pub(super) hide_avatars: bool,
    hidden: Vec<u64>,
    pub(super) lightmaps: Option<std::sync::Arc<ProbeGridOrCube>>,
}

#[cfg(feature = "render-reflections")]
use crate::render::MIRROR_REFLECTANCE;

#[cfg(feature = "render-reflections")]
fn is_mirror_candidate(state: &PartRenderState) -> bool {
    state.reflectance >= MIRROR_REFLECTANCE
        && state.transparency < 0.5
        && state.mesh.is_none()
        && state.geometry.is_none()
        && matches!(state.shape, Shape::Block)
}

#[derive(Default)]
pub(super) struct SnapshotCategories {
    pub(super) plain: Vec<usize>,
    pub(super) custom: Vec<usize>,
    pub(super) geometry: Vec<usize>,
    pub(super) surface: Vec<usize>,
    pub(super) impostor: Vec<usize>,
}

const STATIC_SETTLE_FRAMES: u64 = 2;
const STATIC_SETTLE_MAX_FRAMES: u64 = 1 << 14;

fn settle_frames(restless: u32) -> u64 {
    (STATIC_SETTLE_FRAMES << (3 * restless.min(5))).min(STATIC_SETTLE_MAX_FRAMES)
}

impl PartRenderCache {
    #[inline]
    fn snapshot_index(&self, id: u64) -> Option<usize> {
        let &slot = self.slot_of.get(&id)?;
        let index = *self.slots.get(slot)?;
        (index != NO_SNAPSHOT).then_some(index as usize)
    }

    pub(super) fn blend_moving_parts(&mut self, world: &asterune_game_core::World) {
        let mut previous = std::mem::take(&mut self.blended);
        let frame = self.frame;
        let predicted = world.predicted_part_ids();
        for id in world.moving_part_ids().chain(predicted) {
            let Some((position, rotation)) = world.render_pose(id) else {
                continue;
            };
            let Some(index) = self.snapshot_index(id) else {
                continue;
            };
            let snapshot = &mut self.snapshots[index];
            if snapshot.position != position || snapshot.rotation != rotation {
                snapshot.position = position;
                snapshot.rotation = rotation;
                snapshot.revision = frame;
            }
            previous.remove(&id);
            self.blended.insert(id);
        }
        for id in previous {
            let (Some(pose), Some(index)) = (world.world_pose(id), self.snapshot_index(id)) else {
                continue;
            };
            let snapshot = &mut self.snapshots[index];
            snapshot.position = pose.position;
            snapshot.rotation = pose.rotation;
            snapshot.revision = frame;
        }
    }

    pub(super) fn refresh(&mut self, world: &mut asterune_game_core::World) -> usize {
        use asterune_game_core::instance::{ComponentClass, InstanceComponent};
        world.instances_mut().flush_poses();
        let instances = world.instances();
        self.frame += 1;
        let mut everything = false;
        let lightmaps = world.lightmap_bake();
        let same = match (&lightmaps, &self.lightmaps) {
            (Some(now), Some(before)) => std::sync::Arc::ptr_eq(now, before),
            (None, None) => true,
            _ => false,
        };
        if !same {
            self.lightmaps = lightmaps;
            self.populated = false;
        }
        let moved = instances.poses_changed_since(self.pose_revision);
        let written: Option<Vec<u64>> = instances
            .objects_written_since(self.log_revision)
            .filter(|_| self.populated && self.dead_slots <= self.ids.len() / 2 + 1024)
            .zip(instances.render_components_written_since(self.log_revision))
            .zip(moved)
            .map(|((written, rewritten), moved)| {
                for id in rewritten {
                    if let Some(slot) = self.slot_of.get(&id) {
                        self.stale[*slot] = true;
                    }
                }
                written.chain(moved).collect()
            });
        self.pose_revision = instances.pose_revision();
        if written.is_none() {
            let ids = instances.component_ids(ComponentClass::Object);
            self.populated = true;
            self.ids.clear();
            self.stale.clear();
            self.slots.clear();
            for index in 0..ids.len() {
                self.ids.push(ids[index]);
                self.stale.push(true);
                self.slots.push(NO_SNAPSHOT);
            }
            self.slot_of = self
                .ids
                .iter()
                .enumerate()
                .map(|(slot, id)| (*id, slot))
                .collect();
            #[cfg(feature = "render-reflections")]
            self.mirrors.clear();
            self.alive.clear();
            self.alive.resize(self.ids.len(), false);
            self.live = 0;
            self.dead_slots = 0;
            everything = true;
        }
        self.topology = instances.topology_revision();
        use asterune_game_core::instance::object::ComponentKind;
        let gained_or_lost = |now: &std::sync::Arc<Vec<u64>>, before: &std::sync::Arc<Vec<u64>>| {
            if std::sync::Arc::ptr_eq(now, before) {
                return Vec::new();
            }
            let before: std::collections::HashSet<u64> = before.iter().copied().collect();
            let now: std::collections::HashSet<u64> = now.iter().copied().collect();
            before.symmetric_difference(&now).copied().collect()
        };
        let lod_groups = instances.builtin_ids(ComponentKind::LodGroup);
        let movers = instances.builtin_ids(ComponentKind::Movement);
        let mut regrouped = gained_or_lost(&lod_groups, &self.lod_groups);
        regrouped.extend(gained_or_lost(&movers, &self.movers));
        self.lod_groups = lod_groups;
        self.movers = movers;
        let hidden: Vec<u64> = if self.hide_avatars {
            let players = world.local_players();
            let controlled = players.iter().filter_map(|id| world.controlled_by(*id));
            controlled.collect()
        } else {
            Vec::new()
        };
        if hidden != self.hidden {
            let before = std::mem::replace(&mut self.hidden, hidden);
            regrouped.extend(before.iter().chain(&self.hidden));
        }
        let mut slots: Vec<usize> = match written {
            Some(written) => {
                let mut slots = Vec::new();
                for id in regrouped {
                    for part in std::iter::once(id).chain(instances.descendants(id)) {
                        if let Some(slot) = self.slot_of.get(&part) {
                            self.stale[*slot] = true;
                            slots.push(*slot);
                        }
                    }
                }
                for id in written {
                    if instances
                        .object(id)
                        .is_some_and(|object| object.lod_group().is_some())
                    {
                        for part in instances.descendants(id) {
                            if let Some(slot) = self.slot_of.get(&part) {
                                self.stale[*slot] = true;
                                slots.push(*slot);
                            }
                        }
                    }
                    if let Some(slot) = self.slot_of.get(&id) {
                        slots.push(*slot);
                        continue;
                    }
                    let Some(node) = instances.get(id) else {
                        continue;
                    };
                    if let InstanceComponent::Object(_) = node.component {
                        let slot = self.ids.len();
                        self.ids.push(id);
                        self.stale.push(true);
                        self.slots.push(NO_SNAPSHOT);
                        self.alive.push(false);
                        self.slot_of.insert(id, slot);
                        slots.push(slot);
                    }
                }
                slots.sort_unstable();
                slots.dedup();
                slots
            }
            None => (0..self.ids.len()).collect(),
        };
        if everything {
            slots = (0..self.ids.len()).collect();
        }
        if !everything && !self.rigged.is_empty() {
            for id in &self.rigged {
                if let Some(slot) = self.slot_of.get(id) {
                    slots.push(*slot);
                }
            }
            slots.sort_unstable();
            slots.dedup();
        }
        self.log_revision = instances.global_mutation_revision();
        let mut recompact = false;
        let mut added: Vec<(usize, PartRenderState)> = Vec::new();
        self.static_dirty = false;
        self.membership_dirty = false;
        self.geometry_dirty = false;
        for slot in slots {
            let id = self.ids[slot];
            let part = instances.get(id).and_then(|node| match &node.component {
                InstanceComponent::Object(object) => Some(object),
                _ => None,
            });
            let Some(object) = part else {
                if self.slots[slot] != NO_SNAPSHOT {
                    self.drop_snapshot(slot);
                    recompact = true;
                }
                if std::mem::replace(&mut self.alive[slot], false) {
                    self.live -= 1;
                }
                if self.slot_of.remove(&id).is_some() {
                    self.dead_slots += 1;
                }
                self.restless.remove(&id);
                self.rigged.remove(&id);
                #[cfg(feature = "render-reflections")]
                self.mirrors.remove(&id);
                continue;
            };
            let alive = object.in_world;
            if alive != self.alive[slot] {
                self.alive[slot] = alive;
                if alive {
                    self.live += 1
                } else {
                    self.live -= 1
                }
            }
            let has_mesh = object
                .geometry
                .as_ref()
                .is_some_and(|geometry| geometry.source.mesh().is_some());
            if has_mesh && world.skin_follows_parts(id) {
                self.rigged.insert(id);
            } else {
                self.rigged.remove(&id);
            }
            if !std::mem::take(&mut self.stale[slot]) && self.lightmaps.is_none() {
                if self.slots[slot] == NO_SNAPSHOT {
                    continue;
                }
                if let Some(part) = world.drawable(id) {
                    self.repose(self.slots[slot] as usize, world, &part);
                    continue;
                }
            }
            let projected = world
                .drawable(id)
                .and_then(|part| {
                    project_part_render_state(
                        world,
                        &part,
                        self.gpu_skinning,
                        self.lightmaps.as_deref(),
                        &self.hidden,
                    )
                })
                .map(|mut state| {
                    state.revision = self.frame;
                    state.visual_revision = self.frame;
                    state
                });
            #[cfg(feature = "render-reflections")]
            if projected.as_ref().is_some_and(is_mirror_candidate) {
                self.mirrors.insert(id);
            } else {
                self.mirrors.remove(&id);
            }
            self.geometry_dirty |= projected.as_ref().and_then(PartRenderState::geometry_need)
                != self
                    .snapshots
                    .get(self.slots[slot] as usize)
                    .and_then(PartRenderState::geometry_need);
            match (self.slots[slot], projected) {
                (NO_SNAPSHOT, None) => {}
                (NO_SNAPSHOT, Some(state)) => {
                    added.push((slot, state));
                    recompact = true;
                }
                (_, None) => {
                    self.drop_snapshot(slot);
                    recompact = true;
                }
                (index, Some(state)) => {
                    let index = index as usize;
                    let batchable = self.snapshots[index].batchable;
                    let category = self.snapshots[index].category();
                    self.snapshots[index] = state;
                    self.snapshots[index].batchable = batchable;
                    if self.snapshots[index].category() != category {
                        self.categories_dirty = true;
                    }
                    let signature = StaticPartSignature::from(&self.snapshots[index]);
                    if self.stability[index].0 != signature {
                        self.stability[index] = (signature, self.frame);
                        self.note_changed(index);
                    }
                }
            }
        }
        if recompact {
            self.recompact(added, everything);
        }
        self.apply_static_stability();
        if self.categories_dirty {
            self.categories_dirty = false;
            let mut categories = SnapshotCategories::default();
            for (index, snapshot) in self.snapshots.iter().enumerate() {
                let category = snapshot.category();
                for (bit, list) in [
                    (CATEGORY_PLAIN, &mut categories.plain),
                    (CATEGORY_CUSTOM, &mut categories.custom),
                    (CATEGORY_GEOMETRY, &mut categories.geometry),
                    (CATEGORY_SURFACE, &mut categories.surface),
                    (CATEGORY_IMPOSTOR, &mut categories.impostor),
                ] {
                    if category & bit != 0 {
                        list.push(index);
                    }
                }
            }
            self.categories = categories;
        }
        self.live
    }

    #[cfg(feature = "render-reflections")]
    pub(super) fn mirror_candidates(&self) -> impl Iterator<Item = &PartRenderState> {
        self.mirrors.iter().filter_map(|id| {
            let slot = *self.slot_of.get(id)?;
            let index = *self.slots.get(slot)?;
            (index != NO_SNAPSHOT)
                .then(|| self.snapshots.get(index as usize))
                .flatten()
        })
    }

    fn repose(&mut self, index: usize, world: &asterune_game_core::World, part: &Drawable) {
        let state = &mut self.snapshots[index];
        let need = state.geometry_need();
        let pose = (part.world.position, part.world.rotation);
        let anchored = world.is_fixed(part.id);
        let posed = part
            .mesh()
            .and_then(|_| part_pose(world, part.id, self.gpu_skinning));
        if (state.position, state.rotation, state.anchored) == (pose.0, pose.1, anchored)
            && state.posed.is_none()
            && posed.is_none()
        {
            return;
        }
        (state.position, state.rotation) = pose;
        state.anchored = anchored;
        if state.posed.is_some() != posed.is_some() {
            state.body = posed.is_some() || part_in_body(world, part.id);
        }
        state.posed = posed;
        state.revision = self.frame;
        self.geometry_dirty |= need != state.geometry_need();
        let signature = StaticPartSignature::from(&*state);
        if self.stability[index].0 != signature {
            self.stability[index] = (signature, self.frame);
            self.note_changed(index);
        }
    }

    fn note_changed(&mut self, index: usize) {
        let snapshot = &mut self.snapshots[index];
        if snapshot.batchable {
            snapshot.batchable = false;
            self.static_dirty = true;
            self.categories_dirty = true;
            *self.restless.entry(snapshot.id).or_default() += 1;
        }
        if snapshot.anchored && self.in_settling.insert(snapshot.id) {
            self.settling.push(snapshot.id);
        }
    }

    fn apply_static_stability(&mut self) {
        if self.settling.is_empty() {
            return;
        }
        let mut settling = std::mem::take(&mut self.settling);
        let slot_of = &self.slot_of;
        let slots = &self.slots;
        let snapshots = &mut self.snapshots;
        let stability = &self.stability;
        let restless_map = &self.restless;
        let in_settling = &mut self.in_settling;
        let frame = self.frame;
        let mut static_dirty = false;
        let mut categories_dirty = false;
        settling.retain(|id| {
            let Some(&slot) = slot_of.get(id) else {
                in_settling.remove(id);
                return false;
            };
            let Some(&raw) = slots.get(slot) else {
                in_settling.remove(id);
                return false;
            };
            if raw == NO_SNAPSHOT {
                in_settling.remove(id);
                return false;
            }
            let index = raw as usize;
            let snapshot = &mut snapshots[index];
            if !snapshot.anchored {
                in_settling.remove(id);
                return false;
            }
            let restless = restless_map.get(id).copied().unwrap_or(0);
            if frame - stability[index].1 < settle_frames(restless) {
                return true;
            }
            if !snapshot.batchable {
                snapshot.batchable = true;
                snapshot.revision = frame;
                static_dirty = true;
                categories_dirty = true;
            }
            in_settling.remove(id);
            false
        });
        self.static_dirty |= static_dirty;
        self.categories_dirty |= categories_dirty;
        self.settling = settling;
    }

    fn drop_snapshot(&mut self, slot: usize) {
        let index = self.slots[slot] as usize;
        self.geometry_dirty |= self.snapshots[index].geometry.is_some();
        if self.snapshots[index].batchable {
            self.static_dirty = true;
            *self.restless.entry(self.snapshots[index].id).or_default() += 1;
        }
        self.slots[slot] = NO_SNAPSHOT;
    }

    fn recompact(&mut self, mut added: Vec<(usize, PartRenderState)>, everything: bool) {
        added.sort_unstable_by_key(|(_, state)| state.id);
        let old_snapshots = std::mem::take(&mut self.snapshots);
        let old_stability = std::mem::take(&mut self.stability);
        let old_slots = std::mem::take(&mut self.snapshot_slots);
        let count = old_snapshots.len() + added.len();
        self.snapshots.reserve(count);
        self.stability.reserve(count);
        self.snapshot_slots.reserve(count);
        let mut old = old_snapshots
            .into_iter()
            .zip(old_stability)
            .zip(old_slots)
            .enumerate()
            .peekable();
        let mut added = added.into_iter().peekable();
        let frame = self.frame;
        loop {
            let take_added = match (old.peek(), added.peek()) {
                (None, None) => break,
                (Some(_), None) => false,
                (None, Some(_)) => true,
                (Some((_, ((snapshot, _), _))), Some((_, state))) => state.id <= snapshot.id,
            };
            if take_added {
                let (slot, mut state) = added.next().expect("peeked");
                let mut changed = frame;
                if let Some((_, ((previous, stability), _))) =
                    old.next_if(|(_, ((snapshot, _), _))| snapshot.id == state.id)
                {
                    state.batchable = previous.batchable;
                    changed = stability.1;
                }
                if !everything
                    && state.anchored
                    && !state.batchable
                    && self.in_settling.insert(state.id)
                {
                    self.settling.push(state.id);
                }
                self.stability
                    .push((StaticPartSignature::from(&state), changed));
                self.snapshots.push(state);
                self.snapshot_slots.push(slot as u32);
            } else {
                let (index, ((snapshot, stability), slot)) = old.next().expect("peeked");
                if self.slots.get(slot as usize) == Some(&(index as u32)) {
                    self.snapshots.push(snapshot);
                    self.stability.push(stability);
                    self.snapshot_slots.push(slot);
                }
            }
        }
        for (index, slot) in self.snapshot_slots.iter().enumerate() {
            self.slots[*slot as usize] = index as u32;
        }
        if everything {
            self.settling = self
                .snapshots
                .iter()
                .filter(|state| state.anchored && !state.batchable)
                .map(|state| state.id)
                .collect();
            self.in_settling = self.settling.iter().copied().collect();
            self.static_dirty = true;
        }
        self.membership_dirty = true;
        self.categories_dirty = true;
    }
}

const CATEGORY_PLAIN: u8 = 1;
const CATEGORY_CUSTOM: u8 = 4;
const CATEGORY_GEOMETRY: u8 = 16;
const CATEGORY_SURFACE: u8 = 32;
const CATEGORY_IMPOSTOR: u8 = 64;

impl PartRenderState {
    fn geometry_need(&self) -> Option<(u64, u8)> {
        let baked = self.geometry.as_ref()?;
        let posed = match &self.posed {
            None => 0,
            Some(Posed::Vertices(_)) => 1,
            Some(Posed::Skin(_)) => 2,
        };
        Some((surface_geometry_key(baked.key, self), posed))
    }

    fn category(&self) -> u8 {
        let mut category = 0;
        if !self.is_static() && self.custom.is_none() && self.geometry.is_none() {
            category |= CATEGORY_PLAIN;
        }
        if self.custom.is_some() {
            category |= CATEGORY_CUSTOM;
        }
        if self.geometry.is_some() {
            category |= CATEGORY_GEOMETRY;
        }
        if self.surface.is_some() {
            category |= CATEGORY_SURFACE;
        }
        if self.lod.mode == MODEL_LOD_IMPOSTOR && self.lod.range > 0.0 {
            category |= CATEGORY_IMPOSTOR;
        }
        category
    }

    fn is_static(&self) -> bool {
        self.anchored
            && !self.body
            && self.render_layer == RENDER_LAYER_DEFAULT
            && self.visibility_mask == 1
            && self.batchable
            && self.mesh.is_none()
            && self.custom.is_none()
            && self.geometry.is_none()
            && self.material != MATERIAL_WATER
            && self.material_variant.is_empty()
            && self.surface.is_none()
            && self.lod.range <= 0.0
            && self.lod.mode != 2
            && effective_part_alpha(self.material, self.transparency, self.reflectance) >= 0.999
    }
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub(super) struct StaticPartSignature {
    id: u64,
    position: [u32; 3],
    rotation: [u32; 4],
    size: [u32; 3],
    shape: u8,
    color: [u32; 4],
    transparency: u32,
    reflectance: u32,
    material: u8,
    material_asset: String,
    material_variant: String,
    mesh: Option<MeshRenderSignature>,
    cast_shadow: bool,
    render_layer: u8,
    visibility_mask: u32,
    custom: Option<CustomMeshRequest>,
    geometry: bool,
    surface: bool,
    lod: [u32; 2],
    lightmap: Option<usize>,
}

impl From<&PartRenderState> for StaticPartSignature {
    fn from(part: &PartRenderState) -> Self {
        Self {
            id: part.id,
            position: part.position.to_array().map(f32::to_bits),
            rotation: part.rotation.to_array().map(f32::to_bits),
            size: part.size.to_array().map(f32::to_bits),
            shape: shape_index(part.shape),
            color: part.color.map(f32::to_bits),
            transparency: part.transparency.to_bits(),
            reflectance: part.reflectance.to_bits(),
            material: part.material,
            material_asset: part.material_asset.clone(),
            material_variant: part.material_variant.clone(),
            mesh: part.mesh.map(Into::into),
            cast_shadow: part.cast_shadow,
            render_layer: part.render_layer,
            visibility_mask: part.visibility_mask,
            custom: part.custom.clone(),
            geometry: part.geometry.is_some(),
            surface: part.surface.is_some(),
            lod: [u32::from(part.lod.mode), part.lod.range.to_bits()],
            lightmap: part.lightmap,
        }
    }
}

#[derive(Clone, Debug, Eq, PartialEq)]
struct MeshRenderSignature {
    shape: u8,
    scale: [u32; 3],
    offset: [u32; 3],
    rotation: [u32; 4],
    vertex_color: [u32; 3],
}

impl From<MeshRenderOverride> for MeshRenderSignature {
    fn from(mesh: MeshRenderOverride) -> Self {
        Self {
            shape: shape_index(mesh.shape),
            scale: mesh.scale.to_array().map(f32::to_bits),
            offset: mesh.offset.to_array().map(f32::to_bits),
            rotation: mesh.local_rotation.to_array().map(f32::to_bits),
            vertex_color: mesh.vertex_color.map(f32::to_bits),
        }
    }
}

impl EngineState {
    pub(super) fn sync_static_part_bundle(
        &mut self,
        parts: &[PartRenderState],
        changed: bool,
        lightmaps: Option<&std::sync::Arc<ProbeGridOrCube>>,
    ) -> usize {
        let address = lightmaps.map_or(0, |bake| std::sync::Arc::as_ptr(bake) as usize);
        if address != self.parts_view.bundle_lightmaps {
            self.parts_view.bundle_signature.clear();
            self.parts_view.bundle_lightmaps = address;
        }
        let stale = self
            .parts_view
            .bundle
            .as_ref()
            .is_some_and(|bundle| !self.gfx.world_bundle_is_current(bundle));
        if stale {
            self.parts_view.bundle_signature.clear();
        }
        if !changed && !stale && self.parts_view.bundle.is_some() {
            return self.parts_view.bundle_static_count;
        }
        let static_parts: Vec<_> = parts.iter().filter(|part| part.is_static()).collect();
        let count = static_parts.len();
        self.parts_view.bundle_static_count = count;
        let signature: Vec<_> = static_parts
            .iter()
            .map(|part| StaticPartSignature::from(*part))
            .collect();
        if signature == self.parts_view.bundle_signature {
            return count;
        }
        let mut cells: std::collections::BTreeMap<[i32; 3], StaticCellBuilder> =
            std::collections::BTreeMap::new();
        for part in static_parts {
            let mut color = part.color;
            color[3] = effective_part_alpha(part.material, part.transparency, part.reflectance);
            let instance = StaticInstance::part(
                part_model_matrix(part),
                color,
                part.material,
                &part.material_asset,
                [crate::render::FACE_OUTLINED; 6],
                part.reflectance,
            );
            let key = (part.position / STATIC_CELL_SIZE)
                .floor()
                .to_array()
                .map(|value| value as i32);
            let cell = cells.entry(key).or_default();
            cell.include(part.position, part.size.length() * 0.5);
            if let Some(geometry) = part
                .lightmap
                .zip(lightmaps)
                .and_then(|(index, bake)| self.lightmap_geometry(bake, index))
            {
                let mut bucket = InstanceBucket::default();
                bucket.push(instance, part.cast_shadow);
                cell.lit.push((geometry, bucket));
                continue;
            }
            let bucket = if part.shape == Shape::Block && block_subdivisions(part.size) != [1; 3] {
                let key = block_subdivisions(part.size);
                match cell
                    .blocks
                    .iter_mut()
                    .position(|(size, _)| block_subdivisions(*size) == key)
                {
                    Some(index) => &mut cell.blocks[index].1,
                    None => {
                        cell.blocks.push((part.size, InstanceBucket::default()));
                        &mut cell.blocks.last_mut().expect("just pushed").1
                    }
                }
            } else if part.shape == Shape::Truss {
                let key = truss_size_key(part.size);
                match cell
                    .trusses
                    .iter_mut()
                    .position(|(size, _)| truss_size_key(*size) == key)
                {
                    Some(index) => &mut cell.trusses[index].1,
                    None => {
                        cell.trusses.push((part.size, InstanceBucket::default()));
                        &mut cell.trusses.last_mut().expect("just pushed").1
                    }
                }
            } else {
                &mut cell.shapes[usize::from(shape_index(part.shape))]
            };
            bucket.push(instance, part.cast_shadow);
        }
        let geometries = BATCHED_SHAPES.map(|shape| part_geometry(self, shape, Vec3::ONE));
        let cells: Vec<StaticCellInput> = cells
            .into_values()
            .map(|cell| {
                let bounds = cell.bounds();
                let mut groups: Vec<_> = geometries
                    .iter()
                    .zip(cell.shapes)
                    .filter(|(_, bucket)| !bucket.is_empty())
                    .map(|(geometry, bucket)| bucket.into_group(Rc::clone(geometry)))
                    .collect();
                for (size, bucket) in cell.blocks {
                    groups.push(bucket.into_group(block_geometry(self, size)));
                }
                for (size, bucket) in cell.trusses {
                    groups.push(bucket.into_group(part_geometry(self, Shape::Truss, size)));
                }
                for (geometry, bucket) in cell.lit {
                    groups.push(bucket.into_group(geometry));
                }
                StaticCellInput { bounds, groups }
            })
            .collect();
        self.parts_view.bundle = (!cells.is_empty()).then(|| self.gfx.create_world_bundle(cells));
        self.parts_view.bundle_signature = signature;
        count
    }
}

#[derive(Default)]
struct InstanceBucket {
    casters: Vec<StaticInstance>,
    others: Vec<StaticInstance>,
}

impl InstanceBucket {
    fn push(&mut self, instance: StaticInstance, casts_shadow: bool) {
        if casts_shadow {
            self.casters.push(instance);
        } else {
            self.others.push(instance);
        }
    }

    fn is_empty(&self) -> bool {
        self.casters.is_empty() && self.others.is_empty()
    }

    fn into_group(self, geometry: Rc<Geometry>) -> StaticBatchGroup {
        let caster_count = self.casters.len() as u32;
        let mut instances = self.casters;
        instances.extend(self.others);
        StaticBatchGroup {
            geometry,
            instances,
            caster_count,
        }
    }
}

struct StaticCellBuilder {
    shapes: [InstanceBucket; BATCHED_SHAPES.len()],
    blocks: Vec<(Vec3, InstanceBucket)>,
    trusses: Vec<(Vec3, InstanceBucket)>,
    lit: Vec<(Rc<Geometry>, InstanceBucket)>,
    min: Vec3,
    max: Vec3,
}

impl Default for StaticCellBuilder {
    fn default() -> Self {
        Self {
            shapes: std::array::from_fn(|_| InstanceBucket::default()),
            blocks: Vec::new(),
            trusses: Vec::new(),
            lit: Vec::new(),
            min: Vec3::splat(f32::INFINITY),
            max: Vec3::splat(f32::NEG_INFINITY),
        }
    }
}

impl StaticCellBuilder {
    fn include(&mut self, position: Vec3, radius: f32) {
        self.min = self.min.min(position - Vec3::splat(radius));
        self.max = self.max.max(position + Vec3::splat(radius));
    }

    fn bounds(&self) -> BoundingSphere {
        let center = (self.min + self.max) * 0.5;
        BoundingSphere {
            center,
            radius: (self.max - center).length(),
        }
    }
}

pub(super) fn effective_part_alpha(material: u8, transparency: f32, reflectance: f32) -> f32 {
    let reflected = reflectance.clamp(0.0, 1.0) * 0.8;
    let effective_transparency = if material == 0 {
        transparency * (1.0 - reflected)
    } else {
        transparency
    };
    1.0 - effective_transparency
}

const BATCHED_SHAPES: [Shape; 10] = [
    Shape::Ball,
    Shape::Block,
    Shape::Cylinder,
    Shape::Wedge,
    Shape::CornerWedge,
    Shape::Truss,
    Shape::Prism,
    Shape::Pyramid,
    Shape::Ramp,
    Shape::InvertedRamp,
];

fn shape_index(shape: Shape) -> u8 {
    BATCHED_SHAPES
        .iter()
        .position(|candidate| *candidate == shape)
        .expect("BATCHED_SHAPES covers every Shape") as u8
}

#[cfg(test)]
pub(super) mod tests {
    use glam::Mat4;

    use super::*;
    use crate::render::Gfx;

    pub(in crate::app) fn part() -> PartRenderState {
        PartRenderState {
            geometry: None,
            geometry_scale: Vec3::ONE,
            geometry_texture: String::new(),
            posed: None,
            body: false,
            surface: None,
            far: None,
            lod: PartLod::default(),
            lightmap: None,
            id: 1,
            revision: 0,
            visual_revision: 0,
            position: Vec3::ZERO,
            rotation: Quat::IDENTITY,
            size: Vec3::ONE,
            shape: Shape::Block,
            color: [1.0; 4],
            transparency: 0.0,
            reflectance: 0.0,
            cast_shadow: true,
            render_layer: asterune_game_core::enums::RENDER_LAYER_DEFAULT,
            visibility_mask: 1,
            material: 0,
            material_asset: String::new(),
            material_variant: String::new(),
            anchored: true,
            batchable: true,
            mesh: None,
            custom: None,
        }
    }

    #[test]
    fn lightmapped_parts_stay_batched_while_bake_matches() {
        use asterune_game_core::baked_lighting::{
            self, BakeQuality, LightmapBake, LightmappedObject, ProbeGridOrCube,
        };
        use asterune_game_core::instance::{Environment, EnvironmentComponent, LightmapsComponent};
        let mut world = asterune_game_core::World::new();
        let wall = world.spawn(asterune_game_core::world_api::Object::block().anchored());
        let other = world.spawn(
            asterune_game_core::world_api::Object::block()
                .anchored()
                .at(Vec3::new(4.0, 0.0, 0.0)),
        );
        world.instances_mut().ensure_unique_id(wall);
        let source =
            baked_lighting::object_source(world.object(wall).unwrap().geometry.as_ref().unwrap())
                .unwrap();
        let bake = LightmapBake {
            inputs: 0,
            quality: BakeQuality::Preview,
            bounces: 1,
            page_size: 4,
            pages: vec![vec![[0; 4]; 16]],
            objects: vec![LightmappedObject {
                unique_id: world.instances().unique_id(wall).unwrap(),
                source,
                page: 0,
                vertices: Vec::new(),
                indices: Vec::new(),
            }],
        };
        let content = "asset://BakedLighting/StaticBatchTest/lightmaps.astbake";
        baked_lighting::remember(
            content,
            std::sync::Arc::new(ProbeGridOrCube::Lightmaps(bake)),
        );
        let environment = world
            .create_instance(asterune_game_core::instance::ClassId::Environment)
            .unwrap();
        let root = world.world_root_id();
        assert!(world.set_instance_parent(environment, Some(root)));
        world.instances_mut().add_environment_component(
            environment,
            EnvironmentComponent::new(Environment::Lightmaps(LightmapsComponent {
                baked_lighting: content.into(),
                ..Default::default()
            })),
        );

        let mut cache = PartRenderCache::default();
        for _ in 0..4 {
            cache.refresh(&mut world);
        }
        let state = |cache: &PartRenderCache, id: asterune_game_core::instance::InstanceId| {
            cache
                .snapshots
                .iter()
                .find(|part| part.id == id)
                .unwrap()
                .clone()
        };
        assert_eq!(state(&cache, wall).lightmap, Some(0));
        assert!(
            state(&cache, wall).is_static(),
            "batched, with its own lightmapped mesh"
        );
        assert_eq!(state(&cache, other).lightmap, None, "not in the bake");
        assert!(state(&cache, other).is_static());

        world
            .object_mut(wall)
            .unwrap()
            .geometry
            .as_mut()
            .unwrap()
            .size = Vec3::new(2.0, 1.0, 1.0);
        cache.refresh(&mut world);
        assert_eq!(
            state(&cache, wall).lightmap,
            None,
            "resized: the bake no longer fits it"
        );
    }

    #[test]
    fn scene_cache_tracks_material_geometry_and_membership() {
        use asterune_game_core::World;
        use asterune_game_core::datamodel::RuntimeContext;
        let mut world = World::new_with_context(RuntimeContext::Client);
        use asterune_game_core::instance::object::{GeometrySource, Shape};
        let id = world.spawn(asterune_game_core::world_api::Object::block().anchored());
        {
            let object = world.object_mut(id).unwrap();
            object.geometry.as_mut().unwrap().source = GeometrySource::Mesh(Box::new(
                asterune_game_core::instance::GeometryComponent::from_shape(
                    Shape::Block,
                    Vec3::ONE,
                ),
            ));
            object.renderable.as_mut().unwrap().surface = Some(Box::default());
        }
        let mut cache = PartRenderCache::default();
        cache.refresh(&mut world);
        assert!(cache.geometry_dirty);
        let initial_revision = cache.snapshots[0].revision;
        cache.refresh(&mut world);
        assert!(!cache.geometry_dirty);
        assert_eq!(cache.snapshots[0].revision, initial_revision);

        world
            .object_mut(id)
            .unwrap()
            .renderable
            .as_mut()
            .unwrap()
            .surface
            .as_mut()
            .unwrap()
            .color_map = "changed.png".into();
        cache.refresh(&mut world);
        assert!(cache.snapshots[0].revision > initial_revision);
        assert_ne!(cache.snapshots[0].surface, None);
        assert_eq!(
            cache.snapshots[0].surface,
            part_surface_appearance(&world, id),
            "child material edits must invalidate the geometry's render state"
        );

        world
            .object_mut(id)
            .unwrap()
            .geometry
            .as_mut()
            .unwrap()
            .source = GeometrySource::Primitive(Shape::Block);
        cache.refresh(&mut world);
        assert!(cache.geometry_dirty, "removed geometry must be pruned");
        assert!(cache.categories.geometry.is_empty());
        cache.refresh(&mut world);
        assert!(!cache.geometry_dirty);
        world.set_instance_parent(id, None);
        cache.refresh(&mut world);
        assert!(cache.snapshots.is_empty());
    }

    #[test]
    fn reanchored_part_rejoins_batch_after_rebuild() {
        use asterune_game_core::instance::object::{BuiltinComponent, ComponentKind, Pose};
        let mut world = asterune_game_core::World::new();
        let part = world.spawn(asterune_game_core::world_api::Object::block().anchored());
        let mut cache = PartRenderCache::default();
        let settle = |cache: &mut PartRenderCache, world: &mut asterune_game_core::World| {
            for _ in 0..200 {
                cache.refresh(world);
            }
            cache.snapshots[0].batchable
        };
        assert!(settle(&mut cache, &mut world));
        world
            .instances_mut()
            .set_world_frame(part, Pose::at(Vec3::X));
        cache.refresh(&mut world);
        assert!(!cache.snapshots[0].batchable, "moved: waiting to settle");

        world
            .add_builtin(part, BuiltinComponent::RigidBody(Default::default()))
            .unwrap();
        cache.populated = false;
        cache.refresh(&mut world);
        world
            .remove_builtin(part, ComponentKind::RigidBody)
            .unwrap();
        world
            .instances_mut()
            .set_world_frame(part, Pose::at(Vec3::X * 2.0));
        assert!(settle(&mut cache, &mut world));
    }

    #[test]
    fn moved_part_snapshot_matches_full_rebuild() {
        use asterune_game_core::World;
        use asterune_game_core::datamodel::RuntimeContext;
        use asterune_game_core::instance::object::{GeometrySource, Shape};
        let mut world = World::new_with_context(RuntimeContext::Client);
        let spawn = |world: &mut World| {
            let id = world.spawn(asterune_game_core::world_api::Object::block().anchored());
            world
                .object_mut(id)
                .unwrap()
                .geometry
                .as_mut()
                .unwrap()
                .source = GeometrySource::Mesh(Box::new(
                asterune_game_core::instance::GeometryComponent::from_shape(
                    Shape::Block,
                    Vec3::ONE,
                ),
            ));
            id
        };
        let part = spawn(&mut world);
        let child = spawn(&mut world);
        world.set_instance_parent(child, Some(part));
        let mut cache = PartRenderCache::default();
        cache.refresh(&mut world);
        cache.refresh(&mut world);
        let look = |cache: &PartRenderCache| {
            let mut parts: Vec<_> = cache
                .snapshots
                .iter()
                .map(|state| {
                    (
                        state.id,
                        state.position.to_array(),
                        state.rotation.to_array(),
                        state.anchored,
                        state.color,
                    )
                })
                .collect();
            parts.sort_by_key(|part| part.0);
            parts
        };
        let revision = |cache: &PartRenderCache, id: u64| {
            let state = cache.snapshots.iter().find(|state| state.id == id);
            state.expect("drawn").revision
        };
        let before = (
            look(&cache),
            revision(&cache, part),
            revision(&cache, child),
        );

        let mut pose = world.world_pose(part).unwrap();
        pose.position += Vec3::new(1.0, 2.0, 3.0);
        pose.rotation = Quat::from_rotation_y(0.4);
        world
            .set_object_world_frame(part, "Transform", pose)
            .unwrap();
        cache.refresh(&mut world);
        let fresh = |world: &mut World| {
            let mut cache = PartRenderCache::default();
            cache.refresh(world);
            look(&cache)
        };
        assert_ne!(look(&cache), before.0);
        assert_eq!(look(&cache), fresh(&mut world), "with what hangs from it");
        assert!(revision(&cache, part) > before.1 && revision(&cache, child) > before.2);
        assert!(!cache.geometry_dirty, "the same meshes, elsewhere");

        pose.position.y += 1.0;
        world
            .set_object_world_frame(part, "Transform", pose)
            .unwrap();
        let object = world.object_mut(part).unwrap();
        object.renderable.as_mut().unwrap().color = [0.1, 0.2, 0.3, 1.0];
        cache.refresh(&mut world);
        assert_eq!(look(&cache), fresh(&mut world));
    }

    #[cfg(feature = "physics")]
    #[test]
    fn both_clients_draw_pushed_ball() {
        use asterune_game_core::datamodel::RuntimeContext;
        use asterune_game_core::world::instance_replica::InstancePublisher;
        use asterune_game_core::world::{MotionInbox, Received, TICK_DT};
        use asterune_game_core::world_api::Object;
        use asterune_game_core::{NetworkOwner, World};

        let mut server = World::new();
        server.add_floor();
        server.set_serving(true);
        let pawn = server.add_player_with_body(1, "A", -Vec3::Z * 1.6).unwrap();
        server.add_player_standing(2, "B", Vec3::X * 4.0);
        let ball = server.spawn(Object::ball(0.8).at(Vec3::Y * 0.4));
        let mut clients = Vec::new();
        for (id, batches) in InstancePublisher::new().pass(&server, &[1, 2]) {
            let mut world = World::new_with_context(RuntimeContext::Client);
            world.set_networked(true);
            world.set_local_player_id(Some(id));
            for batch in batches {
                let errors =
                    world.apply_instance_updates(batch.updates, &batch.records, &batch.bytes);
                assert!(errors.is_empty(), "{errors:?}");
            }
            world.set_predicted_movement(pawn, id == 1);
            let mut cache = PartRenderCache::default();
            cache.refresh(&mut world);
            clients.push((id, world, MotionInbox::new(), cache));
        }
        assert_eq!(clients.len(), 2);

        for tick in 1..=60 {
            let mut input = server.sample_tick_input(pawn, tick).unwrap();
            input.direction = [0, 0, 127];
            assert!(server.step_predicted(pawn, &input, TICK_DT));
            server.step_server(TICK_DT);
            let report = (tick % 3 == 0).then(|| server.body_state(ball).unwrap().to_motion());
            for (id, world, inbox, cache) in &mut clients {
                if let Some(motion) = &report {
                    let local = NetworkOwner::Player(*id);
                    assert_eq!(
                        inbox.receive(world, local, true, tick.into(), motion),
                        Received::Applied
                    );
                }
                world.interpolate_remote(TICK_DT, Some(*id));
                world.step_owned(TICK_DT, *id);
                cache.refresh(world);
                cache.blend_moving_parts(world);
                let part = cache
                    .categories
                    .plain
                    .iter()
                    .map(|&index| &cache.snapshots[index])
                    .find(|part| part.id == ball)
                    .unwrap();
                let drawn = part_model_matrix(part).transform_point3(Vec3::ZERO);
                let physical = world.world_pose(ball).unwrap().position;
                assert!(
                    drawn.distance(physical) < 1e-4,
                    "client {id} tick {tick}: {drawn} vs {physical}"
                );
                if tick == 60 {
                    assert!(drawn.z > 0.2, "client {id} still draws the ball at {drawn}");
                }
            }
        }
    }

    #[test]
    fn rolling_ball_interpolates_between_reports() {
        use asterune_game_core::World;
        use asterune_game_core::datamodel::RuntimeContext;
        use asterune_game_core::world_api::Object;

        let mut world = World::new_with_context(RuntimeContext::Client);
        let mut settings = world.simulation_settings();
        settings.interpolation_delay_ms = 50;
        world.set_simulation_settings(settings).unwrap();
        let ball = world.spawn(Object::ball(1.0));
        let mut cache = PartRenderCache::default();
        cache.refresh(&mut world);

        let velocity = Vec3::X * 3.0;
        let spin = -Vec3::Z * 6.0;
        world.push_remote_motion(ball, 0, Vec3::ZERO, Quat::IDENTITY, velocity, spin);
        world.interpolate_remote(0.05, Some(1));
        world.push_remote_motion(
            ball,
            3,
            Vec3::X * 0.15,
            Quat::from_rotation_z(-0.3),
            velocity,
            spin,
        );
        for frame in 1..=6 {
            world.interpolate_remote(1.0 / 120.0, Some(1));
            cache.refresh(&mut world);
            cache.blend_moving_parts(&world);
            let model = part_model_matrix(&cache.snapshots[0]);
            let center = Vec3::X * (0.025 * frame as f32);
            let up = Quat::from_rotation_z(-0.05 * frame as f32) * Vec3::Y;
            assert!(model.transform_point3(Vec3::ZERO).distance(center) < 1e-5);
            assert!(model.transform_vector3(Vec3::Y).distance(up) < 1e-5);
        }
    }

    #[test]
    fn character_spawn_renders_attached_parts() {
        use asterune_game_core::World;
        use asterune_game_core::datamodel::RuntimeContext;

        let mut world = World::new_with_context(RuntimeContext::Client);
        let mut cache = PartRenderCache::default();
        cache.refresh(&mut world);

        let parts: Vec<u64> = (0..3)
            .map(|_| {
                let id = world.spawn(asterune_game_core::world_api::Object::block());
                world.set_instance_parent(id, Some(world.world_root_id()));
                id
            })
            .collect();
        let live = cache.refresh(&mut world);
        assert_eq!(live, parts.len());
        for id in parts {
            assert!(cache.snapshots.iter().any(|state| state.id == id));
        }
    }

    #[test]
    fn movement_marks_parts_as_body() {
        use asterune_game_core::World;
        use asterune_game_core::datamodel::RuntimeContext;
        use asterune_game_core::instance::object::BuiltinComponent;

        let mut world = World::new_with_context(RuntimeContext::Client);
        let block = || asterune_game_core::world_api::Object::block().anchored();
        let root = world.spawn(block());
        let limb = world.spawn(block());
        world.set_instance_parent(limb, Some(root));
        let prop = world.spawn(block());
        let mut cache = PartRenderCache::default();
        cache.refresh(&mut world);
        let body = |cache: &PartRenderCache, id: u64| {
            let state = cache.snapshots.iter().find(|state| state.id == id);
            state.expect("drawn").body
        };
        assert!(!body(&cache, root) && !body(&cache, limb));

        world
            .instances_mut()
            .add_builtin(root, BuiltinComponent::Movement(Box::default()))
            .unwrap();
        cache.refresh(&mut world);
        assert!(body(&cache, root), "the mover");
        assert!(body(&cache, limb), "what hangs from it");
        assert!(!body(&cache, prop));
    }

    #[test]
    fn hidden_avatar_tracks_controlled_object() {
        use asterune_game_core::World;
        use asterune_game_core::datamodel::RuntimeContext;

        let mut world = World::new_with_context(RuntimeContext::Client);
        world.add_player(7, "Ada");
        world.set_local_player_id(Some(7));
        let block = || asterune_game_core::world_api::Object::block().anchored();
        let [first, second] = [0; 2].map(|_| {
            let root = world.spawn(block());
            let limb = world.spawn(block());
            world.set_instance_parent(limb, Some(root));
            [root, limb]
        });
        let mut cache = PartRenderCache {
            hide_avatars: true,
            ..Default::default()
        };
        let mut drawn = |world: &mut World| {
            cache.refresh(world);
            let mut ids: Vec<u64> = cache.snapshots.iter().map(|state| state.id).collect();
            ids.sort_unstable();
            ids
        };
        assert_eq!(drawn(&mut world), [first, second].concat());
        world.control(7, Some(first[0])).unwrap();
        assert_eq!(drawn(&mut world), second);
        world.control(7, Some(second[0])).unwrap();
        assert_eq!(drawn(&mut world), first);
    }

    #[test]
    fn static_requires_anchored_opaque() {
        let mut value = part();
        assert!(value.is_static());
        value.anchored = false;
        assert!(!value.is_static());
        value.anchored = true;
        value.transparency = 0.5;
        assert!(!value.is_static());
    }

    #[test]
    fn static_excludes_body_parts() {
        let mut value = part();
        value.body = true;
        assert!(!value.is_static());
    }

    #[test]
    fn bucket_orders_casters_first() {
        let instance = |depth: f32| {
            StaticInstance::particle(Mat4::IDENTITY, [1.0; 4], 0, depth, glam::Vec3::ZERO)
        };
        let mut bucket = InstanceBucket::default();
        bucket.push(instance(1.0), false);
        bucket.push(instance(2.0), true);
        bucket.push(instance(3.0), false);
        bucket.push(instance(4.0), true);
        let gfx = match Gfx::new_offscreen(8, 8) {
            Ok(gfx) => gfx,
            Err(_) => return,
        };
        let group = bucket.into_group(Geometry::new(&gfx, &[], &[]));
        assert_eq!(group.caster_count, 2);
        assert_eq!(group.instances.len(), 4);
        let depths: Vec<f32> = group
            .instances
            .iter()
            .map(StaticInstance::sort_depth)
            .collect();
        assert_eq!(depths, [2.0, 4.0, 1.0, 3.0]);
    }

    #[test]
    fn static_cell_bounds_contain_parts() {
        let mut cell = StaticCellBuilder::default();
        cell.include(Vec3::new(10.0, 0.0, 0.0), 2.0);
        cell.include(Vec3::new(-10.0, 4.0, 0.0), 1.0);
        let bounds = cell.bounds();
        for (position, radius) in [
            (Vec3::new(10.0, 0.0, 0.0), 2.0),
            (Vec3::new(-10.0, 4.0, 0.0), 1.0),
        ] {
            assert!(bounds.center.distance(position) + radius <= bounds.radius + 1e-4);
        }
    }

    #[test]
    fn part_shapes_have_batch_buckets() {
        for shape in [
            Shape::Ball,
            Shape::Block,
            Shape::Cylinder,
            Shape::Wedge,
            Shape::CornerWedge,
            Shape::Truss,
            Shape::Prism,
            Shape::Pyramid,
            Shape::Ramp,
            Shape::InvertedRamp,
        ] {
            let index = usize::from(shape_index(shape));
            assert!(index < BATCHED_SHAPES.len());
            assert_eq!(BATCHED_SHAPES[index], shape);
        }
    }

    #[test]
    fn signature_tracks_render_affecting_changes() {
        let value = part();
        let original = StaticPartSignature::from(&value);
        let mut changed = value.clone();
        changed.position.x = 1.0;
        assert_ne!(original, StaticPartSignature::from(&changed));
        changed = value.clone();
        changed.material = 2;
        assert_ne!(original, StaticPartSignature::from(&changed));
        changed = value;
        changed.transparency = 0.5;
        assert_ne!(original, StaticPartSignature::from(&changed));
    }

    #[test]
    fn signature_tracks_membership() {
        let value = part();
        let original = StaticPartSignature::from(&value);
        let mut changed = value.clone();
        changed.cast_shadow = false;
        assert!(changed.is_static());
        assert_ne!(original, StaticPartSignature::from(&changed));
        changed = value.clone();
        changed.render_layer = asterune_game_core::enums::RENDER_LAYER_VIEWMODEL;
        assert!(!changed.is_static(), "the transition under test");
        assert_ne!(original, StaticPartSignature::from(&changed));
        changed = value.clone();
        changed.custom = Some(CustomMeshRequest {
            mesh_id: "astassetid://1".to_owned(),
            texture_id: String::new(),
            use_part_color: false,
        });
        assert_ne!(original, StaticPartSignature::from(&changed));
        changed = value.clone();
        changed.geometry = Some(std::sync::Arc::new(
            asterune_game_core::instance::BakedGeometry::default(),
        ));
        assert_ne!(original, StaticPartSignature::from(&changed));
        let _ = value;
    }
}
