use std::collections::{HashMap, HashSet};
use std::rc::Rc;
use std::sync::Arc;

use asterune_game_core::World;
use asterune_game_core::devtools::{self, ViewTint};
use asterune_game_core::instance::InstanceId;
use asterune_game_core::instance::object::ColliderSource;
use glam::Vec3;
use serde::Serialize;

use super::{Dressed, EditorGeometryKey, EditorPart, EditorScene};
use crate::app;
use crate::app::lod_workers::LodWorkers;
use crate::mesh::Vertex;
use crate::render::{self, Gfx, LodIndices, MeshFigures, MeshLods};

#[derive(Default)]
pub(super) struct EditorLods {
    chains: HashMap<u64, Rc<MeshLods>>,
    building: HashSet<u64>,
    workers: Option<Option<LodWorkers>>,
    forced: Option<usize>,
    drawn: HashMap<InstanceId, usize>,
    far: HashMap<InstanceId, FarDrawn>,
    swapped: bool,
}

struct FarDrawn {
    mesh: render::GpuMesh,
    look: app::FarPart,
    dressed: Dressed,
}

impl EditorLods {
    pub(super) fn wear_small_copies(&mut self, gfx: &Gfx, copies: &mut render::SmallCopies) {
        for far in self.far.values_mut() {
            far.dressed = Dressed::in_small_copies(&mut far.mesh, gfx, copies);
        }
    }
}

#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct LodStats {
    pub levels: usize,
    /// The level drawn now, when every selected mesh draws the same one.
    pub level: Option<usize>,
    /// The level forced on every mesh.
    pub forced: Option<usize>,
    /// Its LOD group turns levels off.
    pub disabled: bool,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct MeshStats {
    pub objects: usize,
    /// At full detail.
    pub full: MeshFigures,
    /// As drawn now.
    pub drawn: MeshFigures,
    pub materials: usize,
    pub texture_bytes: u64,
    /// One Object: its size; more: the box around them all (metres).
    pub size: [f32; 3],
    pub lod: Option<LodStats>,
    /// Each kind of collider among them ("Exact", "Hull", "Box",
    /// "Primitive", "None").
    pub colliders: Vec<&'static str>,
    pub lightmap: Option<[u32; 2]>,
}

fn lightmap_texels(
    bake: &asterune_game_core::baked_lighting::LightmapBake,
    index: usize,
) -> [u32; 2] {
    let (low, high) = bake.objects[index].vertices.iter().fold(
        ([f32::INFINITY; 2], [f32::NEG_INFINITY; 2]),
        |(low, high), vertex| {
            (
                [low[0].min(vertex.uv2[0]), low[1].min(vertex.uv2[1])],
                [high[0].max(vertex.uv2[0]), high[1].max(vertex.uv2[1])],
            )
        },
    );
    let size = bake.page_size as f32;
    [0, 1].map(|axis| ((high[axis] - low[axis]).max(0.0) * size).round() as u32)
}

fn lod_disabled(world: &World, id: InstanceId) -> bool {
    app::part_lod(world, id).mode == app::MODEL_LOD_DISABLED
}

fn levels_of(
    baked: &asterune_game_core::instance::geometry::BakedGeometry,
    double_sided: bool,
) -> LodIndices {
    let vertices: Vec<Vertex> = baked
        .vertices
        .iter()
        .map(|vertex| Vertex {
            position: vertex.position,
            normal: vertex.normal,
            uv: vertex.uv,
            color: Vertex::linear_color(vertex.color),
            ..Vertex::PLAIN
        })
        .collect();
    render::lod_indices(&vertices, &baked.indices, true, double_sided)
}

impl EditorScene {
    pub fn set_forced_lod(&mut self, level: Option<usize>) {
        self.lods.forced = level;
    }

    pub(super) fn mesh_lod(&self, id: InstanceId) -> usize {
        self.lods.drawn.get(&id).copied().unwrap_or(0)
    }

    fn lods_shown(&self) -> bool {
        self.lods.forced.is_some() || devtools::view_tint(self.view_mode()) == Some(ViewTint::Lod)
    }

