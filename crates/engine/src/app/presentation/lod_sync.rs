use std::collections::HashMap;
use std::rc::Rc;

use asterune_game_core::instance::BuildIdHasher;
use glam::Vec3;

use crate::app::asset_loader::AssetKind;
use crate::app::state::EngineState;
use crate::app::static_batch::{PartLod, PartRenderState};
use crate::render::mip_chain::MipContent;
use crate::render::{ENTITY_IMPOSTOR_SLOTS, GpuMesh, ImpostorInstance, MeshLods, RangeFade};
use crate::{render, settings};

#[derive(Default)]
pub(crate) struct PartLods {
    states: HashMap<u64, crate::render::LodState, BuildIdHasher>,
    pub(super) impostors: ImpostorBook,
    eye: Vec3,
    field_of_view: f32,
    seconds: f32,
    detail: f32,
    reach_scale: f32,
    camera_changed: bool,
}

impl PartLods {
    pub(super) fn begin_frame(&mut self, eye: Vec3, field_of_view: f32, seconds: f32) {
        let detail = settings::current().profile().mesh_detail;
        self.camera_changed =
            self.eye != eye || self.field_of_view != field_of_view || self.detail != detail;
        self.eye = eye;
        self.field_of_view = field_of_view;
        self.seconds = seconds;
        for slot in self.impostors.slots.values_mut() {
            slot.ready = (slot.ready + seconds.max(0.0) / 0.4).min(1.0);
        }
        self.detail = detail;
        self.reach_scale =
            ((field_of_view * 0.5).tan().max(1e-3) / detail.max(f32::MIN_POSITIVE)).powi(2);
    }

    pub(super) fn reach(
        &self,
        id: u64,
        mesh: &GpuMesh,
        lods: &MeshLods,
        lod: PartLod,
    ) -> Option<(f32, f32)> {
        if lod.mode == MODEL_LOD_IMPOSTOR || lod.range > 0.0 || mesh.lod_echo.is_some() {
            return None;
        }
        let levels = lods.level_count();
        if levels == 1 || lod.mode == MODEL_LOD_DISABLED {
            return Rc::ptr_eq(&mesh.geometry, lods.level(0)).then_some((-1.0, f32::INFINITY));
        }
        let state = self.states.get(&id).filter(|state| state.from.is_none())?;
        Some(crate::render::lod_reach(
            mesh.world_sphere().1,
            state.level,
            levels,
        ))
    }

    pub(super) fn keeps(&self, center: Vec3, reach: (f32, f32)) -> bool {
        let distance = center.distance_squared(self.eye) * self.reach_scale;
        !self.camera_changed || (reach.0 < distance && distance <= reach.1)
    }

    pub(super) fn levels_arrived(&mut self) {
        self.camera_changed = true;
    }

    pub(super) fn apply_unchanged(
        &mut self,
        id: u64,
        mesh: &mut GpuMesh,
        lods: &Rc<MeshLods>,
        lod: PartLod,
    ) {
        if lod.mode != MODEL_LOD_IMPOSTOR {
            let settled_level =
                lod.mode != MODEL_LOD_DISABLED || Rc::ptr_eq(&mesh.geometry, lods.level(0));
            if mesh.lod_echo.is_none()
                && (lods.level_count() == 1 || lod.mode == MODEL_LOD_DISABLED && settled_level)
                && lod.range <= 0.0
            {
                return;
            }
            if !self.camera_changed
                && settled_level
                && self.states.get(&id).is_none_or(|s| s.from.is_none())
            {
                return;
            }
        }
        self.apply(id, mesh, Some(lods), lod);
    }

