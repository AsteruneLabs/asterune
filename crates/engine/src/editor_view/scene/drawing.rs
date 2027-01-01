use super::*;

impl EditorScene {
    pub(crate) fn sync_sky(&self, gfx: &mut Gfx) -> bool {
        let snapshot = self.look_sky();
        let custom = snapshot.as_ref().is_some_and(|sky| {
            [
                &sky.skybox_hdr,
                &sky.skybox_rt,
                &sky.skybox_lf,
                &sky.skybox_up,
                &sky.skybox_dn,
                &sky.skybox_bk,
                &sky.skybox_ft,
                &sky.high_clouds,
            ]
            .iter()
            .any(|source| !source.trim().is_empty())
        });
        let mut cache = self.sky.borrow_mut();
        if cache.is_none() && !custom {
            self.sky_settings
                .set(snapshot.as_ref().map_or((3000, true), |sky| {
                    (sky.star_count.min(5000), sky.celestial_bodies_shown)
                }));
            return false;
        }
        let (sky, loader) = cache
            .get_or_insert_with(|| (Default::default(), app::asset_loader::AssetLoader::new()));
        loader.poll();
        self.sky_settings.set(sky.sync(gfx, loader, snapshot));
        sky.pending
    }

    #[cfg(feature = "render-atmosphere")]
    pub(crate) fn sync_fog_textures(&self, gfx: &mut Gfx) -> bool {
        let Some(world) = self.world.as_ref() else {
            return false;
        };
        let mut held = self.fog_textures.borrow_mut();
        if held.is_none() && render::fog_density_sources(world).is_empty() {
            return false;
        }
        let (textures, loader) =
            held.get_or_insert_with(|| (Default::default(), app::asset_loader::AssetLoader::new()));
        loader.poll();
        let pending = textures.sync(world, gfx, loader);
        self.fog_textures_pending.set(pending);
        pending
    }

    #[cfg(not(feature = "render-atmosphere"))]
    pub(crate) fn sync_fog_textures(&self, _gfx: &mut Gfx) -> bool {
        false
    }

    pub(crate) fn fog_textures_pending(&self) -> bool {
        #[cfg(feature = "render-atmosphere")]
        return self.fog_textures_pending.get();
        #[cfg(not(feature = "render-atmosphere"))]
        false
    }

    pub(crate) fn sky_pending(&self) -> bool {
        self.sky
            .borrow()
            .as_ref()
            .is_some_and(|(sky, _)| sky.pending)
    }

    pub(crate) fn sky_shader_kind(&self) -> f32 {
        self.sky
            .borrow()
            .as_ref()
            .map_or(0.0, |(sky, _)| sky.shader_kind())
    }

    #[cfg(test)]
    pub(crate) fn sky_loaded(&self) -> bool {
        self.sky
            .borrow()
            .as_ref()
            .is_some_and(|(sky, _)| sky.loaded)
    }

    pub fn beams(&self) -> Vec<RibbonInput> {
        use asterune_game_core::instance::InstanceComponent;
        let Some(world) = self.world.as_ref() else {
            return Vec::new();
        };
        world
            .visual_effects()
            .filter_map(|node| {
                let InstanceComponent::Beam(beam) = &node.component else {
                    return None;
                };
                if !beam.enabled {
                    return None;
                }
                Some(RibbonInput {
                    points: render::beam_in(world, beam)?,
                    texture: RIBBON_PLAIN_TEXTURE,
                    face_camera: beam.face_camera,
                    emission: beam.light_emission,
                    influence: beam.light_influence,
                    scroll: 0.0,
                    z_offset: beam.z_offset,
                    on_top: false,
                })
            })
            .collect()
    }

    pub fn prepare_effects(&self, gfx: &mut Gfx, eye: Vec3, view_projection: Mat4) -> PostProcess {
        gfx.set_ribbons(&self.beams(), eye);
        let Some(world) = self.world.as_ref() else {
            gfx.set_depth_of_field(None);
            gfx.set_place_fog(None);
            return PostProcess::default();
        };
        gfx.set_water_flow(Vec3::from_array(
            world.data_model.world_record().global_wind,
        ));
        let quality = settings::current().profile();
        let PlacePostEffects {
            mut settings,
            grading_table,
            depth_of_field,
            local_exposure,
            global_illumination,
            weather,
            snow,
            fog,
        } = render::place_post_effects(world, &quality);
        settings.lut_strength = self.sync_grading(gfx, grading_table.as_ref());
        gfx.set_weather(weather);
        gfx.set_snow(snow);
        gfx.set_place_fog(fog);
        gfx.set_local_exposure(local_exposure);
        gfx.set_place_gi(global_illumination);
        settings.motion_blur = 0.0;
        let sun = sun_direction(self.lighting.clock_time, self.lighting.geographic_latitude);
        render::project_sun_rays(&mut settings, view_projection, sun);
        gfx.set_depth_of_field(depth_of_field);
        settings
    }

    fn sync_grading(&self, gfx: &mut Gfx, wanted: Option<&(String, f32)>) -> f32 {
        use app::asset_loader::{AssetKind, Decoded, Fetch};
        let source = wanted.map(|(source, _)| source.trim().to_owned());
        let mut grading = self.grading.borrow_mut();
        if source != grading.0 || (source.is_some() && !grading.1) {
            match &source {
                None => {
                    gfx.set_color_lut(None);
                    *grading = (None, false);
                }
                Some(path) => {
                    let mut cache = self.sky.borrow_mut();
                    let (_, loader) = cache.get_or_insert_with(|| {
                        (Default::default(), app::asset_loader::AssetLoader::new())
                    });
                    loader.poll();
                    match loader.request(AssetKind::ColorLut, path) {
                        Fetch::Ready(Decoded::Lut(lut)) => {
                            let lut = lut.clone();
                            gfx.set_color_lut(Some(&lut));
                            *grading = (source.clone(), true);
                        }
                        Fetch::Pending => *grading = (source.clone(), false),
                        Fetch::Ready(_) | Fetch::Failed => {
                            gfx.set_color_lut(None);
                            *grading = (source.clone(), false);
                        }
                    }
                }
            }
        }
        match wanted {
            Some((_, strength)) if grading.1 => strength.clamp(0.0, 1.0),
            _ => 0.0,
        }
    }

