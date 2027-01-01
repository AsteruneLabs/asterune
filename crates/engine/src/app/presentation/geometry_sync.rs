use std::rc::Rc;

use asterune_game_core::instance::geometry::deform::SkinPose;
use asterune_game_core::instance::{BakedGeometry, RenderVertex};
use glam::Mat4;

use crate::app::CachedTexture;
use crate::app::asset_loader::{AssetKind, Decoded, Derivation, Fetch};
use crate::app::presentation::parts;
use crate::app::presentation::parts::apply_part_render_state;
use crate::app::presentation::surface_sync::PartTextures;
use crate::app::state::{EditedGeometry, EngineState, FarMesh, SettledPart};
use crate::app::static_batch::{PartRenderState, Posed};
use crate::mesh::Vertex;
use crate::render;
use crate::render::mip_chain::MipContent;
use crate::render::{Geometry, GpuMesh, MeshLods, mip_chain};

const EDITED_MESH: u64 = 0x5eed_ed17_0000_0000;
const LIGHTMAPPED_MESH: u64 = 0x1197_7a90_0000_0000;

impl EngineState {
    pub(in crate::app) fn lightmap_geometry(
        &mut self,
        bake: &std::sync::Arc<asterune_game_core::baked_lighting::ProbeGridOrCube>,
        index: usize,
    ) -> Option<Rc<Geometry>> {
        let address = std::sync::Arc::as_ptr(bake) as usize;
        if self.imported.lightmaps != address {
            self.imported.lightmapped.clear();
            self.imported.lightmaps = address;
        }
        let lightmaps = bake
            .as_lightmaps()
            .filter(|bake| index < bake.objects.len())?;
        let gfx = &self.gfx;
        Some(Rc::clone(
            self.imported.lightmapped.entry(index).or_insert_with(|| {
                let (mut vertices, mut indices) = crate::lightmaps::drawn_mesh(lightmaps, index);
                crate::mesh::pieces::arrange(&mut vertices, &mut indices);
                Geometry::in_pieces(gfx, &vertices, &indices)
            }),
        ))
    }