    pub fn sync_lods(&mut self, gfx: &Gfx) -> bool {
        let shown = self.lods_shown();
        self.lods.drawn.clear();
        let Some(world) = self.world.as_ref() else {
            return false;
        };
        let mut levels: HashMap<u64, LodIndices> = HashMap::new();
        if let Some(Some(workers)) = &self.lods.workers {
            for (key, made) in workers.finished() {
                self.lods.building.remove(&key);
                levels.insert(key, made);
            }
        }
        let selected = self
            .selected_parts_lookup
            .get_or_init(|| self.selected_parts.iter().flatten().copied().collect());
        let mut live = HashSet::new();
        let mut pending = false;
        let eye = self.camera.eye();
        let fov = self.camera.field_of_view();
        for (source, mesh) in self.mesh_sources.iter().zip(&mut self.meshes) {
            let EditorGeometryKey::Baked(key) = source.key else {
                continue;
            };
            live.insert(key);
            let wanted = shown || selected.contains(&source.id);
            let chain = match self.lods.chains.get(&key) {
                Some(chain) => Rc::clone(chain),
                None => match levels.remove(&key) {
                    Some(made) => {
                        let chain = MeshLods::upload(gfx, Rc::clone(&mesh.geometry), &[], &made);
                        self.lods.chains.insert(key, Rc::clone(&chain));
                        chain
                    }
                    None => {
                        pending |= wanted;
                        if wanted
                            && !self.lods.building.contains(&key)
                            && let Some(drawable) = world.drawable(source.id)
                            && let Some(geometry) = EditorPart::of(world, drawable).geometry
                        {
                            let workers = self
                                .lods
                                .workers
                                .get_or_insert_with(|| LodWorkers::start("editor-lods"));
                            let baked = Arc::clone(geometry.baked());
                            let surface = drawable.renderable.surface.as_deref();
                            let double_sided = surface.is_some_and(|surface| surface.double_sided);
                            match workers {
                                Some(workers) => {
                                    workers.send(key, move || levels_of(&baked, double_sided));
                                    self.lods.building.insert(key);
                                }
                                None => {
                                    levels.insert(key, levels_of(&baked, double_sided));
                                }
                            }
                        }
                        continue;
                    }
                },
            };
            let level = if !shown || lod_disabled(world, source.id) {
                0
            } else {
                match self.lods.forced {
                    Some(level) => level.min(chain.level_count() - 1),
                    None => {
                        let (centre, radius) = mesh.world_sphere();
                        render::lod_level(radius, centre.distance(eye), fov, chain.level_count())
                    }
                }
            };
            mesh.levels = shown.then(|| Rc::clone(&chain));
            let geometry = chain.level(level);
            if !Rc::ptr_eq(&mesh.geometry, geometry) {
                mesh.geometry = Rc::clone(geometry);
                self.lods.swapped = true;
            }
            if wanted {
                self.lods.drawn.insert(source.id, level);
            }
        }
        self.lods.chains.retain(|key, _| live.contains(key));
        pending | self.sync_far_looks(gfx)
    }

    pub fn take_lods_swapped(&mut self) -> bool {
        std::mem::take(&mut self.lods.swapped)
    }

    pub(super) fn far_meshes(&self) -> impl Iterator<Item = &render::GpuMesh> {
        self.lods.far.values().map(|far| &far.mesh)
    }