    fn prepare_light_grid(
        &self,
        gfx: &Gfx,
        light: &render::SceneLight,
    ) -> ([f32; 4], [f32; 4], [f32; 4]) {
        use crate::render::effects::LEGACY_LIGHT_GRID_CELL_SIZE;
        let off = ([0.0; 4], [0.0; 4], [0.0, 0.0, 0.0, 1.0]);
        let Some(world) = self.world.as_ref() else {
            return off;
        };
        let lamps: Vec<LocalLight> = self.local_lights.iter().map(|(lamp, _)| *lamp).collect();
        let needed = light.realistic || self.lighting.global_shadows || !lamps.is_empty();
        if !needed {
            return off;
        }
        let mut state = self.light_grid.borrow_mut();
        let (occluders, grid) = &mut *state;
        let colliders = world.primitive_colliders();
        let occluders =
            occluders.update(world, &colliders, self.lighting.prioritize_lighting_quality);
        grid.stage_for(&gfx.device);
        let upload = grid.update(
            self.camera.focus(),
            &occluders,
            if light.realistic { &[] } else { &lamps },
            self.lighting.global_shadows,
            if light.realistic {
                Vec3::ZERO
            } else {
                light.sun
            },
            if light.realistic {
                Vec3::ZERO
            } else {
                light.legacy_sky_ambient
            },
            light.realistic,
        );
        if let Some(upload) = upload {
            gfx.write_legacy_light_grid(upload);
        }
        let size = grid.size();
        let border = if light.realistic || !self.lighting.global_shadows {
            Vec3::ZERO
        } else {
            light.legacy_sky_ambient
        };
        (
            grid.origin()
                .extend(1.0 / LEGACY_LIGHT_GRID_CELL_SIZE)
                .to_array(),
            [
                size[0] as f32,
                size[1] as f32,
                size[2] as f32,
                if size[0] == 0 { 0.0 } else { 1.0 },
            ],
            border.extend(1.0).to_array(),
        )
    }