    pub(super) fn apply(
        &mut self,
        id: u64,
        mesh: &mut GpuMesh,
        lods: Option<&Rc<MeshLods>>,
        lod: PartLod,
    ) {
        use crate::render::{LodState, RangeFade, lod_level, range_fade};
        let levels = lods.filter(|lods| lods.level_count() > 1 || lods.far_shadow().is_some());
        if mesh.levels.as_ref().map(Rc::as_ptr) != levels.map(Rc::as_ptr) {
            mesh.levels = levels.cloned();
        }
        let (center, radius) = mesh.world_sphere();
        let impostor = self.impostors.part_view(lod);
        let (distance, fade) = match impostor {
            Some(model) => {
                let distance = model.center().distance(self.eye);
                (distance.min(model.range * CARD_START), model.fade)
            }
            None => {
                let distance = center.distance(self.eye);
                (distance, range_fade(distance, lod.range))
            }
        };
        mesh.pictured = impostor.is_some();
        mesh.set_hidden(fade == RangeFade::Gone, mesh.pictured);
        let levels = lods.map_or(1, |lods| lods.level_count());
        let mut share = 1.0;
        mesh.lod_echo = None;
        match lods.filter(|_| levels > 1) {
            Some(lods) => {
                let wanted = if lod.mode == MODEL_LOD_DISABLED {
                    0
                } else {
                    lod_level(radius * self.detail, distance, self.field_of_view, levels)
                };
                let seconds = self.seconds;
                let state = self
                    .states
                    .entry(id)
                    .or_insert_with(|| LodState::new(wanted));
                state.step(wanted, seconds);
                mesh.geometry = Rc::clone(lods.level(state.level));
                if let Some(from) = state.from.map(|from| lods.level(from))
                    && !Rc::ptr_eq(from, &mesh.geometry)
                {
                    mesh.lod_echo = Some(Rc::clone(from));
                    share = state.share();
                }
            }
            None => {
                self.states.remove(&id);
            }
        }
        if let RangeFade::Fading(gone) = fade {
            mesh.lod_echo = None;
            share = 1.0 - gone;
        }
        mesh.set_lod_fade(share);
    }

    pub(crate) fn level(&self, id: u64) -> usize {
        self.states.get(&id).map_or(0, |state| state.level)
    }

    pub(super) fn retain(&mut self, live: impl Fn(u64) -> bool) {
        self.states.retain(|id, _| live(*id));
    }

    pub(crate) fn clear(&mut self) {
        self.states.clear();
        self.impostors.clear();
    }
}

#[cfg(test)]
mod imported_scene_tests {
    use super::*;

    #[test]
    fn static_geometry_updates_visibility_and_lod_fades() {
        let Ok(gfx) = crate::render::Gfx::new_offscreen(8, 8) else {
            eprintln!("skipping LOD validation: no compatible GPU adapter");
            return;
        };
        let (vertices, indices) = crate::mesh::cuboid(Vec3::ONE);
        let full = crate::render::Geometry::new(&gfx, &vertices, &indices);
        let lods = crate::render::MeshLods::upload(
            &gfx,
            full.clone(),
            &vertices,
            &vec![indices[..18].to_vec()].into(),
        );
        let mut mesh = GpuMesh::new(&gfx, full, None, [1.0; 4], [1.0; 2], false, 0);
        mesh.write_model(&gfx, glam::Mat4::IDENTITY);
        let mut state = PartLods::default();
        let lod = PartLod {
            range: 1000.0,
            ..Default::default()
        };
        state.begin_frame(Vec3::new(0.0, 0.0, 2.0), 1.0, 0.1);
        state.apply(1, &mut mesh, Some(&lods), lod);
        assert!(Rc::ptr_eq(&mesh.geometry, lods.level(0)));
        state.begin_frame(Vec3::new(0.0, 0.0, 900.0), 1.0, 0.1);
        state.apply_unchanged(1, &mut mesh, &lods, lod);
        assert!(Rc::ptr_eq(&mesh.geometry, lods.level(1)));
        assert!(mesh.lod_echo.is_some());
        for _ in 0..5 {
            state.begin_frame(Vec3::new(0.0, 0.0, 900.0), 1.0, 0.1);
            state.apply_unchanged(1, &mut mesh, &lods, lod);
        }
        assert!(
            mesh.lod_echo.is_none(),
            "a stationary camera must finish the fade"
        );
        state.begin_frame(Vec3::new(0.0, 0.0, 1100.0), 1.0, 0.1);
        state.apply_unchanged(1, &mut mesh, &lods, lod);
        assert!(mesh.is_hidden());
        state.begin_frame(Vec3::new(0.0, 0.0, 2.0), 1.0, 0.1);
        state.apply_unchanged(1, &mut mesh, &lods, lod);
        assert!(!mesh.is_hidden());
        assert!(Rc::ptr_eq(&mesh.geometry, lods.level(0)));
        let disabled = PartLod {
            mode: MODEL_LOD_DISABLED,
            ..Default::default()
        };
        state.apply(1, &mut mesh, Some(&lods), disabled);
        for _ in 0..10 {
            state.begin_frame(Vec3::new(0.0, 0.0, 2.0), 1.0, 0.1);
            state.apply_unchanged(1, &mut mesh, &lods, disabled);
        }
        assert!(
            mesh.lod_echo.is_none(),
            "disabling LOD during a fade must settle"
        );
        assert!(Rc::ptr_eq(&mesh.geometry, lods.level(0)));
    }