    pub(super) fn sync_geometry_meshes(
        &mut self,
        snapshots: &[PartRenderState],
        indices: &[usize],
        changed: bool,
        lightmaps: Option<&std::sync::Arc<asterune_game_core::baked_lighting::ProbeGridOrCube>>,
    ) {
        let selected = || indices.iter().map(|&index| &snapshots[index]);
        type Ids = std::collections::HashSet<u64, asterune_game_core::instance::BuildIdHasher>;
        if changed {
            self.imported.settled.clear();
            let live: Ids = selected().map(|state| state.id).collect();
            self.imported.meshes.retain(|id, _| live.contains(id));
            self.imported.far.retain(|id, _| live.contains(id));
            self.imported.sources.retain(|id, _| live.contains(id));
            self.imported.edited.retain(|id, _| live.contains(id));
            let posed: Ids = selected()
                .filter(|state| matches!(state.posed, Some(Posed::Vertices(_))))
                .map(|state| state.id)
                .collect();
            self.imported.posed.retain(|id, _| posed.contains(id));
            let skinned: Ids = selected()
                .filter(|state| matches!(state.posed, Some(Posed::Skin(_))))
                .map(|state| state.id)
                .collect();
            self.imported.skinned.retain(|id, _| skinned.contains(id));
            let bindings: std::collections::HashSet<u64> = self
                .imported
                .skinned
                .values()
                .map(|mesh| mesh.binding)
                .collect();
            self.imported
                .skin_sources
                .retain(|key, _| bindings.contains(key));
            let baked: std::collections::HashSet<u64> = selected()
                .filter_map(|state| {
                    state
                        .geometry
                        .as_ref()
                        .map(|bake| surface_geometry_key(bake.key, state))
                })
                .collect();
            let frame = self.asset_loader.frame();
            let imported = &mut self.imported;
            imported.geometries.retain(|key, lods| {
                let drawn = baked.contains(key);
                if !drawn {
                    imported.parked.insert(*key, (Rc::clone(lods), frame));
                }
                drawn
            });
        }
        let loader = &self.asset_loader;
        self.imported
            .parked
            .retain(|_, (_, left)| !loader.is_idle(*left));

        let mut made = if changed {
            self.make_missing_meshes(snapshots, indices)
        } else {
            Default::default()
        };
        self.take_made_lods();
        let mut skin_jobs: Vec<u64> = Vec::new();
        self.imported
            .settled
            .resize(indices.len(), SettledPart::default());
        for (at, snapshot) in selected().enumerate() {
            let held = &self.imported.settled[at];
            if held.id == snapshot.id
                && held.revision == snapshot.revision
                && held.stationary == parts::casts_stationary_shadow(snapshot)
                && self.parts_view.lods.keeps(held.center, held.reach)
            {
                continue;
            }
            self.imported.settled[at].id = 0;
            let baked = snapshot
                .geometry
                .as_ref()
                .expect("filtered to geometry parts");
            if baked.is_empty() {
                self.imported.meshes.remove(&snapshot.id);
                self.imported.far.remove(&snapshot.id);
                self.imported.sources.remove(&snapshot.id);
                continue;
            }
            let key = surface_geometry_key(baked.key, snapshot);
            let lit = snapshot
                .lightmap
                .zip(lightmaps)
                .and_then(|(index, bake)| self.lightmap_geometry(bake, index));
            if snapshot.posed.is_none()
                && lit.is_none()
                && self.imported.sources.get(&snapshot.id).is_some_and(
                    |(built, _, settled, revision)| {
                        *built == key && *settled && *revision == snapshot.revision
                    },
                )
                && self.imported.meshes.get(&snapshot.id).is_some_and(|mesh| {
                    snapshot.geometry_texture.is_empty()
                        || mesh.texture_residency.is_some()
                        || self.asset_loader.settled(
                            AssetKind::WornTexture(MipContent::Color),
                            &snapshot.geometry_texture,
                        )
                })
            {
                let lods = &self.imported.geometries[&key];
                let mesh = self.imported.meshes.get_mut(&snapshot.id).unwrap();
                mesh.static_shadow = parts::casts_stationary_shadow(snapshot);
                let fade = mesh.lod_fade();
                self.parts_view
                    .lods
                    .apply_unchanged(snapshot.id, mesh, lods, snapshot.lod);
                if fade != mesh.lod_fade() {
                    mesh.rewrite(&self.gfx);
                }
                if snapshot.far.is_none()
                    && let Some(reach) =
                        self.parts_view
                            .lods
                            .reach(snapshot.id, mesh, lods, snapshot.lod)
                {
                    self.imported.settled[at] = SettledPart {
                        id: snapshot.id,
                        revision: snapshot.revision,
                        center: mesh.world_sphere().0,
                        reach,
                        stationary: mesh.static_shadow,
                    };
                }
                self.wear_far_look(snapshot, true);
                continue;
            }
            let edited = self.edited_geometry(
                snapshot.id,
                baked,
                key,
                snapshot.posed.is_none() && !is_double_sided(snapshot),
            );
            let drawn_posed = match &snapshot.posed {
                Some(Posed::Vertices(_)) => true,
                Some(Posed::Skin(_)) => self.imported.skinning.is_some(),
                None => false,
            };
            if let Some((lods, _)) = self.imported.parked.remove(&key) {
                self.imported.geometries.entry(key).or_insert(lods);
            } else if !self.imported.geometries.contains_key(&key)
                && let Some(lods) = self.parts_view.preloads.mesh(key)
            {
                self.imported.geometries.insert(key, lods);
            }
            if edited.is_none()
                && !drawn_posed
                && lit.is_none()
                && !self.imported.geometries.contains_key(&key)
            {
                {
                    let MadeMesh {
                        vertices,
                        indices,
                        geometry,
                    } = made.remove(&key).unwrap_or_else(|| {
                        MadeMesh::new(&self.gfx.device, baked, is_double_sided(snapshot))
                    });
                    let geometry = Rc::new(geometry);
                    let seams = is_textured(snapshot);
                    let imported = &mut self.imported;
                    let workers = imported
                        .lod_workers
                        .get_or_insert_with(|| crate::app::lod_workers::LodWorkers::start("lods"));
                    let lods = match workers {
                        Some(workers) => {
                            if imported.lods_building.insert(key) {
                                workers.send(key, move || {
                                    render::lod_indices(&vertices, &indices, seams, false)
                                });
                            }
                            MeshLods::upload(&self.gfx, geometry, &[], &Default::default())
                        }
                        None => {
                            MeshLods::build(&self.gfx, geometry, &vertices, &indices, seams, false)
                        }
                    };
                    imported.geometries.insert(key, lods);
                }
            }

            let (texture, settled) = self
                .part_textures()
                .mesh_texture(&snapshot.geometry_texture);
            let posed = match &snapshot.posed {
                Some(Posed::Vertices(posed)) => {
                    Some(self.posed_geometry(snapshot.id, baked, posed))
                }
                Some(Posed::Skin(pose)) => self.skinned_geometry(
                    snapshot.id,
                    snapshot.revision,
                    baked,
                    pose,
                    &mut skin_jobs,
                ),
                None => None,
            };
            let is_posed = posed.is_some();
            let is_edited = edited.is_some();
            let is_lit = lit.is_some();
            let dynamic = posed.or(edited).or(lit);
            let lods = dynamic.is_none().then(|| &self.imported.geometries[&key]);
            let geometry = dynamic
                .as_ref()
                .unwrap_or_else(|| lods.expect("built above").level(0));
            let key = if is_posed {
                !key
            } else if is_edited {
                EDITED_MESH ^ snapshot.id
            } else if is_lit {
                LIGHTMAPPED_MESH ^ snapshot.id
            } else {
                key
            };
            let unchanged = self.imported.sources.get(&snapshot.id).is_some_and(
                |(built, texture, was_settled, _)| {
                    *built == key
                        && *texture == snapshot.geometry_texture
                        && *was_settled == settled
                },
            );
            if !unchanged {
                let source = (key, snapshot.geometry_texture.clone(), settled, u64::MAX);
                let mut mesh = GpuMesh::with_texture(
                    &self.gfx,
                    Rc::clone(geometry),
                    texture.as_deref(),
                    [1.0; 4],
                    [1.0, 1.0],
                    texture.is_some(),
                    1,
                );
                mesh.texture_residency = texture;
                self.imported.meshes.insert(snapshot.id, mesh);
                self.parts_view.surfaces_worn.clear();
                self.imported.sources.insert(snapshot.id, source);
            }

            let Some(mesh) = self.imported.meshes.get_mut(&snapshot.id) else {
                continue;
            };
            if dynamic.is_some() && !Rc::ptr_eq(&mesh.geometry, geometry) {
                mesh.set_geometry(&self.gfx, Rc::clone(geometry));
            }
            let rendered = &mut self.imported.sources.get_mut(&snapshot.id).unwrap().3;
            if *rendered != snapshot.revision || (dynamic.is_some() && !is_lit) {
                apply_part_render_state(
                    mesh,
                    snapshot,
                    [snapshot.color[0], snapshot.color[1], snapshot.color[2]],
                    [crate::render::FACE_NO_OUTLINES; 6],
                );
                mesh.set_uv_scale([1.0, 1.0]);
                mesh.write_model(
                    &self.gfx,
                    Mat4::from_scale_rotation_translation(
                        snapshot.geometry_scale,
                        snapshot.rotation,
                        snapshot.position,
                    ),
                );
                *rendered = snapshot.revision;
            }
            mesh.static_shadow = dynamic.is_none() && parts::casts_stationary_shadow(snapshot);
            let fade = mesh.lod_fade();
            self.parts_view
                .lods
                .apply(snapshot.id, mesh, lods, snapshot.lod);
            if fade != mesh.lod_fade() {
                mesh.rewrite(&self.gfx);
            }
            let has_levels = lods.is_some();
            self.wear_far_look(snapshot, has_levels);
        }
        if let Some(skinning) = &self.imported.skinning
            && !skin_jobs.is_empty()
        {
            let skinned = &self.imported.skinned;
            skinning.queue(
                &self.gfx,
                skin_jobs
                    .iter()
                    .filter_map(|id| Some((*id, skinned.get(id)?))),
            );
        }
    }