    pub fn prepare(&self, gfx: &Gfx) -> (Vec3, Mat4) {
        gfx.set_view_distance(self.view_distance());
        self.write_overlay(gfx);
        self.write_gizmo(gfx);
        let (eye, view_projection) = self.camera_matrices();
        self.apply_view_mode(gfx, eye);
        self.apply_pointed_tints(gfx);
        let light = render::SceneLight::of(&self.lighting);
        let render::SceneLight {
            sun,
            ambient,
            indoor_ambient,
            key_color,
            fill_color,
            ..
        } = light;
        let fog_color = srgb_to_linear(Vec3::from_array(self.lighting.fog_color));
        let fog_start = self.lighting.fog_start.max(0.0);
        let fog_end = self.lighting.fog_end.max(fog_start + 0.001);
        let (cascades, cascade_blend) = if self.camera.orthographic() {
            let shadow_extent = self.scene_radius.min(gfx.shadow_distance());
            (
                CameraUniforms::single_shadow_map(shadow_view_projection(
                    self.camera.focus(),
                    shadow_extent,
                    sun,
                )),
                Default::default(),
            )
        } else {
            let forward = (self.camera.focus() - eye).normalize_or(Vec3::NEG_Z);
            let maps = gfx.sun_cascades(eye, forward, self.camera.field_of_view(), sun);
            (
                maps.map(|(map, _)| map.to_cols_array_2d()),
                maps.map(|(_, blend)| blend),
            )
        };
        let (light_grid_origin, light_grid_size, light_grid_border) =
            self.prepare_light_grid(gfx, &light);
        let environment = self.environment;
        let [cloud_pattern, mut cloud_motion] =
            environment.classic_cloud_pattern(self.elapsed_time);
        if let Some((sky, _)) = self.sky.borrow().as_ref() {
            cloud_motion[3] = sky.high_cover(cloud_motion[3]);
        }
        gfx.set_tonemapper(Tonemapper::from_wire(self.lighting.tonemapper));
        gfx.set_atmosphere(environment.atmosphere_frame(
            self.lighting.is_realistic(),
            self.lighting.geographic_latitude,
        ));
        #[cfg(feature = "render-atmosphere")]
        gfx.set_fog_volumes(self.fog_volumes.clone());
        gfx.set_reflection_probes(self.reflection_probes.clone());
        gfx.set_light_probe_volumes(self.light_probe_volumes.clone());
        gfx.set_lightmaps(self.lightmaps.clone());
        gfx.set_scenario_weights(self.scenario_weights.clone());
        let picked = |id: InstanceId| {
            self.selected.contains(&id)
                || self
                    .world
                    .as_ref()
                    .and_then(|world| world.node(id)?.parent)
                    .is_some_and(|parent| self.selected.contains(&parent))
        };
        gfx.set_probe_highlights(
            self.light_probe_volumes
                .iter()
                .map(|volume| volume.id)
                .filter(|id| picked(*id))
                .collect(),
            self.reflection_probes
                .iter()
                .map(|probe| probe.id)
                .filter(|id| picked(*id))
                .collect(),
        );
        gfx.set_material_variants(
            self.material_variants.clone(),
            self.surface_appearances.clone(),
        );
        gfx.set_decals(
            self.decals
                .iter()
                .map(|decal| (decal.clone(), render::bundled_decal_layers(gfx, decal)))
                .collect(),
        );
        let lamps = render::pack_local_lights(
            if self.lighting.is_realistic() {
                &self.local_lights
            } else {
                &[]
            },
            self.camera.focus(),
            crate::settings::current().profile().shadows,
        );
        gfx.write_local_lights(&lamps.uniforms);
        gfx.write_point_shadow_casters(&lamps.point_shadow_casters);
        gfx.write_projected_shadow_casters(&lamps.projected_shadow_casters);

        let camera = CameraUniforms {
            view_proj: view_projection.to_cols_array_2d(),
            cascade_view_proj: cascades,
            cascade_blend,
            camera_pos: eye.extend(gfx.shadow_resolution()).to_array(),
            sun_dir: sun.extend(self.lighting.brightness.max(0.0)).to_array(),
            indoor_ambient: indoor_ambient.extend(1.0).to_array(),
            ambient: ambient
                .extend(if self.lighting.global_shadows {
                    1.0
                } else {
                    0.0
                })
                .to_array(),
            fog_color: fog_color.extend(1.0).to_array(),
            fog_params: [
                fog_start,
                fog_end,
                1.0 / (fog_end - fog_start),
                if self.lighting.outlines { 1.0 } else { 0.0 },
            ],
            local_shadow_matrices: lamps.shadow_matrices,
            local_meta: [
                lamps.uniforms.len() as f32,
                gfx.shadow_distance(),
                0.0,
                asterune_game_core::devtools::shader_view(self.view_mode()) as f32,
            ],
            key_color: key_color
                .extend(2.0_f32.powf(self.lighting.exposure_compensation))
                .to_array(),
            fill_color: fill_color.extend(1.0).to_array(),
            lighting_params: [
                if self.lighting.is_realistic() {
                    1.0
                } else {
                    0.0
                },
                self.lighting.shadow_softness,
                self.lighting.environment_diffuse_scale,
                self.lighting.environment_specular_scale,
            ],
            light_grid_origin,
            light_grid_size,
            light_grid_border,
            submerged_water: [0.0; 4],
            atmosphere_color: environment.color,
            atmosphere_decay: environment.decay,
            atmosphere_params: environment.params,
            auto_exposure: [
                f32::from(self.lighting.exposure_mode.min(1)),
                self.lighting.min_exposure,
                self.lighting.max_exposure,
                self.lighting.adaptation_speed,
            ],
            projection: [0.0; 4],
            viewport: [0.0; 4],
            screen_space: [0.0; 4],
            distance: [0.0; 4],
            weather: [0.0; 4],
            effects: [0.0; 4],
            clip_plane: [0.0; 4],
        };
        let sky = SkyUniforms {
            ndc_to_ray: render::sky_ray_matrix(self.camera.sky_view_proj()),
            sun_dir: sun.extend(self.lighting.brightness.max(0.0)).to_array(),
            settings: [
                self.sky_shader_kind(),
                self.sky_settings.get().0 as f32,
                if self.sky_settings.get().1 { 1.0 } else { 0.0 },
                self.elapsed_time,
            ],
            cloud_params: environment.cloud_params,
            cloud_color: [
                environment.cloud_color[0],
                environment.cloud_color[1],
                environment.cloud_color[2],
                environment.cloud_wind[0],
            ],
            cloud_wind: [environment.cloud_wind[1], 0.0, 0.0, 0.0],
            cloud_pattern,
            cloud_motion,
            atmosphere_color: environment.color,
            atmosphere_decay: environment.decay,
            atmosphere_params: environment.params,
        };
        if let Some(world) = &self.world {
            gfx.set_waters(world);
        }
        gfx.write_frame_uniforms(&camera, &sky);
        *self.frame_uniforms.borrow_mut() = Some((camera, sky));

        (eye, view_projection)
    }

    pub fn frame_uniforms(&self) -> Option<(CameraUniforms, SkyUniforms)> {
        *self.frame_uniforms.borrow()
    }

    pub fn world_surfaces(&self) -> Vec<WorldSurface> {
        let Some(world) = self.world.as_ref().filter(|_| self.guis) else {
            return Vec::new();
        };
        let arena = world.instances();
        let (eye, view_projection) = self.camera_matrices();
        let (right, up, _) = self.camera.basis();
        let occluded = |target: Vec3, anchor: InstanceId| {
            let delta = target - eye;
            let distance = delta.length();
            distance > 0.05
                && world
                    .find_part_on_ray(eye, delta, &HashSet::from([anchor]))
                    .is_some_and(|hit| (hit.position - eye).length() < distance - 0.25)
        };
        let camera = WorldLayerCamera {
            eye,
            occluded: &occluded,
            viewer: None,
        };
        render::collect_world_surfaces(arena, eye, 48)
            .into_iter()
            .chain(render::collect_world_billboards(
                arena,
                self.camera.size(),
                view_projection,
                &camera,
                (right, up),
            ))
            .map(|surface| WorldSurface::laid_out(arena, surface, GuiInteraction::default()))
            .collect()
    }

    pub(super) fn camera_matrices(&self) -> (Vec3, Mat4) {
        self.camera.matrices()
    }

    pub(super) fn world_to_screen(&self, position: Vec3) -> Option<[f32; 2]> {
        self.camera.world_to_screen(position)
    }