    #[test]
    fn stationary_camera_picks_up_new_lods() {
        let Ok(gfx) = crate::render::Gfx::new_offscreen(8, 8) else {
            eprintln!("skipping LOD validation: no compatible GPU adapter");
            return;
        };
        let (vertices, indices) = crate::mesh::cuboid(Vec3::ONE);
        let full = crate::render::Geometry::new(&gfx, &vertices, &indices);
        let whole = crate::render::MeshLods::upload(&gfx, full.clone(), &[], &Default::default());
        let mut mesh = GpuMesh::new(&gfx, full.clone(), None, [1.0; 4], [1.0; 2], false, 0);
        mesh.write_model(&gfx, glam::Mat4::IDENTITY);
        let mut state = PartLods::default();
        let far = Vec3::new(0.0, 0.0, 900.0);
        state.begin_frame(far, 1.0, 0.1);
        state.apply(1, &mut mesh, Some(&whole), PartLod::default());
        state.begin_frame(far, 1.0, 0.1);
        state.apply_unchanged(1, &mut mesh, &whole, PartLod::default());

        let made =
            crate::render::MeshLods::upload(&gfx, full, &[], &vec![indices[..18].to_vec()].into());
        state.begin_frame(far, 1.0, 0.1);
        state.levels_arrived();
        state.apply_unchanged(1, &mut mesh, &made, PartLod::default());
        assert!(
            Rc::ptr_eq(&mesh.geometry, made.level(1)),
            "far off, it wears the simpler level at once"
        );
    }
}

pub(crate) const MODEL_LOD_DISABLED: u8 = 1;
pub(crate) const MODEL_LOD_IMPOSTOR: u8 = 2;

const IMPOSTOR_CAPTURES_PER_FRAME: usize = 4;
const CARD_START: f32 = 0.8;
const CAPTURE_START: f32 = 0.5;

fn card_fade(distance: f32, range: f32, ready: f32) -> RangeFade {
    if range <= 0.0 || distance <= range * CARD_START || ready <= 0.0 {
        return RangeFade::Whole;
    }
    let t = ((distance / range - CARD_START) / (1.0 - CARD_START)).min(ready);
    if t >= 1.0 {
        RangeFade::Gone
    } else {
        RangeFade::Fading(t * t * (3.0 - 2.0 * t))
    }
}

struct ImpostorModel {
    low: Vec3,
    high: Vec3,
    range: f32,
    fade: RangeFade,
    key: u64,
    parts: Vec<usize>,
    frame: ModelFrame,
}

impl ImpostorModel {
    fn center(&self) -> Vec3 {
        (self.low + self.high) * 0.5
    }
}

#[derive(Clone, Copy, Debug)]
struct ModelFrame {
    origin: Vec3,
    yaw: f32,
    unit: f32,
    reference: (f32, u64),
}

impl Default for ModelFrame {
    fn default() -> Self {
        Self {
            origin: Vec3::ZERO,
            yaw: 0.0,
            unit: 1.0,
            reference: (f32::MIN, u64::MAX),
        }
    }
}

