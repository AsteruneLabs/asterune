use std::rc::Rc;

use asterune_game_core::enums::MATERIAL_WATER;
use asterune_game_core::instance::object::Shape;

use crate::app::asset_loader::{AssetKind, Decoded, Fetch};
use crate::app::mesh_override::{ball_geometry, part_geometry, part_model_matrix};
use crate::app::performance::{FrameCounters, FrameStages, Stage, StageClock};
use crate::app::presentation::parts::{apply_part_render_state, casts_stationary_shadow};
use crate::app::state::EngineState;
use crate::render::effects::{GeometryLod, MaterialAtlasPolicy};
use crate::render::{GpuMesh, WorldRenderBundle, effects};
use crate::settings;

pub(crate) const WATER_LOD_TIERS: [u32; 4] = [16, 48, 128, 256];

const WATER_LOD_EXTENTS: [f32; 4] = [16.0, 48.0, 128.0, f32::INFINITY];

pub(crate) fn water_lod_tier(size: glam::Vec3) -> usize {
    let extent = size.x.abs().max(size.z.abs());
    WATER_LOD_EXTENTS
        .iter()
        .position(|limit| extent <= *limit)
        .unwrap_or(WATER_LOD_TIERS.len() - 1)
        .min(settings::current().profile().water_detail)
}
impl EngineState {
    pub(crate) fn sync_grading_table(&mut self, wanted: Option<&(String, f32)>) -> f32 {
        let source = wanted.map(|(source, _)| source.trim().to_owned());
        if source != self.scenery.grading_source {
            match &source {
                None => {
                    self.gfx.set_color_lut(None);
                    self.scenery.grading_source = None;
                    self.scenery.grading_loaded = false;
                }
                Some(path) => match self.asset_loader.request(AssetKind::ColorLut, path) {
                    Fetch::Ready(Decoded::Lut(lut)) => {
                        let lut = lut.clone();
                        self.gfx.set_color_lut(Some(&lut));
                        self.scenery.grading_source = source.clone();
                        self.scenery.grading_loaded = true;
                    }
                    Fetch::Pending => {}
                    Fetch::Ready(_) | Fetch::Failed => {
                        self.gfx.set_color_lut(None);
                        self.scenery.grading_source = source.clone();
                        self.scenery.grading_loaded = false;
                    }
                },
            }
        }
        match wanted {
            Some((_, strength)) if self.scenery.grading_loaded => strength.clamp(0.0, 1.0),
            _ => 0.0,
        }
    }

    pub(crate) fn sync_sky(&mut self) -> (u16, bool) {
        let snapshot = self.world.borrow().sky_snapshot();
        self.scenery
            .sky
            .sync(&mut self.gfx, &mut self.asset_loader, snapshot)
    }