    fn collect_lights(&mut self, gfx: &Gfx, world: &World) {
        const WAIT_FRAMES: u32 = 600;
        let loader = self
            .light_loader
            .get_or_insert_with(app::asset_loader::AssetLoader::new);
        let mut waiting = false;
        self.local_lights = render::collect_local_lights(
            world,
            world.lighting.is_realistic(),
            render::LightView {
                eye: Vec3::ZERO,
                forward: Vec3::NEG_Z,
            },
            MAX_LOCAL_LIGHTS,
            &self.scenario_weights,
            |kind, source| {
                let layer = loader.light_texture_for(gfx, kind, source);
                if layer.is_none() && !source.trim().is_empty() {
                    let asset = match kind {
                        render::LightTextureKind::Cookie => {
                            app::asset_loader::AssetKind::LightCookie
                        }
                        render::LightTextureKind::Profile => {
                            app::asset_loader::AssetKind::LightProfile
                        }
                    };
                    waiting |= !loader.settled(asset, source.trim());
                }
                layer
            },
        );
        self.lights_waiting = match (waiting, self.lights_waiting) {
            (false, _) => 0,
            (true, 0) => WAIT_FRAMES,
            (true, left) => left - 1,
        };
    }

    pub(crate) fn sync_light_textures(&mut self, gfx: &Gfx) -> bool {
        if self.lights_waiting == 0 {
            return false;
        }
        let Some(world) = self.world.take() else {
            return false;
        };
        if let Some(loader) = self.light_loader.as_mut() {
            loader.poll();
        }
        self.collect_lights(gfx, &world);
        self.world = Some(world);
        if self.lights_waiting == 1 {
            self.lights_waiting = 0;
        }
        true
    }

    pub(super) fn rebuild_from_world(&mut self, gfx: &Gfx, world: &World) {
        self.part_index = None;
        self.rebuild_world_look(gfx, world);
        self.rebuild_parts(gfx, world);
        self.rebuild_decals(gfx, world);
    }

    fn rebuild_world_look(&mut self, gfx: &Gfx, world: &World) {
        self.scene_lighting = world.lighting;
        self.scene_environment = render::environment_uniforms(world);
        self.apply_look();
        #[cfg(feature = "render-atmosphere")]
        {
            self.fog_volumes = render::fog_volumes(world);
        }
        self.reflection_probes = render::reflection_probes(world);
        self.light_probe_volumes = render::light_probe_volumes(world);
        let lightmaps = world.lightmap_bake();
        let same = |a: &Option<std::sync::Arc<_>>, b: &Option<std::sync::Arc<_>>| match (a, b) {
            (Some(a), Some(b)) => std::sync::Arc::ptr_eq(a, b),
            (None, None) => true,
            _ => false,
        };
        if !same(&self.lightmaps, &lightmaps) {
            self.geometries
                .retain(|key, _| !matches!(key, EditorGeometryKey::Lightmapped(..)));
        }
        self.lightmaps = lightmaps;
        self.scenario_weights = world.scenario_target_weights();
        self.material_variants = render::material_variants(world);
        self.decals = render::decal_projectors(world);
        self.surface_appearances = render::surface_appearances(world);
        self.collect_lights(gfx, world);
    }