impl ModelFrame {
    fn consider(&mut self, snapshot: &PartRenderState) {
        self.consider_part(
            snapshot.id,
            snapshot.position,
            snapshot.rotation,
            snapshot.size,
        );
    }

    fn consider_part(&mut self, id: u64, position: Vec3, rotation: glam::Quat, size: Vec3) {
        let size = size.length();
        let (best_size, best_id) = self.reference;
        if size > best_size || (size == best_size && id < best_id) {
            *self = Self {
                origin: position,
                yaw: yaw_of(rotation),
                unit: size.max(1e-4),
                reference: (size, id),
            };
        }
    }

    fn unturn(self) -> glam::Quat {
        glam::Quat::from_rotation_y(-self.yaw)
    }

    fn to_local(self, point: Vec3) -> Vec3 {
        self.unturn() * (point - self.origin) / self.unit
    }

    fn to_world(self, local: Vec3) -> Vec3 {
        self.origin + glam::Quat::from_rotation_y(self.yaw) * (local * self.unit)
    }
}

fn yaw_of(rotation: glam::Quat) -> f32 {
    let forward = rotation * Vec3::Z;
    if forward.x * forward.x + forward.z * forward.z > 0.01 {
        forward.x.atan2(forward.z)
    } else {
        let right = rotation * Vec3::X;
        (-right.z).atan2(right.x)
    }
}

struct ImpostorSlot {
    slot: u32,
    local_center: Vec3,
    local_extent: glam::Vec2,
    yaw: f32,
    last_used: u64,
    ready: f32,
}

#[derive(Default)]
pub(super) struct ImpostorBook {
    models: HashMap<u64, ImpostorModel, BuildIdHasher>,
    slots: HashMap<u64, ImpostorSlot, BuildIdHasher>,
    frame: u64,
    retake: bool,
}

impl ImpostorBook {
    pub(super) fn prepare(
        &mut self,
        snapshots: &[PartRenderState],
        indices: &[usize],
        eye: Vec3,
        pivot: impl Fn(u64) -> Option<(Vec3, glam::Quat)>,
    ) {
        if std::mem::take(&mut self.retake) {
            self.slots.clear();
        }
        self.frame += 1;
        self.models.clear();
        for &index in indices {
            let snapshot = &snapshots[index];
            let Some(model) = snapshot.lod.model else {
                continue;
            };
            let reach = Vec3::splat(snapshot.size.length() * 0.5);
            let entry = self.models.entry(model).or_insert_with(|| ImpostorModel {
                low: Vec3::splat(f32::MAX),
                high: Vec3::splat(f32::MIN),
                range: snapshot.lod.range,
                fade: RangeFade::Whole,
                key: 0,
                parts: Vec::new(),
                frame: ModelFrame::default(),
            });
            entry.low = entry.low.min(snapshot.position - reach);
            entry.high = entry.high.max(snapshot.position + reach);
            entry.parts.push(index);
            entry.frame.consider(snapshot);
        }
        for (&group, model) in self.models.iter_mut() {
            if let Some((origin, rotation)) = pivot(group) {
                model.frame.origin = origin;
                model.frame.yaw = yaw_of(rotation);
            }
        }
        for snapshot in indices.iter().map(|&index| &snapshots[index]) {
            let Some(model) = snapshot
                .lod
                .model
                .and_then(|model| self.models.get_mut(&model))
            else {
                continue;
            };
            model.key = model
                .key
                .wrapping_add(impostor_part_key(snapshot, &model.frame));
        }
        for model in self.models.values_mut() {
            if let Some(slot) = self.slots.get_mut(&model.key) {
                let distance = model.center().distance(eye);
                model.fade = card_fade(distance, model.range, slot.ready);
                if distance >= model.range * CAPTURE_START {
                    slot.last_used = self.frame;
                }
            }
        }
    }

    fn part_view(&self, lod: PartLod) -> Option<&ImpostorModel> {
        if lod.mode != MODEL_LOD_IMPOSTOR {
            return None;
        }
        self.models
            .get(&lod.model?)
            .filter(|model| model.range > 0.0)
    }