    fn sync_far_looks(&mut self, gfx: &Gfx) -> bool {
        let Some(world) = self.world.as_ref() else {
            self.lods.far.clear();
            return false;
        };
        let mut worn = HashSet::new();
        let mut pending = false;
        for (source, mesh) in self.mesh_sources.iter().zip(&mut self.meshes) {
            let level = self.lods.drawn.get(&source.id).copied().unwrap_or(0);
            let look = (level > 0)
                .then(|| app::part_far_look(world, source.id))
                .flatten()
                .filter(|look| level >= look.from_level);
            let Some(look) = look else {
                mesh.set_hidden(false, false);
                continue;
            };
            let Some(drawable) = world.drawable(source.id) else {
                continue;
            };
            let far = match self.lods.far.remove(&source.id) {
                Some(far) if far.look == look => far,
                _ => {
                    let mut part = EditorPart::of(world, drawable);
                    part.color = [1.0, 1.0, 1.0, 1.0];
                    part.material_variant = "";
                    part.texture = "";
                    let pictures = super::PartPictures {
                        texture: String::new(),
                        surface: Some(look.surface.clone()),
                    };
                    let mut far = render::GpuMesh::new(
                        gfx,
                        Rc::clone(&mesh.geometry),
                        None,
                        part.color,
                        [1.0, 1.0],
                        false,
                        1,
                    );
                    super::drawing::fit_far_mesh(
                        gfx,
                        &mut far,
                        Rc::clone(&mesh.geometry),
                        &part,
                        &pictures,
                    );
                    FarDrawn {
                        mesh: far,
                        look,
                        dressed: Dressed::Loading,
                    }
                }
            };
            let mut far = far;
            if !Rc::ptr_eq(&far.mesh.geometry, &mesh.geometry) {
                far.mesh.geometry = Rc::clone(&mesh.geometry);
            }
            if far.dressed != Dressed::Whole && !self.covered {
                let store = self.pictures.get_or_insert_with(app::PartTextureStore::new);
                store.poll();
                let mut textures = store.view(gfx);
                let maps = textures.resolve_surface_maps(&far.look.surface);
                let done = textures.surface_maps.settled(&far.look.surface);
                pending |= !done;
                let shown = done || far.dressed != Dressed::SmallCopies;
                if shown && far.mesh.surface_key() != Some(maps.key) {
                    far.mesh.set_surface_maps(
                        gfx,
                        maps.color.as_deref(),
                        maps.normal.as_deref(),
                        maps.surface.as_deref(),
                        maps.emissive.as_deref(),
                        maps.flags,
                    );
                    far.mesh.set_surface_key(maps.key);
                    far.mesh
                        .set_surface_appearance_slot(far.look.surface.material_slot);
                }
                if shown {
                    far.mesh.surface_residency = Some(maps);
                    far.dressed = if done {
                        Dressed::Whole
                    } else {
                        Dressed::Loading
                    };
                }
            }
            if let Some(model) = mesh.model() {
                far.mesh.write_model(gfx, model);
            }
            mesh.set_hidden(true, false);
            worn.insert(source.id);
            self.lods.far.insert(source.id, far);
        }
        self.lods.far.retain(|id, _| worn.contains(id));
        pending
    }

    pub fn mesh_stats(&self) -> Option<MeshStats> {
        let key = self.mesh_stats_key();
        if let Some((held, stats)) = &*self.mesh_stats_held.borrow()
            && *held == key
        {
            return stats.clone();
        }
        let stats = self.measure_mesh_stats();
        *self.mesh_stats_held.borrow_mut() = Some((key, stats.clone()));
        stats
    }

    fn mesh_stats_key(&self) -> u64 {
        use std::hash::{BuildHasher, Hash, Hasher};
        let state =
            std::hash::BuildHasherDefault::<std::collections::hash_map::DefaultHasher>::default();
        let mut hasher = state.build_hasher();
        self.revision.hash(&mut hasher);
        self.selected_parts.hash(&mut hasher);
        self.lods.forced.hash(&mut hasher);
        self.lods.chains.len().hash(&mut hasher);
        let drawn = self
            .lods
            .drawn
            .iter()
            .fold(0u64, |sum, entry| sum.wrapping_add(state.hash_one(entry)));
        drawn.hash(&mut hasher);
        self.mesh_sources
            .iter()
            .filter(|source| source.dressed == Dressed::Whole)
            .count()
            .hash(&mut hasher);
        self.meshes.len().hash(&mut hasher);
        self.lightmaps
            .as_ref()
            .map(|bake| std::sync::Arc::as_ptr(bake) as *const () as usize)
            .hash(&mut hasher);
        hasher.finish()
    }