    fn part_key<'w>(
        &self,
        world: &World,
        part: &EditorPart<'w>,
    ) -> (
        EditorGeometryKey,
        Option<&'w std::sync::Arc<asterune_game_core::instance::BakedGeometry>>,
        bool,
    ) {
        let baked = part
            .geometry
            .map(|component| component.baked())
            .filter(|baked| !baked.is_empty());
        let lightmapped = self.lightmaps.as_ref().and_then(|bake| {
            crate::lightmaps::lightmapped(world, part.id, bake)
                .map(|index| (std::sync::Arc::as_ptr(bake) as usize, index))
        });
        let key = if let Some((bake, index)) = lightmapped {
            EditorGeometryKey::Lightmapped(bake, index)
        } else if let Some(baked) = &baked {
            EditorGeometryKey::Baked(baked.key)
        } else {
            match part.shape {
                Shape::Block => EditorGeometryKey::Block(mesh::block_subdivisions(part.size)),
                Shape::Truss => EditorGeometryKey::Truss(mesh::truss_size_key(part.size)),
                shape => EditorGeometryKey::Primitive(shape as u8),
            }
        };
        let as_mesh = baked.is_some() || (lightmapped.is_some() && part.asset.is_some());
        (key, baked, as_mesh)
    }

    fn rebuild_parts(&mut self, gfx: &Gfx, world: &World) {
        let mut min = Vec3::splat(f32::INFINITY);
        let mut max = Vec3::splat(f32::NEG_INFINITY);
        let mut position = 0;
        let mut rest: Option<Vec<Option<(GpuMesh, MeshSource)>>> = None;
        let mut by_id: Option<HashMap<InstanceId, usize>> = None;
        for part in EditorPart::all(world) {
            let part = &part;
            let (key, baked, as_mesh) = self.part_key(world, part);
            let node = world.instances().node_handle(part.id);
            let pictures = PartPictures::of(world, part, baked.is_some());
            let half = part.size * 0.5;
            min = min.min(part.position - half);
            max = max.max(part.position + half);
            if rest.is_none() {
                if self
                    .mesh_sources
                    .get(position)
                    .is_some_and(|source| source.id == part.id)
                {
                    let mesh = &mut self.meshes[position];
                    let source = &mut self.mesh_sources[position];
                    position += 1;
                    if unchanged(mesh, source, part, key, node.as_ref(), &pictures) {
                        continue;
                    }
                    if source.pictures == pictures {
                        let geometry = self.geometries.get(&key).and_then(std::rc::Weak::upgrade);
                        let geometry = geometry.unwrap_or_else(|| {
                            make_geometry(
                                &mut self.geometries,
                                gfx,
                                key,
                                part,
                                baked,
                                self.lightmaps.as_deref(),
                            )
                        });
                        let dressed = source.dressed;
                        fit_mesh(gfx, mesh, geometry, part, as_mesh, &pictures);
                        *source = MeshSource {
                            id: part.id,
                            pose: (part.position, part.rotation),
                            key,
                            node,
                            dressed,
                            pictures,
                        };
                    } else {
                        let geometry = self.geometries.get(&key).and_then(std::rc::Weak::upgrade);
                        let geometry = geometry.unwrap_or_else(|| {
                            make_geometry(
                                &mut self.geometries,
                                gfx,
                                key,
                                part,
                                baked,
                                self.lightmaps.as_deref(),
                            )
                        });
                        let mut fresh = GpuMesh::new(
                            gfx,
                            Rc::clone(&geometry),
                            None,
                            part.color,
                            [1.0, 1.0],
                            false,
                            1,
                        );
                        fit_mesh(gfx, &mut fresh, geometry, part, as_mesh, &pictures);
                        *mesh = fresh;
                        *source = MeshSource {
                            id: part.id,
                            pose: (part.position, part.rotation),
                            key,
                            dressed: Dressed::new(&pictures),
                            node,
                            pictures,
                        };
                    }
                    continue;
                }
                let sources = self.mesh_sources.split_off(position);
                let meshes = self.meshes.split_off(position);
                rest = Some(
                    sources
                        .into_iter()
                        .zip(meshes)
                        .map(|(source, mesh)| Some((mesh, source)))
                        .collect(),
                );
            }
            let previous = rest.as_mut().expect("set aside above");
            let index = by_id
                .get_or_insert_with(|| {
                    previous
                        .iter()
                        .enumerate()
                        .filter_map(|(index, entry)| {
                            entry.as_ref().map(|(_, source)| (source.id, index))
                        })
                        .collect()
                })
                .get(&part.id)
                .copied();
            let mut kept = index.and_then(|index| previous[index].take());
            if let Some((mesh, source)) = &mut kept
                && unchanged(mesh, source, part, key, node.as_ref(), &pictures)
                && let Some((mesh, source)) = kept
            {
                self.mesh_sources.push(source);
                self.meshes.push(mesh);
                continue;
            }
            let geometry = self.geometries.get(&key).and_then(std::rc::Weak::upgrade);
            let geometry = geometry.unwrap_or_else(|| {
                make_geometry(
                    &mut self.geometries,
                    gfx,
                    key,
                    part,
                    baked,
                    self.lightmaps.as_deref(),
                )
            });
            let reused = kept.filter(|(_, source)| source.pictures == pictures);
            let dressed = reused
                .as_ref()
                .map_or(Dressed::new(&pictures), |(_, source)| source.dressed);
            let mut mesh = reused.map(|(mesh, _)| mesh).unwrap_or_else(|| {
                GpuMesh::new(
                    gfx,
                    Rc::clone(&geometry),
                    None,
                    part.color,
                    [1.0, 1.0],
                    false,
                    1,
                )
            });
            fit_mesh(gfx, &mut mesh, geometry, part, as_mesh, &pictures);
            self.mesh_sources.push(MeshSource {
                id: part.id,
                pose: (part.position, part.rotation),
                key,
                node,
                dressed,
                pictures,
            });
            self.meshes.push(mesh);
        }
        if rest.is_none() {
            self.mesh_sources.truncate(position);
            self.meshes.truncate(position);
        }
        drop(rest);
        if self.geometries.len() > 64 && self.geometries.len() > self.meshes.len() * 2 {
            self.geometries
                .retain(|_, geometry| geometry.strong_count() > 0);
        }
        if min.is_finite() && max.is_finite() {
            let radius = (max - min).length().max(8.0) * 0.65;
            self.scene_radius = radius;
            self.scene_bounds = Some((min, max));
            if !self.camera.placed {
                self.camera.frame_sphere((min + max) * 0.5, radius);
            }
        } else {
            self.scene_radius = 16.0;
            self.scene_bounds = None;
            if !self.camera.placed {
                self.camera.frame_sphere(Vec3::ZERO, 12.0);
            }
        }
    }

    pub(super) fn rebuild_changed(
        &mut self,
        gfx: &Gfx,
        world: &World,
        changed: &[(InstanceId, bool)],
    ) {
        self.rebuild_world_look(gfx, world);
        let arena = world.instances();
        let mut affected: HashSet<InstanceId> = HashSet::new();
        for &(id, below) in changed {
            affected.insert(id);
            if below && arena.get(id).is_some() {
                affected.extend(arena.walk_descendants(id));
            }
        }
        let index = self.part_index.get_or_insert_with(|| {
            self.mesh_sources
                .iter()
                .enumerate()
                .map(|(index, source)| (source.id, index))
                .collect()
        });
        let places: Vec<(InstanceId, Option<usize>)> = affected
            .iter()
            .map(|id| (*id, index.get(id).copied()))
            .collect();
        let mut gone = Vec::new();
        let (mut min, mut max) = self
            .scene_bounds
            .unwrap_or((Vec3::splat(f32::INFINITY), Vec3::splat(f32::NEG_INFINITY)));
        for (id, at) in places {
            let part = world
                .drawable(id)
                .filter(|part| part.renderable.transparency < 0.999)
                .map(|part| EditorPart::of(world, part));
            match part {
                Some(part) => {
                    let half = part.size * 0.5;
                    min = min.min(part.position - half);
                    max = max.max(part.position + half);
                    self.fit_part(gfx, world, &part, at);
                }
                None => gone.extend(at),
            }
        }
        gone.sort_unstable();
        for at in gone.into_iter().rev() {
            let removed = self.mesh_sources.swap_remove(at);
            self.meshes.swap_remove(at);
            if let Some(index) = self.part_index.as_mut() {
                index.remove(&removed.id);
                if let Some(moved) = self.mesh_sources.get(at) {
                    index.insert(moved.id, at);
                }
            }
        }
        if min.is_finite() && max.is_finite() {
            self.scene_radius = (max - min).length().max(8.0) * 0.65;
            self.scene_bounds = Some((min, max));
        }
        let decal = |id: InstanceId| {
            arena.get(id).is_some_and(|node| {
                matches!(
                    node.component,
                    asterune_game_core::instance::InstanceComponent::FaceAppearance(_)
                )
            })
        };
        if affected.iter().any(|id| decal(*id)) {
            self.rebuild_decals(gfx, world);
        }
    }

    fn fit_part(&mut self, gfx: &Gfx, world: &World, part: &EditorPart, at: Option<usize>) {
        let (key, baked, as_mesh) = self.part_key(world, part);
        let node = world.instances().node_handle(part.id);
        let pictures = PartPictures::of(world, part, baked.is_some());
        let geometry = |scene: &mut Self| {
            scene
                .geometries
                .get(&key)
                .and_then(std::rc::Weak::upgrade)
                .unwrap_or_else(|| {
                    make_geometry(
                        &mut scene.geometries,
                        gfx,
                        key,
                        part,
                        baked,
                        scene.lightmaps.as_deref(),
                    )
                })
        };
        if let Some(at) = at
            && unchanged(
                &mut self.meshes[at],
                &self.mesh_sources[at],
                part,
                key,
                node.as_ref(),
                &pictures,
            )
        {
            return;
        }
        let geometry = geometry(self);
        let source = MeshSource {
            id: part.id,
            pose: (part.position, part.rotation),
            key,
            node,
            dressed: Dressed::new(&pictures),
            pictures,
        };
        match at {
            Some(at) if self.mesh_sources[at].pictures == source.pictures => {
                let dressed = self.mesh_sources[at].dressed;
                fit_mesh(
                    gfx,
                    &mut self.meshes[at],
                    geometry,
                    part,
                    as_mesh,
                    &source.pictures,
                );
                self.mesh_sources[at] = MeshSource { dressed, ..source };
            }
            _ => {
                let mut mesh = GpuMesh::new(
                    gfx,
                    Rc::clone(&geometry),
                    None,
                    part.color,
                    [1.0, 1.0],
                    false,
                    1,
                );
                fit_mesh(gfx, &mut mesh, geometry, part, as_mesh, &source.pictures);
                match at {
                    Some(at) => {
                        self.meshes[at] = mesh;
                        self.mesh_sources[at] = source;
                    }
                    None => {
                        if let Some(index) = self.part_index.as_mut() {
                            index.insert(part.id, self.meshes.len());
                        }
                        self.meshes.push(mesh);
                        self.mesh_sources.push(source);
                    }
                }
            }
        }
    }

    pub fn sync_pictures(&mut self, gfx: &Gfx) -> bool {
        let change = self.pictures_seen.poll();
        if change != assets::AssetChange::Nothing {
            for source in &mut self.mesh_sources {
                if (change.reaches(&source.pictures.texture)
                    || source
                        .pictures
                        .surface
                        .as_ref()
                        .is_some_and(|request| request.reached_by(&change)))
                    && source.dressed == Dressed::Whole
                {
                    source.dressed = Dressed::Loading;
                }
            }
        }
        if let Some(world) = self.world.as_ref()
            && self.entity_surfaces.collect(world.entities())
        {
            self.surface_appearances = render::surface_appearances(world);
            self.entity_worn = None;
        }
        if change != assets::AssetChange::Nothing {
            self.entity_worn = None;
        }
        let undressed = |source: &MeshSource| source.dressed != Dressed::Whole;
        let entities_undressed = self
            .entity_worn
            .as_ref()
            .is_none_or(|(_, settled)| !settled);
        if self.covered || !(entities_undressed || self.mesh_sources.iter().any(undressed)) {
            return false;
        }
        let store = self.pictures.get_or_insert_with(app::PartTextureStore::new);
        store.poll();
        let mut textures = store.view(gfx);
        let mut pending = false;
        if entities_undressed {
            let (worn, settled) = self.entity_surfaces.resolve(&mut textures);
            pending |= !settled;
            self.entity_worn = Some((worn, settled));
        }
        for (source, mesh) in self.mesh_sources.iter_mut().zip(&mut self.meshes) {
            if source.dressed == Dressed::Whole {
                continue;
            }
            let (color, mut done) = textures.mesh_texture(&source.pictures.texture);
            let maps = source.pictures.surface.as_ref().map(|request| {
                let maps = textures.resolve_surface_maps(request);
                done &= textures.surface_maps.settled(request);
                maps
            });
            if source.dressed == Dressed::SmallCopies && !done {
                pending = true;
                continue;
            }
            if let Some(maps) = maps {
                if mesh.surface_key() != Some(maps.key) {
                    mesh.set_surface_maps(
                        gfx,
                        maps.color.as_deref().or(color.as_deref()),
                        maps.normal.as_deref(),
                        maps.surface.as_deref(),
                        maps.emissive.as_deref(),
                        maps.flags,
                    );
                    mesh.set_surface_key(maps.key);
                    mesh.rewrite(gfx);
                }
                mesh.surface_residency = Some(maps);
            } else if let Some(color) = color
                && mesh
                    .texture_residency
                    .as_ref()
                    .is_none_or(|worn| !Rc::ptr_eq(worn, &color))
            {
                mesh.set_surface_maps(gfx, Some(&color), None, None, None, 0);
                mesh.rewrite(gfx);
                mesh.texture_residency = Some(color);
            }
            source.dressed = if done {
                Dressed::Whole
            } else {
                Dressed::Loading
            };
            pending |= !done;
        }
        pending
    }

    pub(super) fn rebuild_decals(&mut self, gfx: &Gfx, world: &World) {
        let change = self.decals_seen.poll();
        if change != assets::AssetChange::Nothing {
            self.failed_decals.retain(|source| !change.reaches(source));
            self.decal_sources
                .retain(|_, source| !change.reaches(source));
        }
        struct Wanted {
            id: InstanceId,
            source: String,
            face: u8,
            transparency: f32,
            tiled: bool,
            metres_per_tile: [f32; 2],
            shape: Shape,
            position: Vec3,
            rotation: Quat,
            size: Vec3,
        }
        let wanted: Vec<Wanted> = world
            .face_appearances()
            .filter_map(|(id, parent, value)| {
                let part = EditorPart::of(world, world.drawable(parent)?);
                (!value.texture.trim().is_empty()
                    && value.transparency < 0.999
                    && part.transparency < 0.999)
                    .then(|| Wanted {
                        id,
                        source: value.texture.trim().to_owned(),
                        face: value.face,
                        transparency: value.transparency,
                        tiled: value.tiled,
                        metres_per_tile: [value.metres_per_tile_u, value.metres_per_tile_v],
                        shape: part.shape,
                        position: part.position,
                        rotation: part.rotation,
                        size: part.size,
                    })
            })
            .collect();
        let live: HashSet<InstanceId> = wanted.iter().map(|decal| decal.id).collect();
        self.decal_meshes.retain(|id, _| live.contains(id));
        self.decal_sources.retain(|id, _| live.contains(id));

        for decal in wanted {
            let geometry = Rc::clone(
                self.decal_geometries
                    .entry((decal.shape as u8, decal.face))
                    .or_insert_with(|| {
                        let (vertices, indices) = decal_face(decal.shape, decal.face);
                        Geometry::new(gfx, &vertices, &indices)
                    }),
            );
            if self.decal_sources.get(&decal.id) != Some(&decal.source) {
                self.decal_meshes.remove(&decal.id);
                if !self.failed_decals.contains(&decal.source) {
                    match app::load_decal_pixels(&decal.source) {
                        Ok((pixels, size)) => {
                            let mut mesh = GpuMesh::new(
                                gfx,
                                Rc::clone(&geometry),
                                Some((&pixels, size)),
                                [1.0, 1.0, 1.0, 1.0 - decal.transparency],
                                [1.0; 2],
                                decal.tiled,
                                3,
                            );
                            mesh.set_decal();
                            self.decal_meshes.insert(decal.id, mesh);
                        }
                        Err(error) => {
                            tracing::warn!("Cannot draw decal '{}': {error:#}", decal.source);
                            self.failed_decals.insert(decal.source.clone());
                        }
                    }
                }
                self.decal_sources.insert(decal.id, decal.source.clone());
            }
            let Some(mesh) = self.decal_meshes.get_mut(&decal.id) else {
                continue;
            };
            mesh.geometry = geometry;
            mesh.set_color([1.0, 1.0, 1.0, 1.0 - decal.transparency]);
            let dimensions = app::decal_face_dimensions(decal.face, decal.size);
            mesh.set_uv_scale(if decal.tiled {
                [
                    dimensions.x / decal.metres_per_tile[0].max(0.001),
                    dimensions.y / decal.metres_per_tile[1].max(0.001),
                ]
            } else {
                [1.0, 1.0]
            });
            mesh.write_model(
                gfx,
                Mat4::from_scale_rotation_translation(decal.size, decal.rotation, decal.position),
            );
        }
    }
}