    fn allocate(&mut self, slots: u32) -> Option<u32> {
        let taken: std::collections::HashSet<u32> =
            self.slots.values().map(|slot| slot.slot).collect();
        if let Some(free) = (ENTITY_IMPOSTOR_SLOTS..slots).find(|slot| !taken.contains(slot)) {
            return Some(free);
        }
        let frame = self.frame;
        let (&key, _) = self
            .slots
            .iter()
            .filter(|(_, slot)| slot.last_used < frame)
            .min_by_key(|(_, slot)| slot.last_used)?;
        self.slots.remove(&key).map(|slot| slot.slot)
    }

    pub(super) fn retake(&mut self) {
        self.retake = true;
    }

    fn clear(&mut self) {
        self.models.clear();
        self.slots.clear();
    }
}

fn impostor_part_key(snapshot: &PartRenderState, frame: &ModelFrame) -> u64 {
    use std::hash::{Hash, Hasher};
    let mut hasher = rustc_hash::FxHasher::default();
    let quantize = |value: f32, step: f32| (value / step).round() as i64;
    for value in frame.to_local(snapshot.position).to_array() {
        quantize(value, 0.01).hash(&mut hasher);
    }
    for value in (snapshot.size / frame.unit).to_array() {
        quantize(value, 0.005).hash(&mut hasher);
    }
    let mut rotation = frame.unturn() * snapshot.rotation;
    if rotation.w < 0.0 {
        rotation = -rotation;
    }
    for value in rotation.to_array() {
        quantize(value, 0.002).hash(&mut hasher);
    }
    for value in snapshot.color {
        quantize(value, 1.0 / 255.0).hash(&mut hasher);
    }
    (snapshot.shape as u8).hash(&mut hasher);
    snapshot.material.hash(&mut hasher);
    snapshot
        .geometry
        .as_ref()
        .map(|geometry| geometry.key)
        .hash(&mut hasher);
    if let Some(custom) = &snapshot.custom {
        custom.mesh_id.hash(&mut hasher);
        custom.texture_id.hash(&mut hasher);
    }
    snapshot.geometry_texture.hash(&mut hasher);
    snapshot.surface.hash(&mut hasher);
    let key = hasher.finish();
    let key = (key ^ (key >> 32)).wrapping_mul(0xd6e8_feb8_6659_fd93);
    (key ^ (key >> 32)).wrapping_mul(0xd6e8_feb8_6659_fd93)
}

impl EngineState {
    fn dressed_meshes(
        &self,
        snapshots: &[PartRenderState],
        parts: &[usize],
    ) -> Option<Vec<&GpuMesh>> {
        let dressed = |&part: &usize| {
            let snapshot = &snapshots[part];
            let mesh = self
                .parts_view
                .meshes
                .get(&snapshot.id)
                .or_else(|| self.custom_meshes.meshes.get(&snapshot.id))
                .or_else(|| self.imported.meshes.get(&snapshot.id))?;
            let textured = snapshot.geometry_texture.is_empty()
                || mesh.texture_residency.is_some()
                || self.asset_loader.settled(
                    AssetKind::WornTexture(MipContent::Color),
                    &snapshot.geometry_texture,
                );
            let surfaced = snapshot.surface.is_none() || mesh.surface_sync_stamp.is_some();
            (textured && surfaced).then_some(mesh)
        };
        parts.iter().map(dressed).collect()
    }