    fn make_missing_meshes(
        &self,
        snapshots: &[PartRenderState],
        indices: &[usize],
    ) -> std::collections::HashMap<u64, MadeMesh> {
        use rayon::prelude::*;
        let missing: std::collections::HashMap<u64, (&BakedGeometry, bool)> = indices
            .iter()
            .map(|&index| &snapshots[index])
            .filter(|part| {
                part.posed.is_none()
                    && part.lightmap.is_none()
                    && !self.imported.sources.contains_key(&part.id)
            })
            .filter_map(|part| {
                let baked = part.geometry.as_ref().filter(|baked| !baked.is_empty())?;
                let key = surface_geometry_key(baked.key, part);
                let held = self.imported.geometries.contains_key(&key)
                    || self.imported.parked.contains_key(&key)
                    || self.parts_view.preloads.mesh(key).is_some();
                (!held).then_some((key, (&**baked, is_double_sided(part))))
            })
            .collect();
        if missing.len() < 2 {
            return Default::default();
        }
        let device = &self.gfx.device;
        missing
            .into_par_iter()
            .map(|(key, (baked, double_sided))| (key, MadeMesh::new(device, baked, double_sided)))
            .collect()
    }

    fn take_made_lods(&mut self) {
        let Some(Some(workers)) = &self.imported.lod_workers else {
            return;
        };
        let made: Vec<(u64, render::LodIndices)> = workers.finished().collect();
        let mut arrived = false;
        for (key, levels) in made {
            self.imported.lods_building.remove(&key);
            if levels.is_empty() {
                continue;
            }
            let imported = &mut self.imported;
            let chain = match imported.geometries.get_mut(&key) {
                Some(chain) => chain,
                None => match imported.parked.get_mut(&key) {
                    Some((chain, _)) => chain,
                    None => continue,
                },
            };
            *chain = MeshLods::upload(&self.gfx, Rc::clone(chain.level(0)), &[], &levels);
            arrived = true;
        }
        if arrived {
            self.imported.settled.clear();
            self.parts_view.lods.levels_arrived();
        }
    }