fn dress_material(mesh: &mut GpuMesh, part: &EditorPart, pictures: &PartPictures) {
    mesh.set_material(part.material, part.material_asset);
    mesh.set_material_variant(part.material_variant, part.material);
    if let Some(surface) = &pictures.surface {
        mesh.set_surface_appearance_slot(surface.material_slot);
    }
}

fn unchanged(
    mesh: &mut GpuMesh,
    source: &MeshSource,
    part: &EditorPart,
    key: EditorGeometryKey,
    node: Option<&SharedNode>,
    pictures: &PartPictures,
) -> bool {
    if source.key != key
        || source.pose != (part.position, part.rotation)
        || source.pictures != *pictures
        || !source
            .node
            .as_ref()
            .zip(node)
            .is_some_and(|(kept, now)| std::sync::Arc::ptr_eq(kept, now))
    {
        return false;
    }
    let word = mesh.material_word();
    dress_material(mesh, part, pictures);
    mesh.material_word() == word
}

fn make_geometry(
    geometries: &mut HashMap<EditorGeometryKey, std::rc::Weak<Geometry>>,
    gfx: &Gfx,
    key: EditorGeometryKey,
    part: &EditorPart,
    baked: Option<&std::sync::Arc<asterune_game_core::instance::BakedGeometry>>,
    lightmaps: Option<&asterune_game_core::baked_lighting::ProbeGridOrCube>,
) -> Rc<Geometry> {
    let (vertices, indices) = match key {
        EditorGeometryKey::Lightmapped(_, index) => crate::lightmaps::drawn_mesh(
            lightmaps
                .and_then(|bake| bake.as_lightmaps())
                .expect("a lightmapped key has its lightmaps"),
            index,
        ),
        EditorGeometryKey::Baked(_) => {
            let baked = baked.expect("a baked key has its bake");
            (
                baked
                    .vertices
                    .iter()
                    .map(|vertex| Vertex {
                        position: vertex.position,
                        normal: vertex.normal,
                        uv: vertex.uv,
                        color: Vertex::linear_color(vertex.color),
                        ..Vertex::PLAIN
                    })
                    .collect(),
                baked.indices.to_vec(),
            )
        }
        EditorGeometryKey::Block(subdivisions) => mesh::subdivided_cuboid(subdivisions),
        EditorGeometryKey::Truss(_) => mesh::truss_mesh(part.size, TrussStyle::default()),
        EditorGeometryKey::Primitive(_) => shape_geometry(part.shape),
    };
    let geometry = Geometry::new(gfx, &vertices, &indices);
    geometries.insert(key, Rc::downgrade(&geometry));
    geometry
}