    pub(super) fn sync_impostors(&mut self, snapshots: &[PartRenderState]) {
        let mut book = std::mem::take(&mut self.parts_view.lods.impostors);
        let frame = book.frame;
        let eye = self.parts_view.lods.eye;
        let mut captured = 0;
        let mut instances = Vec::new();
        let mut ids: Vec<(u64, f32)> = book
            .models
            .iter()
            .map(|(&id, model)| (id, model.center().distance_squared(eye)))
            .collect();
        let pictured = |model: &ImpostorModel| book.slots.contains_key(&model.key);
        if !book.models.values().all(pictured) {
            ids.sort_by(|a, b| a.1.total_cmp(&b.1));
        }
        for (id, _) in ids {
            let model = &book.models[&id];
            let center = model.center();
            let distance = center.distance(eye);
            if !book.slots.contains_key(&model.key) {
                if captured >= IMPOSTOR_CAPTURES_PER_FRAME || distance < model.range * CAPTURE_START
                {
                    continue;
                }
                let Some(meshes) = self.dressed_meshes(snapshots, &model.parts) else {
                    continue;
                };
                let key = model.key;
                let model_frame = model.frame;
                let extent = render::impostor_extent(
                    center,
                    meshes.iter().flat_map(|mesh| mesh.world_corners()),
                );
                let Some(slot) = book.allocate(self.gfx.impostor_slots()) else {
                    continue;
                };
                drop(meshes);
                if !self.gfx.make_impostor_room(slot) {
                    continue;
                }
                let Some(meshes) = self.dressed_meshes(snapshots, &book.models[&id].parts) else {
                    continue;
                };
                self.gfx.capture_impostor(slot, &meshes, center, extent);
                book.slots.insert(
                    key,
                    ImpostorSlot {
                        slot,
                        local_center: model_frame.to_local(center),
                        local_extent: extent / model_frame.unit,
                        yaw: model_frame.yaw,
                        last_used: frame,
                        ready: 0.0,
                    },
                );
                captured += 1;
            }
            let model = &book.models[&id];
            let Some(slot) = book.slots.get(&model.key) else {
                continue;
            };
            let share = match model.fade {
                RangeFade::Whole => continue,
                RangeFade::Fading(gone) => 1.0 - gone,
                RangeFade::Gone => 0.0,
            };
            let copy = model.frame;
            instances.push(
                ImpostorInstance::new(
                    copy.to_world(slot.local_center),
                    slot.local_extent * copy.unit,
                    slot.slot,
                    share,
                )
                .turned(copy.yaw - slot.yaw),
            );
        }
        self.gfx.set_impostors(&instances);
        self.parts_view.lods.impostors = book;
    }
}

#[cfg(test)]
mod impostor_frame_tests {
    use super::*;

    #[test]
    fn tree_card_blends_by_distance_after_capture() {
        assert_eq!(card_fade(104.0, 130.0, 1.0), RangeFade::Whole);
        assert_eq!(card_fade(130.0, 130.0, 1.0), RangeFade::Gone);
        assert_eq!(card_fade(180.0, 130.0, 0.0), RangeFade::Whole);
        for (distance, ready) in [(117.0, 1.0), (180.0, 0.5)] {
            let RangeFade::Fading(share) = card_fade(distance, 130.0, ready) else {
                panic!("expected both mesh and card");
            };
            assert!((share - 0.5).abs() < 1e-5);
        }
    }

    #[test]
    fn impostor_key_differs_for_swapped_part_colours() {
        let key = |colors: [[f32; 4]; 2]| {
            let parts = [0, 1].map(|index| PartRenderState {
                id: index as u64 + 1,
                position: Vec3::Y * index as f32,
                color: colors[index],
                lod: PartLod {
                    mode: MODEL_LOD_IMPOSTOR,
                    model: Some(1),
                    range: 100.0,
                },
                ..crate::app::static_batch::tests::part()
            });
            let mut book = ImpostorBook::default();
            book.prepare(&parts, &[0, 1], Vec3::ZERO, |_| None);
            book.models[&1].key
        };
        for shade in 0..64 {
            let light = [1.0, shade as f32 / 255.0, 0.5, 1.0];
            let dark = [0.1, 0.2, shade as f32 / 255.0, 1.0];
            assert_ne!(key([light, dark]), key([dark, light]), "shade {shade}");
        }
    }