    fn wear_far_look(&mut self, snapshot: &PartRenderState, has_levels: bool) {
        let Some(mesh) = self.imported.meshes.get(&snapshot.id) else {
            return;
        };
        let far = snapshot.far.as_ref().filter(|_| {
            has_levels
                && snapshot.lod.mode != crate::app::presentation::lod_sync::MODEL_LOD_IMPOSTOR
        });
        let Some(far) = far else {
            if self.imported.far.remove(&snapshot.id).is_some() {
                mesh.set_hidden(false, false);
            }
            return;
        };
        let level = self.parts_view.lods.level(snapshot.id);
        let gone = snapshot.lod.range > 0.0 && {
            let (centre, _) = mesh.world_sphere();
            crate::render::range_fade(centre.distance(self.camera.lod_eye()), snapshot.lod.range)
                == crate::render::RangeFade::Gone
        };
        if level == 0 || level < far.from_level {
            if let Some(held) = self.imported.far.get(&snapshot.id) {
                held.mesh.set_hidden(true, false);
                mesh.set_hidden(gone, false);
            }
            return;
        }
        let geometry = Rc::clone(&mesh.geometry);
        let model = mesh.model();
        mesh.set_hidden(true, false);
        let gfx = &self.gfx;
        let held = self
            .imported
            .far
            .entry(snapshot.id)
            .or_insert_with(|| FarMesh {
                mesh: GpuMesh::with_texture(
                    gfx,
                    Rc::clone(&geometry),
                    None,
                    [1.0; 4],
                    [1.0, 1.0],
                    false,
                    1,
                ),
                revision: u64::MAX,
                settled: false,
            });
        if !Rc::ptr_eq(&held.mesh.geometry, &geometry) {
            held.mesh.set_geometry(gfx, geometry);
        }
        if held.revision != snapshot.revision {
            apply_part_render_state(
                &mut held.mesh,
                snapshot,
                [1.0; 3],
                [crate::render::FACE_NO_OUTLINES; 6],
            );
            held.mesh.set_uv_scale([1.0, 1.0]);
            held.revision = snapshot.revision;
            held.settled = false;
        }
        if !held.settled {
            let resolved = self.part_textures().resolve_surface_maps(&far.surface);
            let settled = self.parts_view.surface_maps.settled(&far.surface);
            let held = self.imported.far.get_mut(&snapshot.id).expect("made above");
            if held.mesh.surface_key() != Some(resolved.key) {
                held.mesh.set_surface_maps(
                    &self.gfx,
                    resolved.color.as_deref(),
                    resolved.normal.as_deref(),
                    resolved.surface.as_deref(),
                    resolved.emissive.as_deref(),
                    resolved.flags,
                );
                held.mesh.set_surface_key(resolved.key);
            }
            held.mesh.surface_residency = Some(resolved);
            held.settled = settled;
        }
        let held = self.imported.far.get_mut(&snapshot.id).expect("made above");
        held.mesh
            .set_surface_appearance_slot(far.surface.material_slot);
        held.mesh.set_hidden(gone, false);
        if let Some(model) = model {
            held.mesh.write_model(&self.gfx, model);
        }
    }