    pub(crate) fn sync_part_meshes(
        &mut self,
        dt: f32,
        stages: &mut FrameStages,
        counters: &mut FrameCounters,
        clock: &mut StageClock,
    ) {
        self.parts_view
            .lods
            .begin_frame(self.camera.lod_eye(), self.camera.field_of_view(), dt);
        let mut world = self.world.borrow_mut();
        let mut cache = std::mem::take(&mut self.parts_view.render_cache);
        cache.gpu_skinning = self.imported.skinning.is_some();
        cache.hide_avatars = self.automation.capture_hide_avatar;
        let part_count = cache.refresh(&mut world);
        cache.blend_moving_parts(&world);
        drop(world);
        self.parts_view.last_count = part_count;
        let static_changed = cache.static_dirty;
        let membership_changed = cache.membership_dirty;
        let lightmaps = cache.lightmaps.clone();
        let snapshots = &mut cache.snapshots;
        let categories = &cache.categories;
        {
            let world = self.world.borrow();
            let pivot = |id: u64| {
                world
                    .render_pose(id)
                    .or_else(|| world.world_pose(id).map(Into::into))
            };
            self.parts_view.lods.impostors.prepare(
                snapshots,
                &categories.impostor,
                self.camera.lod_eye(),
                pivot,
            );
        }
        if membership_changed || static_changed {
            let live_ids: std::collections::HashSet<u64> = categories
                .plain
                .iter()
                .map(|&index| snapshots[index].id)
                .collect();

            self.parts_view.meshes.retain(|id, _| live_ids.contains(id));
        }
        let eye = self.camera.lod_eye();
        let focal = self.gfx.frame_size().1 as f32 * 0.5
            / (self.camera.field_of_view() * 0.5).tan().max(1e-3);
        for snapshot in categories.plain.iter().map(|&index| &snapshots[index]) {
            let shape = snapshot.mesh.map_or(snapshot.shape, |mesh| mesh.shape);
            let dynamic_geom = snapshot.lightmap.is_some()
                || snapshot.material == MATERIAL_WATER
                || shape == Shape::Ball;
            if let Some(mesh) = self.parts_view.meshes.get_mut(&snapshot.id) {
                let same_rev = mesh.synced_revision.get() == snapshot.revision;
                let same_eye = mesh.synced_eye.get() == eye;
                if same_rev
                    && same_eye
                    && mesh.static_shadow == casts_stationary_shadow(snapshot)
                    && snapshot.lod.range <= 0.0
                    && !mesh.is_hidden()
                    && mesh.lod_fade() == 0.0
                {
                    continue;
                }
                if !dynamic_geom && mesh.synced_visual_revision.get() == snapshot.visual_revision {
                    mesh.set_outside_gi(snapshot.body);
                    mesh.static_shadow = casts_stationary_shadow(snapshot);
                    let dist = snapshot.position.distance(eye);
                    let lod = effects::geometry_lod(dist, snapshot.size.length() * 0.5);
                    let mip = MaterialAtlasPolicy::default().mip_for_distance(dist, 0.01);
                    let lod_scale = match lod {
                        GeometryLod::Full => 1.0,
                        GeometryLod::Medium => 0.75,
                        GeometryLod::Low => 0.5,
                    } / 2.0_f32.powi(mip.min(2) as i32);
                    mesh.set_uv_scale([
                        ((snapshot.size.x / 2.0).max(1.0) * lod_scale).max(0.25),
                        ((snapshot.size.z / 2.0).max(1.0) * lod_scale).max(0.25),
                    ]);
                    let scale = snapshot
                        .mesh
                        .map_or(snapshot.size, |m| m.scale)
                        .max_element();
                    mesh.write_model_with_scale(&self.gfx, part_model_matrix(snapshot), scale);
                    mesh.synced_revision.set(snapshot.revision);
                    mesh.synced_eye.set(eye);
                    if snapshot.lod.range > 0.0 || mesh.is_hidden() || mesh.lod_fade() != 0.0 {
                        let fade = mesh.lod_fade();
                        self.parts_view
                            .lods
                            .apply(snapshot.id, mesh, None, snapshot.lod);
                        if fade != mesh.lod_fade() {
                            mesh.rewrite(&self.gfx);
                        }
                    }
                    continue;
                }
            }
            let lit = snapshot
                .lightmap
                .zip(lightmaps.as_ref())
                .and_then(|(index, bake)| self.lightmap_geometry(bake, index));
            let geometry = if let Some(lit) = lit {
                lit
            } else if snapshot.material == MATERIAL_WATER {
                Rc::clone(&self.primitives.water[water_lod_tier(snapshot.size)])
            } else if shape == Shape::Ball {
                let size = snapshot.mesh.map_or(snapshot.size, |mesh| mesh.scale);
                let distance = snapshot.position.distance(eye).max(0.01);
                ball_geometry(self, size.max_element() * 0.5 / distance * focal)
            } else {
                part_geometry(
                    self,
                    snapshot.mesh.map_or(snapshot.shape, |mesh| mesh.shape),
                    snapshot.mesh.map_or(snapshot.size, |mesh| mesh.scale),
                )
            };
            let surfaces_worn = &mut self.parts_view.surfaces_worn;
            let mesh = self
                .parts_view
                .meshes
                .entry(snapshot.id)
                .or_insert_with(|| {
                    surfaces_worn.clear();
                    GpuMesh::new(
                        &self.gfx,
                        Rc::clone(&self.primitives.cube),
                        None,
                        snapshot.color,
                        [1.0, 1.0],
                        false,
                        1,
                    )
                });
            if !Rc::ptr_eq(&mesh.geometry, &geometry) {
                mesh.geometry = geometry;
            }
            let mut tint = [snapshot.color[0], snapshot.color[1], snapshot.color[2]];
            if let Some(mesh) = snapshot.mesh {
                tint[0] *= mesh.vertex_color[0];
                tint[1] *= mesh.vertex_color[1];
                tint[2] *= mesh.vertex_color[2];
            }
            apply_part_render_state(mesh, snapshot, tint, [crate::render::FACE_OUTLINED; 6]);
            let dist = snapshot.position.distance(eye);
            let lod = effects::geometry_lod(dist, snapshot.size.length() * 0.5);
            let mip = MaterialAtlasPolicy::default().mip_for_distance(dist, 0.01);
            let lod_scale = match lod {
                GeometryLod::Full => 1.0,
                GeometryLod::Medium => 0.75,
                GeometryLod::Low => 0.5,
            } / 2.0_f32.powi(mip.min(2) as i32);
            mesh.set_uv_scale([
                ((snapshot.size.x / 2.0).max(1.0) * lod_scale).max(0.25),
                ((snapshot.size.z / 2.0).max(1.0) * lod_scale).max(0.25),
            ]);
            let scale = snapshot
                .mesh
                .map_or(snapshot.size, |m| m.scale)
                .max_element();
            mesh.write_model_with_scale(&self.gfx, part_model_matrix(snapshot), scale);
            mesh.synced_revision.set(snapshot.revision);
            mesh.synced_visual_revision.set(snapshot.visual_revision);
            mesh.synced_eye.set(eye);
            if snapshot.lod.range > 0.0 || mesh.is_hidden() || mesh.lod_fade() != 0.0 {
                let fade = mesh.lod_fade();
                self.parts_view
                    .lods
                    .apply(snapshot.id, mesh, None, snapshot.lod);
                if fade != mesh.lod_fade() {
                    mesh.rewrite(&self.gfx);
                }
            }
        }
        counters.dynamic_meshes = self.parts_view.meshes.len();
        stages[Stage::SyncParts] = clock.lap();
        counters.static_instances =
            self.sync_static_part_bundle(snapshots, static_changed, lightmaps.as_ref());
        counters.static_batches = self
            .parts_view
            .bundle
            .as_ref()
            .map_or(0, WorldRenderBundle::batch_count);
        stages[Stage::StaticBundle] = clock.lap();
        self.sync_custom_meshes(snapshots, &categories.custom, lightmaps.as_ref());
        stages[Stage::CustomMeshes] = clock.lap();
        self.sync_geometry_meshes(
            snapshots,
            &categories.geometry,
            cache.geometry_dirty,
            lightmaps.as_ref(),
        );
        counters.dynamic_meshes +=
            self.imported.meshes.len() + self.imported.far.len() + self.custom_meshes.meshes.len();
        stages[Stage::GeometryMeshes] = clock.lap();
        if membership_changed || static_changed {
            let (custom, geometry) = (&self.custom_meshes.meshes, &self.imported.meshes);
            self.parts_view
                .lods
                .retain(|id| custom.contains_key(&id) || geometry.contains_key(&id));
        }
        self.sync_surface_appearances(snapshots, &categories.surface);
        self.step_preloads();
        self.sync_impostors(snapshots);
        #[cfg(feature = "render-reflections")]
        self.gfx.set_planar_mirrors(
            cache
                .mirror_candidates()
                .map(|part| crate::render::PlanarMirror {
                    position: part.position,
                    rotation: part.rotation,
                    size: part.size,
                    reflectance: part.reflectance,
                })
                .collect(),
        );
        self.parts_view.render_cache = cache;
        stages[Stage::SurfaceAppearances] = clock.lap();
        self.sync_decal_meshes();
        counters.decals = self.decals.meshes.len();
        stages[Stage::Decals] = clock.lap();
        self.sync_water_impacts();
        #[cfg(feature = "particles")]
        self.sync_particle_meshes(dt);
        self.sync_ribbons(dt);
        stages[Stage::Particles] = clock.lap();
        self.sync_entity_meshes();
        stages[Stage::Entities] = clock.lap();
    }