fn fit_mesh(
    gfx: &Gfx,
    mesh: &mut GpuMesh,
    geometry: Rc<Geometry>,
    part: &EditorPart,
    baked: bool,
    pictures: &PartPictures,
) {
    let mut color = part.color;
    color[3] = effective_part_alpha(part.material, part.transparency, part.reflectance);
    let uv_scale = if baked {
        [1.0, 1.0]
    } else {
        [(part.size.x / 2.0).max(1.0), (part.size.z / 2.0).max(1.0)]
    };
    mesh.geometry = geometry;
    mesh.static_shadow = part.anchored;
    mesh.set_color(color);
    mesh.set_uv_scale(uv_scale);
    dress_material(mesh, part, pictures);
    mesh.set_reflectance(part.reflectance);
    mesh.set_surface_types(if baked {
        [crate::render::FACE_NO_OUTLINES; 6]
    } else {
        [crate::render::FACE_OUTLINED; 6]
    });
    let model = match (baked, part.asset, part.geometry) {
        (true, Some(asset), _) => {
            Mat4::from_rotation_translation(part.rotation, part.position)
                * Mat4::from_translation(asset.offset)
                * Mat4::from_scale(asset.scale.abs())
        }
        (true, None, Some(geometry)) => Mat4::from_scale_rotation_translation(
            geometry.scale_for(part.size),
            part.rotation,
            part.position,
        ),
        _ => Mat4::from_scale_rotation_translation(part.size, part.rotation, part.position),
    };
    mesh.write_model(gfx, model);
}