    fn skinned_geometry(
        &mut self,
        id: u64,
        revision: u64,
        baked: &BakedGeometry,
        pose: &SkinPose,
        jobs: &mut Vec<u64>,
    ) -> Option<Rc<Geometry>> {
        let imported = &mut self.imported;
        let skinning = imported.skinning.as_ref()?;
        let binding = pose.binding.key;
        let kept = imported
            .skinned
            .get(&id)
            .is_some_and(|mesh| mesh.bake == baked.key && mesh.binding == binding);
        if !kept {
            let source = Rc::clone(
                imported
                    .skin_sources
                    .entry(binding)
                    .or_insert_with(|| skinning.source(&self.gfx, &baked.vertices, &pose.binding)),
            );
            let mesh = skinning.mesh(
                &self.gfx,
                &source,
                baked.vertices.len(),
                &baked.indices,
                pose.skin.len(),
                baked.key,
                binding,
            );
            imported.skinned.insert(id, mesh);
        }
        let mesh = imported.skinned.get_mut(&id)?;
        if !kept || mesh.revision != revision {
            mesh.revision = revision;
            skinning.write_pose(&self.gfx, mesh, &pose.skin, pose.scale);
            mesh.geometry
                .set_local_sphere(pose.binding.bounds(&pose.skin, pose.scale));
            jobs.push(id);
        }
        Some(Rc::clone(&mesh.geometry))
    }

    fn edited_geometry(
        &mut self,
        id: u64,
        baked: &BakedGeometry,
        key: u64,
        eligible: bool,
    ) -> Option<Rc<Geometry>> {
        const SETTLED_SYNCS: u32 = 120;
        if !eligible {
            self.imported.edited.remove(&id);
            return None;
        }
        if let Some(entry) = self.imported.edited.get_mut(&id)
            && entry.key == key
        {
            entry.stable += 1;
            if entry.stable > SETTLED_SYNCS {
                self.imported.edited.remove(&id);
                return None;
            }
            return Some(Rc::clone(&entry.geometry));
        }
        if !self.imported.edited.contains_key(&id) {
            let drawn = self.imported.sources.get(&id).map(|source| source.0)?;
            if drawn == key || drawn == !key {
                return None;
            }
        }
        let topology = {
            use std::hash::{Hash, Hasher};
            let mut hasher = std::collections::hash_map::DefaultHasher::new();
            baked.vertices.len().hash(&mut hasher);
            baked.indices.hash(&mut hasher);
            hasher.finish()
        };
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
        let (center, radius) = render::local_bounding_sphere(&vertices);
        let reused = self.imported.edited.get(&id).filter(|entry| {
            let (kept_center, kept_radius) = entry.geometry.local_sphere();
            entry.topology == topology && center.distance(kept_center) + radius <= kept_radius
        });
        let geometry = match reused {
            Some(entry) => {
                entry.geometry.write_vertices(&self.gfx, &vertices);
                Rc::clone(&entry.geometry)
            }
            None => Geometry::dynamic(
                &self.gfx,
                &vertices,
                &baked.indices,
                (center, radius * 1.5 + 0.5),
            ),
        };
        self.imported.edited.insert(
            id,
            EditedGeometry {
                geometry: Rc::clone(&geometry),
                topology,
                key,
                stable: 0,
            },
        );
        Some(geometry)
    }