    fn sync_water_impacts(&mut self) {
        let (impacts, gravity) = {
            let mut world = self.world.borrow_mut();
            (world.drain_water_impacts(), world.gravity)
        };
        for (at, speed) in impacts {
            #[cfg(feature = "particles")]
            self.effects.sim.spray.splash(at, speed, gravity);
            #[cfg(feature = "audio")]
            self.sound.mixer.play_water_splash(at.to_array(), speed);
        }
    }

    fn sync_entity_meshes(&mut self) {
        let world = self.world.borrow();
        let entities = world.entities();
        let wanted = self.gfx.entity_meshes_stale(entities);
        let mut geometries: Vec<Vec<crate::render::EntityLevel>> = Vec::new();
        for (_, asset) in entities
            .meshes()
            .iter()
            .take(if wanted { usize::MAX } else { 0 })
        {
            for (index, (shape, size)) in asset.part_shapes().into_iter().enumerate() {
                if let Some(mesh) = asset.part_geometry(index) {
                    let pictured = asset.part_worn(index).is_some();
                    geometries.push(crate::render::entity_mesh_levels(
                        &self.gfx,
                        &mesh.baked,
                        pictured,
                    ));
                    continue;
                }
                let mut levels = vec![part_geometry(self, shape, size).into()];
                if shape == Shape::Ball {
                    levels.push(ball_geometry(self, 0.0).into());
                }
                geometries.push(levels);
            }
        }
        let mut next = geometries.into_iter();
        self.gfx
            .sync_entity_meshes(entities, Some(self.clock.elapsed_time), |_, _| {
                next.next().expect("levels for every part")
            });
        let mut surfaces = std::mem::take(&mut self.parts_view.entity_surfaces);
        surfaces.collect(entities);
        drop(world);
        let (worn, _) = surfaces.resolve(&mut self.part_textures());
        self.parts_view.entity_surfaces = surfaces;
        self.gfx.dress_entity_meshes(&worn);
    }

    #[cfg(feature = "particles")]
    fn sync_particle_meshes(&mut self, dt: f32) {
        let eye = self.camera.eye_position();
        let step = {
            let world = self.world.borrow();
            self.effects.sim.simulate(
                &world,
                &mut self.gfx,
                dt,
                eye,
                &mut self.effects.texture_ids,
                &self.effects.custom_texture_keys,
                &self.effects.batcher,
            )
        };
        self.update_custom_particle_texture_sources(step.textures);
        self.update_particle_meshes(step.meshes);
    }
}