    #[test]
    fn pending_card_prevents_texture_eviction() {
        let far = |x: f32| PartRenderState {
            position: Vec3::X * x,
            lod: PartLod {
                mode: MODEL_LOD_IMPOSTOR,
                model: Some(1),
                range: 100.0,
            },
            ..crate::app::static_batch::tests::part()
        };
        let mut book = ImpostorBook::default();
        let prepare = |book: &mut ImpostorBook, x: f32| {
            book.prepare(&[far(x)], &[0], Vec3::ZERO, |_| None);
        };
        prepare(&mut book, 60.0);
        let slot = ImpostorSlot {
            slot: ENTITY_IMPOSTOR_SLOTS,
            local_center: Vec3::ZERO,
            local_extent: glam::Vec2::ONE,
            yaw: 0.0,
            last_used: book.frame,
            ready: 1.0,
        };
        book.slots.insert(book.models[&1].key, slot);
        prepare(&mut book, 60.0);
        assert_eq!(book.allocate(ENTITY_IMPOSTOR_SLOTS + 1), None);
        prepare(&mut book, 40.0);
        assert_eq!(
            book.allocate(ENTITY_IMPOSTOR_SLOTS + 1),
            Some(ENTITY_IMPOSTOR_SLOTS)
        );
    }

    fn tree(at: Vec3, yaw: f32, scale: f32) -> Vec<(u64, Vec3, glam::Quat, Vec3)> {
        let turn = glam::Quat::from_rotation_y(yaw);
        [
            (Vec3::ZERO, glam::Quat::IDENTITY, Vec3::new(1.0, 8.0, 1.0)),
            (
                Vec3::new(0.6, 5.0, 0.2),
                glam::Quat::from_rotation_z(0.3),
                Vec3::new(4.0, 3.0, 4.0),
            ),
        ]
        .into_iter()
        .enumerate()
        .map(|(index, (offset, rotation, size))| {
            (
                index as u64,
                at + turn * (offset * scale),
                turn * rotation,
                size * scale,
            )
        })
        .collect()
    }

    fn local(parts: &[(u64, Vec3, glam::Quat, Vec3)]) -> Vec<(Vec3, glam::Quat, Vec3)> {
        let mut frame = ModelFrame::default();
        for &(id, position, rotation, size) in parts {
            frame.consider_part(id, position, rotation, size);
        }
        parts
            .iter()
            .map(|&(_, position, rotation, size)| {
                let mut turned = frame.unturn() * rotation;
                if turned.w < 0.0 {
                    turned = -turned;
                }
                (frame.to_local(position), turned, size / frame.unit)
            })
            .collect()
    }

    #[test]
    fn transformed_instances_match_in_local_space() {
        let original = local(&tree(Vec3::new(10.0, 0.0, 4.0), 0.0, 1.0));
        let copy = local(&tree(Vec3::new(-50.0, 3.0, 80.0), 2.2, 1.5));
        for ((a_at, a_turn, a_size), (b_at, b_turn, b_size)) in original.iter().zip(&copy) {
            assert!(a_at.distance(*b_at) < 1e-4, "{a_at} vs {b_at}");
            assert!(
                a_turn.dot(*b_turn).abs() > 1.0 - 1e-5,
                "{a_turn} vs {b_turn}"
            );
            assert!(a_size.distance(*b_size) < 1e-4, "{a_size} vs {b_size}");
        }
    }

    #[test]
    fn frame_positions_instance_texture_in_world_space() {
        let mut captured = ModelFrame::default();
        for (id, position, rotation, size) in tree(Vec3::ZERO, 0.4, 1.0) {
            captured.consider_part(id, position, rotation, size);
        }
        let mut copy = ModelFrame::default();
        for (id, position, rotation, size) in tree(Vec3::new(20.0, 0.0, 0.0), 1.9, 2.0) {
            copy.consider_part(id, position, rotation, size);
        }
        let canopy = glam::Quat::from_rotation_y(0.4) * Vec3::new(0.6, 5.0, 0.2);
        let expected = Vec3::new(20.0, 0.0, 0.0)
            + glam::Quat::from_rotation_y(1.9) * (Vec3::new(0.6, 5.0, 0.2) * 2.0);
        assert!(copy.to_world(captured.to_local(canopy)).distance(expected) < 1e-3);
        assert!((copy.yaw - captured.yaw - 1.5).abs() < 1e-4);
    }
}