    fn measure_mesh_stats(&self) -> Option<MeshStats> {
        let world = self.world.as_ref()?;
        let ids: Vec<InstanceId> = self.selected_parts.iter().flatten().copied().collect();
        if ids.is_empty() {
            return None;
        }
        let at: HashMap<InstanceId, usize> = self
            .mesh_sources
            .iter()
            .enumerate()
            .map(|(index, source)| (source.id, index))
            .collect();
        let mut stats = MeshStats::default();
        let mut textures = HashSet::new();
        let mut materials = HashSet::new();
        let mut colliders = Vec::new();
        let (mut low, mut high) = (Vec3::splat(f32::INFINITY), Vec3::splat(f32::NEG_INFINITY));
        let mut levels = 0;
        let mut drawn_levels = HashSet::new();
        let mut measured = true;
        let mut disabled = false;
        let mut any_mesh = false;
        for id in &ids {
            let Some(drawable) = world.drawable(*id) else {
                continue;
            };
            let collider = drawable
                .object
                .collider
                .as_ref()
                .map_or("None", |collider| match &collider.source {
                    ColliderSource::Primitive { .. } => "Primitive",
                    ColliderSource::FromGeometry { fidelity } => fidelity.name(),
                });
            let part = EditorPart::of(world, drawable);
            stats.objects += 1;
            let rotation = part.rotation;
            let half = part.size * 0.5;
            for corner in 0..8 {
                let sign = Vec3::new(
                    if corner & 1 == 0 { -1.0 } else { 1.0 },
                    if corner & 2 == 0 { -1.0 } else { 1.0 },
                    if corner & 4 == 0 { -1.0 } else { 1.0 },
                );
                let point = part.position + rotation * (half * sign);
                low = low.min(point);
                high = high.max(point);
            }
            if ids.len() == 1 {
                stats.size = part.size.to_array();
            }
            if !colliders.contains(&collider) {
                colliders.push(collider);
            }
            match part
                .geometry
                .map(|geometry| geometry.baked())
                .filter(|baked| !baked.is_empty())
            {
                Some(baked) => {
                    for section in &baked.sections {
                        materials.insert((
                            u32::from(section.material),
                            part.material_variant.to_owned(),
                        ));
                    }
                }
                None => {
                    materials.insert((
                        u32::from(part.material) | 0x1_0000,
                        part.material_variant.to_owned(),
                    ));
                }
            }
            let Some(&index) = at.get(id) else {
                continue;
            };
            let mesh = &self.meshes[index];
            let source = &self.mesh_sources[index];
            stats.drawn += mesh.geometry.figures();
            for view in mesh.texture_views() {
                if textures.insert(Rc::as_ptr(&view)) {
                    stats.texture_bytes += render::texture_bytes(view.texture());
                }
            }
            if ids.len() == 1
                && let EditorGeometryKey::Lightmapped(_, index) = source.key
                && let Some(bake) = self
                    .lightmaps
                    .as_deref()
                    .and_then(|bake| bake.as_lightmaps())
            {
                stats.lightmap = Some(lightmap_texels(bake, index));
            }
            let EditorGeometryKey::Baked(key) = source.key else {
                stats.full += mesh.geometry.figures();
                levels = levels.max(1);
                drawn_levels.insert(0);
                continue;
            };
            any_mesh = true;
            disabled |= lod_disabled(world, *id);
            match self.lods.chains.get(&key) {
                Some(chain) => {
                    stats.full += chain.level(0).figures();
                    levels = levels.max(chain.level_count());
                    drawn_levels.insert(self.mesh_lod(*id));
                }
                None => {
                    stats.full += mesh.geometry.figures();
                    measured = false;
                }
            }
        }
        if ids.len() > 1 && low.is_finite() {
            stats.size = (high - low).to_array();
        }
        stats.materials = materials.len();
        stats.colliders = colliders;
        stats.lod = (measured && (any_mesh || levels > 0)).then(|| LodStats {
            levels: levels.max(1),
            level: (drawn_levels.len() == 1).then(|| drawn_levels.into_iter().next().unwrap_or(0)),
            forced: self.lods.forced,
            disabled,
        });
        Some(stats)
    }
}