    fn posed_geometry(
        &mut self,
        id: u64,
        baked: &BakedGeometry,
        posed: &std::sync::Arc<Vec<RenderVertex>>,
    ) -> Rc<Geometry> {
        let kept = self.imported.posed.get(&id).filter(|(geometry, bake, _)| {
            *bake == baked.key && geometry.vertex_count as usize == posed.len()
        });
        if let Some((geometry, _, last)) = kept
            && std::sync::Arc::ptr_eq(last, posed)
        {
            return Rc::clone(geometry);
        }
        let vertices: Vec<Vertex> = posed
            .iter()
            .map(|vertex| Vertex {
                position: vertex.position,
                normal: vertex.normal,
                uv: vertex.uv,
                color: Vertex::linear_color(vertex.color),
                ..Vertex::PLAIN
            })
            .collect();
        let (center, radius) = render::local_bounding_sphere(&vertices);
        let geometry = match kept {
            Some((geometry, _, _))
                if {
                    let (kept_center, kept_radius) = geometry.local_sphere();
                    center.distance(kept_center) + radius <= kept_radius
                } =>
            {
                geometry.write_vertices(&self.gfx, &vertices);
                Rc::clone(geometry)
            }
            _ => Geometry::dynamic(
                &self.gfx,
                &vertices,
                &baked.indices,
                (center, radius * 1.5 + 0.5),
            ),
        };
        self.imported.posed.insert(
            id,
            (
                Rc::clone(&geometry),
                baked.key,
                std::sync::Arc::clone(posed),
            ),
        );
        geometry
    }
}

impl PartTextures<'_> {
    pub(crate) fn mesh_texture(
        &mut self,
        texture_id: &str,
    ) -> (Option<Rc<wgpu::TextureView>>, bool) {
        let texture_id = texture_id.trim();
        if texture_id.is_empty() {
            return (None, true);
        }
        if let Some(view) = self.cached_texture(texture_id) {
            return (Some(view), true);
        }
        let kind = AssetKind::WornTexture(MipContent::Color);
        let image = match self.loader.request(kind, texture_id) {
            Fetch::Ready(Decoded::Image(image)) => std::sync::Arc::clone(image),
            Fetch::Ready(Decoded::Compressed(texture)) => {
                let texture = std::sync::Arc::clone(texture);
                return self.compressed_texture(texture_id, &texture, true);
            }
            Fetch::Pending => return (None, false),
            Fetch::Ready(_) | Fetch::Failed => return (None, true),
        };
        self.derived_texture(
            texture_id,
            &format!("color:{texture_id}"),
            true,
            move || {
                Box::new(move || {
                    Ok(Decoded::Mips(mip_chain::full_chain(
                        image,
                        MipContent::Color,
                    )))
                })
            },
        )
    }

    pub(crate) fn compressed_texture(
        &mut self,
        key: &str,
        texture: &crate::render::compressed::CompressedTexture,
        srgb: bool,
    ) -> (Option<Rc<wgpu::TextureView>>, bool) {
        if !self.loader.reserve_texture_upload(texture.bytes()) {
            return (None, false);
        }
        let Some(view) = texture.upload(&self.gfx.device, &self.gfx.queue, srgb, key) else {
            return (None, true);
        };
        let view = Rc::new(view);
        self.textures.insert(
            key.to_owned(),
            CachedTexture {
                view: Rc::clone(&view),
                last_used: self.loader.frame(),
            },
        );
        (Some(view), true)
    }

    pub(crate) fn cached_texture(&mut self, key: &str) -> Option<Rc<wgpu::TextureView>> {
        let frame = self.loader.frame();
        let cached = self.textures.get_mut(key)?;
        cached.last_used = frame;
        Some(Rc::clone(&cached.view))
    }

    pub(crate) fn derived_texture(
        &mut self,
        key: &str,
        name: &str,
        srgb: bool,
        job: impl FnOnce() -> Derivation,
    ) -> (Option<Rc<wgpu::TextureView>>, bool) {
        let bytes = match self.loader.derive_texture(self.gfx, name, srgb, job) {
            Fetch::Pending => return (None, false),
            Fetch::Failed => return (None, true),
            Fetch::Ready(made) => made.bytes(),
        };
        if !self.loader.reserve_texture_upload(bytes) {
            return (None, false);
        }
        let view = Rc::new(match self.loader.take_derived(name) {
            Some(Decoded::Staged(texture)) => texture.upload(&self.gfx.queue),
            Some(Decoded::Mips(levels)) => {
                render::upload_mip_chain(&self.gfx.device, &self.gfx.queue, &levels, srgb, name)
            }
            Some(Decoded::Compressed(texture)) => {
                let Some(view) = texture.upload(&self.gfx.device, &self.gfx.queue, srgb, name)
                else {
                    return (None, true);
                };
                view
            }
            _ => return (None, true),
        });
        self.textures.insert(
            key.to_owned(),
            CachedTexture {
                view: Rc::clone(&view),
                last_used: self.loader.frame(),
            },
        );
        (Some(view), true)
    }
}