pub(super) fn fit_far_mesh(
    gfx: &Gfx,
    mesh: &mut GpuMesh,
    geometry: Rc<Geometry>,
    part: &EditorPart,
    pictures: &PartPictures,
) {
    fit_mesh(gfx, mesh, geometry, part, true, pictures);
}

const POINTED_TINT: f32 = 0.18;

impl EditorScene {
    fn apply_pointed_tints(&self, gfx: &Gfx) {
        let mut previous = self.pointed_tints.borrow_mut();
        if previous.is_empty() && self.people.iter().all(|person| person.hovered.is_none()) {
            return;
        }
        let place = |part: InstanceId| match self.part_index.as_ref() {
            Some(index) => index.get(&part).copied(),
            None => self
                .mesh_sources
                .iter()
                .position(|source| source.id == part),
        };
        let mut wanted: Vec<(usize, InstanceId, [f32; 4])> = Vec::new();
        for person in &self.people {
            let Some(id) = person.hovered else { continue };
            let [r, g, b, _] = person.colour;
            for part in self.parts_of(id) {
                if let Some(at) = place(part) {
                    wanted.push((at, part, [r, g, b, POINTED_TINT]));
                }
            }
        }
        for part in previous.iter() {
            if !wanted.iter().any(|(_, wanted, _)| wanted == part)
                && let Some(at) = place(*part)
                && let Some(mesh) = self.meshes.get(at)
            {
                mesh.set_mixed_tint(gfx, None);
            }
        }
        previous.clear();
        for (at, part, tint) in wanted {
            if let Some(mesh) = self.meshes.get(at) {
                mesh.set_mixed_tint(gfx, Some(tint));
                previous.push(part);
            }
        }
    }

    fn apply_view_mode(&self, gfx: &Gfx, eye: Vec3) {
        use asterune_game_core::devtools::{self, ViewTint, tint};
        let view = self.view_mode();
        let tinting = devtools::view_tint(view);
        let (_, height) = self.size();
        let pixels_per_unit =
            height as f32 * 0.5 / (self.camera.field_of_view() * 0.5).tan().max(1e-3);
        let tinted = self.tinted.replace(tinting.is_some());
        let meshes = if tinting.is_some() || tinted {
            self.meshes.as_slice()
        } else {
            &[]
        };
        for (source, mesh) in self.mesh_sources.iter().zip(meshes) {
            let colour = tinting.map(|kind| match kind {
                ViewTint::Lod => tint::lod(self.mesh_lod(source.id)),
                ViewTint::TriangleDensity => {
                    let (centre, radius) = mesh.world_sphere();
                    let distance = centre.distance(eye).max(1e-3);
                    let pixels = radius / distance * pixels_per_unit;
                    let area = (std::f32::consts::PI * pixels * pixels).max(1.0);
                    tint::density(mesh.geometry.index_count as f32 / 3.0 / area)
                }
                ViewTint::PhysicsSleep => {
                    let fixed = self
                        .world
                        .as_ref()
                        .is_none_or(|world| world.is_fixed(source.id));
                    if fixed { tint::STATIC } else { tint::ASLEEP }
                }
            });
            mesh.set_debug_tint(gfx, colour);
        }
        let pass = devtools::view_pass(view).map(|pass| render::ViewPassFrame {
            pass,
            color: render::ViewPassFrame::color_for(pass, view),
            meshes: self
                .meshes
                .iter()
                .filter_map(|mesh| {
                    Some(render::ViewPassMesh {
                        geometry: std::rc::Rc::clone(&mesh.geometry),
                        model: mesh.model()?,
                    })
                })
                .collect(),
            groups: Vec::new(),
        });
        gfx.set_view_pass(pass);
    }
}