impl EngineState {
    pub(super) fn decal_texture(&mut self, source: &str) -> (Option<Rc<wgpu::TextureView>>, bool) {
        let frame = self.asset_loader.frame();
        if let Some(cached) = self.decals.textures.get_mut(source) {
            cached.last_used = frame;
            return (Some(Rc::clone(&cached.view)), true);
        }
        let (rgba, size) = match self.asset_loader.request(AssetKind::Decal, source) {
            Fetch::Ready(Decoded::Pixels { rgba, size }) => (rgba, *size),
            Fetch::Pending => return (None, false),
            Fetch::Ready(_) | Fetch::Failed => return (None, true),
        };
        let view = Rc::new(self.gfx.upload_texture(rgba, size));
        self.decals.textures.insert(
            source.to_owned(),
            CachedTexture {
                view: Rc::clone(&view),
                last_used: frame,
            },
        );
        (Some(view), true)
    }

    pub(super) fn evict_idle_textures(&mut self) {
        let loader = &self.asset_loader;
        self.parts_view.surface_maps.evict(loader);
        self.parts_view.textures.retain(|_, cached| {
            !loader.is_idle(cached.last_used) || Rc::strong_count(&cached.view) > 1
        });
        self.decals
            .textures
            .retain(|_, cached| !loader.is_idle(cached.last_used));
    }
}

pub(in crate::app) fn surface_geometry_key(key: u64, snapshot: &PartRenderState) -> u64 {
    geometry_key(key, is_double_sided(snapshot), is_textured(snapshot))
}

pub(super) fn geometry_key(baked: u64, double_sided: bool, textured: bool) -> u64 {
    baked ^ (u64::from(double_sided) << 63) ^ (u64::from(textured) << 62)
}

fn is_textured(snapshot: &PartRenderState) -> bool {
    !snapshot.geometry_texture.trim().is_empty() || snapshot.surface.is_some()
}

pub(super) struct MadeMesh {
    pub(super) vertices: Vec<Vertex>,
    pub(super) indices: Vec<u32>,
    pub(super) geometry: Geometry,
}

impl MadeMesh {
    pub(super) fn new(device: &wgpu::Device, baked: &BakedGeometry, double_sided: bool) -> Self {
        let (vertices, indices) = drawn_triangles(baked, double_sided);
        Self {
            geometry: Geometry::in_pieces_on(device, &vertices, &indices),
            vertices,
            indices,
        }
    }
}

fn is_double_sided(snapshot: &PartRenderState) -> bool {
    snapshot.surface.as_ref().is_some_and(|s| s.double_sided)
}

pub(super) fn drawn_triangles(
    baked: &BakedGeometry,
    double_sided: bool,
) -> (Vec<Vertex>, Vec<u32>) {
    let mut vertices: Vec<Vertex> = baked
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
    let mut indices = baked.indices.clone();
    crate::mesh::compact::compact(&mut vertices, &mut indices);
    if double_sided {
        add_back_faces(&mut vertices, &mut indices);
    }
    crate::mesh::pieces::arrange(&mut vertices, &mut indices);
    (vertices, indices)
}

fn add_back_faces(vertices: &mut Vec<Vertex>, indices: &mut Vec<u32>) {
    let offset = vertices.len() as u32;
    let count = indices.len();
    for i in 0..offset as usize {
        let vertex = vertices[i];
        vertices.push(Vertex {
            normal: vertex.normal.map(|n| -n),
            ..vertex
        });
    }
    for i in (0..count).step_by(3) {
        indices.extend_from_slice(&[
            indices[i] + offset,
            indices[i + 2] + offset,
            indices[i + 1] + offset,
        ]);
    }
}
