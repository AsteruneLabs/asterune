use super::passes::FrameContext;
use crate::render::constants::SHADOW_CASCADES;
use crate::render::geometry::drawn_as::DrawnAs;
use crate::render::geometry::mesh::GpuMesh;
use crate::render::gfx::Gfx;
use crate::render::lighting::shadow::{
    Casters, LocalShadowPipelines, SHADOW_FORMAT, ShadowQuality, ShadowTolerance,
};
use crate::render::scene::{BoundingSphere, CascadeVolume};

impl Gfx {
    fn fog_active(&self) -> bool {
        #[cfg(feature = "render-atmosphere")]
        return self.volumetric_fog.active();
        #[cfg(not(feature = "render-atmosphere"))]
        false
    }

    pub(crate) fn local_shadow_tolerance(&self) -> ShadowTolerance {
        let camera = self.frame_camera.get();
        let view_proj = glam::Mat4::from_cols_array_2d(&camera.view_proj);
        let axis = |row| view_proj.row(row).truncate().length();
        let height = self.world_rect()[3].max(1.0);
        ShadowTolerance {
            eye: glam::Vec4::from_array(camera.camera_pos).truncate(),
            pixel: if axis(3) > 1.0e-6 {
                2.0 / (height * axis(1).max(1.0e-3))
            } else {
                0.0
            },
            seconds: self.frame_seconds.get(),
            unseen: !self.secondary_view.get() && !self.fog_active(),
        }
    }

    pub(super) fn local_shadow_pass(&self, frame: &mut FrameContext<'_>) {
        if !frame.quality.shadows {
            return;
        }
        let casters = &*frame
            .casters
            .get_or_insert_with(|| Casters::new(&frame.draws.shadow_casters));
        #[cfg(feature = "particles")]
        let particles = crate::render::particles::MeshParticleCasters {
            batcher: frame.particles,
            gpu: self.gpu_particles.as_ref(),
        };
        #[cfg(feature = "particles")]
        let moving = Some(&particles as &dyn crate::render::lighting::shadow::MovingShadowCasters);
        #[cfg(not(feature = "particles"))]
        let moving = None;
        let tolerance = Some(self.local_shadow_tolerance());
        if let Some(cull) = &self.gpu_cull {
            cull.sight.answers(|[point, projected], seen| {
                self.point_shadows
                    .sighted(point, |lamp| seen[0] >> lamp & 1 != 0);
                self.projected_shadows
                    .sighted(projected, |lamp| seen[1] >> lamp & 1 != 0);
            });
        }
        let rows = self.still_meshes.borrow();
        self.point_shadows.render(
            self,
            &rows,
            &mut frame.encoder,
            &LocalShadowPipelines {
                masked: &self.shadow_pipelines.point,
                solid: &self.shadow_pipelines.point_solid,
                batched: &self.shadow_pipelines.static_point,
                batched_masked: &self.shadow_pipelines.static_sun,
                instanced: &self.shadow_pipelines.static_point,
                static_model: &self.static_model_bg,
            },
            casters,
            frame.part_bundle,
            moving,
            frame.refresh_local_shadows,
            tolerance,
        );
        self.projected_shadows.render(
            self,
            &rows,
            &mut frame.encoder,
            &LocalShadowPipelines {
                masked: &self.shadow_pipelines.sun,
                solid: &self.shadow_pipelines.sun_solid,
                batched: &self.shadow_pipelines.static_sun_solid,
                batched_masked: &self.shadow_pipelines.static_sun,
                instanced: &self.shadow_pipelines.static_sun,
                static_model: &self.static_model_bg,
            },
            casters,
            frame.part_bundle,
            moving,
            frame.refresh_local_shadows,
            tolerance,
        );
    }

    pub(super) fn sun_shadow_pass(&self, frame: &mut FrameContext<'_>) {
        if !frame.quality.shadows {
            return;
        }
        let camera = self.frame_camera.get();
        let sun_dark =
            camera.key_color[0] <= 0.0 && camera.key_color[1] <= 0.0 && camera.key_color[2] <= 0.0;
        if (camera.ambient[3] < 0.5 || sun_dark) && camera.local_meta[3] as u32 == 0 {
            return;
        }
        let cascade_matrices = self.sun_shadows.matrices.get();
        let casters = &frame.draws.shadow_casters;
        let scan = &*frame
            .casters
            .get_or_insert_with(|| Casters::new(&frame.draws.shadow_casters));
        let Casters {
            still: stationary,
            spheres,
            ..
        } = scan;
        let resolution = self.sun_shadows.texture.width() as f32;
        let halves = cascade_matrices.map(|matrix| 1.0 / matrix.row(0).truncate().length());
        let drawn = halves.map(|half| DrawnAs::Cast(2.0 * half / resolution));
        let bundle = frame.part_bundle.map_or(0, |bundle| bundle.id());
        let along = halves.map(|half| {
            let ground = frame
                .terrain
                .map_or(0, |terrain| terrain.cast_key(half, 2.0 * half / resolution));
            bundle.wrapping_mul(0x9e37_79b9_7f4a_7c15) ^ ground
        });
        let mut clusters = self.sun_shadows.clusters.borrow_mut();
        clusters.fit(scan.places, spheres);
        let mut inside = self.sun_shadows.casters.borrow_mut();
        let mut stationary_keys = [0; SHADOW_CASCADES];
        for (cascade, inside) in inside.iter_mut().enumerate() {
            let matrix = cascade_matrices[cascade];
            if inside.gather(scan.places, &clusters, spheres, matrix) {
                inside.sort_out(stationary, drawn[cascade]);
            }
            stationary_keys[cascade] =
                scan.sun_key(inside, (matrix, along[cascade]), drawn[cascade]);
        }
        {
            let mut multi = self.sun_shadows.multi.borrow_mut();
            for (cascade, batch) in multi.iter_mut().enumerate() {
                batch.prepare_sun(
                    self,
                    stationary,
                    &inside[cascade].inside,
                    stationary_keys[cascade],
                    drawn[cascade],
                );
            }
        }
        let multi = self.sun_shadows.multi.borrow();
        if multi.iter().any(|batch| batch.active()) {
            self.sun_shadows.cells.borrow_mut().suspend();
        } else {
            self.sun_shadows.cells.borrow_mut().refresh(self, casters);
        }
        let cells = self.sun_shadows.cells.borrow();
        let bundle_indices = frame.part_bundle.map_or(0, |bundle| bundle.total_indices());
        let static_indices = scan.still_indices.saturating_add(bundle_indices);
        let worth_caching = (scan.moving.len() < 32
            && self.entity_meshes.as_ref().is_none_or(|m| m.is_empty())
            && static_indices > 0)
            || static_indices >= 8_192
            || frame.terrain.is_some_and(|terrain| !terrain.is_empty());
        let secondary = self.secondary_view.get();
        let mut entities_bounded = true;
        if let Some(meshes) = self.entity_meshes.as_ref() {
            entities_bounded = meshes.is_empty() || meshes.shadow_bounds_known();
            if !secondary {
                meshes.set_shadow_bounds_wanted(worth_caching);
            }
        }
        let cache_eligible = worth_caching && !secondary && entities_bounded;
        if secondary {
            self.sun_shadows.cache.borrow_mut().clobbered();
        } else if !cache_eligible {
            self.sun_shadows.cache.borrow_mut().invalidate_destination();
        }
        let shared = !cache_eligible && !cells.active && !multi.iter().any(|batch| batch.active());
        let mut all_instances = self.sun_shadows.instances.borrow_mut();
        let mut leftovers: Vec<&GpuMesh> = Vec::new();
        if shared {
            leftovers.extend(frame.draws.shadow_casters.iter().copied());
            all_instances[SHADOW_CASCADES].prepare(
                &self.device,
                &self.queue,
                &mut leftovers,
                None,
                drawn[0],
            );
        }
        let moving: Vec<&GpuMesh> =
            if cache_eligible || cells.active || multi.iter().any(|batch| batch.active()) {
                scan.moving.iter().map(|(mesh, _)| *mesh).collect()
            } else {
                Vec::new()
            };
        let moving_bounds: Vec<_> = moving.iter().map(|mesh| mesh.bounds()).collect();
        let mut moving_left = Vec::new();
        if !shared && !moving.is_empty() {
            moving_left.extend(moving.iter().copied());
            all_instances[SHADOW_CASCADES].prepare(
                &self.device,
                &self.queue,
                &mut moving_left,
                None,
                drawn[0],
            );
        }
        let mut redrawn: Vec<BoundingSphere> = Vec::new();
        if cache_eligible {
            if let Some(meshes) = self.entity_meshes.as_ref().filter(|m| !m.is_empty()) {
                let distance = ShadowQuality::from_environment().distance();
                redrawn.extend(meshes.shadow_bounds(frame.camera, distance));
            }
            #[cfg(feature = "particles")]
            {
                redrawn.extend(frame.particles.mesh_shadow_bounds());
                if let Some(gpu) = &self.gpu_particles {
                    redrawn.extend(gpu.mesh_shadow_reach());
                }
            }
        }
        let damage_bounds: Vec<BoundingSphere> =
            moving_bounds.iter().chain(&redrawn).copied().collect();
        let far_off = crate::render::uniforms::far_cascade_off();
        for cascade in 0..SHADOW_CASCADES {
            if cascade == crate::render::constants::FAR_CASCADE
                && cascade_matrices[cascade] == far_off
            {
                continue;
            }
            let cached_stationary = cache_eligible
                && self.sun_shadows.cache.borrow_mut().prepare(
                    self,
                    &mut frame.encoder,
                    casters,
                    &damage_bounds,
                    cascade,
                    cascade_matrices[cascade],
                    stationary_keys[cascade] ^ along[cascade],
                    inside[cascade].leaves,
                    drawn[cascade],
                    frame.part_bundle,
                    frame.terrain,
                );
            let cascade_volume = CascadeVolume::new(cascade_matrices[cascade]);
            const CASCADE_MEMBERSHIP_MARGIN: f32 = 3.36;
            let elsewhere = |mesh: &GpuMesh| {
                let batched_static = if multi[cascade].active() {
                    multi[cascade].contains(mesh)
                } else {
                    cells.active && mesh.static_shadow
                };
                cached_stationary && mesh.static_shadow || batched_static
            };
            let covers = |mesh: &GpuMesh| {
                if elsewhere(mesh) {
                    return false;
                }
                let mut bounds = mesh.bounds();
                bounds.radius += CASCADE_MEMBERSHIP_MARGIN;
                cascade_volume.intersects(bounds)
            };
            let only_moving =
                !shared && (cached_stationary || cells.active && !multi[cascade].active());
            let source = if shared {
                &leftovers
            } else if only_moving {
                &moving_left
            } else {
                &frame.draws.shadow_casters
            };
            let mut covered: Vec<&GpuMesh> = if std::ptr::eq(source, &frame.draws.shadow_casters) {
                let mut covered: Vec<&GpuMesh> =
                    moving.iter().copied().filter(|mesh| covers(mesh)).collect();
                covered.extend(
                    inside[cascade]
                        .inside
                        .iter()
                        .map(|index| stationary[*index as usize])
                        .filter(|mesh| !elsewhere(mesh)),
                );
                covered
            } else {
                source.iter().copied().filter(|mesh| covers(mesh)).collect()
            };
            let instances = if shared || only_moving {
                &all_instances[SHADOW_CASCADES]
            } else {
                let own = &mut all_instances[cascade];
                own.prepare(
                    &self.device,
                    &self.queue,
                    &mut covered,
                    None,
                    drawn[cascade],
                );
                &*own
            };
            if cached_stationary && covered.is_empty() {
                let hits = |bounds: &BoundingSphere| {
                    let mut bounds = *bounds;
                    bounds.radius += CASCADE_MEMBERSHIP_MARGIN;
                    cascade_volume.intersects(bounds)
                };
                let moving_hits_cascade = !instances.is_empty() && moving_bounds.iter().any(hits);
                if !moving_hits_cascade && !redrawn.iter().any(hits) {
                    continue;
                }
            }
            let mut key = 0x9e37_79b9_7f4a_7c15_u64
                ^ instances.layout().wrapping_mul(0x2545_f491_4f6c_dd1d)
                ^ u64::from(shared)
                ^ u64::from(only_moving) << 1;
            for mesh in &covered {
                key ^= mesh.identity(drawn[cascade].geometry(mesh));
            }
            key ^= (covered.len() as u64).wrapping_mul(0xbf58_476d_1ce4_e5b9);
            let mut pass = frame
                .encoder
                .begin_render_pass(&wgpu::RenderPassDescriptor {
                    label: Some("sun_shadow_pass"),
                    color_attachments: &[],
                    depth_stencil_attachment: Some(wgpu::RenderPassDepthStencilAttachment {
                        view: &self.sun_shadows.target_views[cascade],
                        depth_ops: Some(wgpu::Operations {
                            load: if cached_stationary {
                                wgpu::LoadOp::Load
                            } else {
                                wgpu::LoadOp::Clear(1.0)
                            },
                            store: wgpu::StoreOp::Store,
                        }),
                        stencil_ops: None,
                    }),
                    timestamp_writes: crate::render::gpu_scopes::render("sun_shadow_pass"),
                    ..Default::default()
                });
            let mut bundles = self.sun_shadows.bundles.borrow_mut();
            let kept = &mut bundles[cascade];
            if let Some(found) = kept.iter().position(|(known, _)| *known == key) {
                let hit = kept.remove(found);
                kept.push(hit);
            } else {
                const KEPT_BUNDLES: usize = 4;
                if kept.len() >= KEPT_BUNDLES {
                    kept.remove(0);
                }
                let mut encoder = self.device.create_render_bundle_encoder(
                    &wgpu::RenderBundleEncoderDescriptor {
                        label: Some("sun_shadow_caster_bundle"),
                        color_formats: &[],
                        depth_stencil: Some(wgpu::RenderBundleDepthStencil {
                            format: SHADOW_FORMAT,
                            depth_read_only: false,
                            stencil_read_only: true,
                        }),
                        sample_count: 1,
                        multiview: None,
                    },
                );
                encoder.set_bind_group(0, &self.sun_shadows.camera_bgs[cascade], &[]);
                let mut last_masked: Option<bool> = None;
                for mesh in &covered {
                    let masked = mesh.alpha_masked();
                    if last_masked != Some(masked) {
                        encoder.set_pipeline(if masked {
                            &self.shadow_pipelines.sun
                        } else {
                            &self.shadow_pipelines.sun_solid
                        });
                        last_masked = Some(masked);
                    }
                    let geometry = drawn[cascade].geometry(mesh);
                    encoder.set_bind_group(1, mesh.bind_group(), &[]);
                    encoder.set_vertex_buffer(0, Some(geometry.vbuf.slice(..)));
                    encoder.set_index_buffer(geometry.ibuf.slice(..), wgpu::IndexFormat::Uint32);
                    encoder.draw_indexed(0..geometry.index_count, 0, 0..1);
                }
                instances.encode_sun_shadow(self, &mut encoder, cascade);
                kept.push((
                    key,
                    encoder.finish(&wgpu::RenderBundleDescriptor {
                        label: Some("sun_shadow_caster_bundle"),
                    }),
                ));
            }
            if let Some((_, bundle)) = kept.last() {
                pass.execute_bundles(std::iter::once(bundle));
            }
            if multi[cascade].active() && !cached_stationary {
                multi[cascade].draw_sun(self, &mut pass, cascade);
            } else if cells.active && !cached_stationary {
                cells.draw(&mut pass, cascade, cascade_matrices[cascade]);
            }
            if let Some(bundle) = frame.part_bundle.filter(|_| !cached_stationary) {
                pass.set_pipeline(&self.shadow_pipelines.static_sun_solid);
                pass.set_bind_group(0, &self.sun_shadows.camera_bgs[cascade], &[]);
                pass.set_bind_group(1, &self.static_model_bg, &[]);
                bundle.encode_cascade_casters(&mut pass, cascade_matrices[cascade]);
            }
            if let Some(terrain) = frame.terrain.filter(|_| !cached_stationary) {
                self.draw_terrain_shadow(&mut pass, terrain, cascade, cascade_matrices[cascade]);
            }
            if let Some(meshes) = self.entity_meshes.as_ref().filter(|m| !m.is_empty()) {
                pass.set_bind_group(0, &self.sun_shadows.camera_bgs[cascade], &[]);
                let masked = &self.shadow_pipelines.static_sun;
                let solid = &self.shadow_pipelines.static_sun_solid;
                meshes.draw(
                    &mut pass,
                    Some(cascade),
                    false,
                    &self.static_model_bg,
                    |needs| {
                        Some(if needs.alpha_mask {
                            masked.clone()
                        } else {
                            solid.clone()
                        })
                    },
                );
            }
            #[cfg(feature = "particles")]
            {
                pass.set_bind_group(0, &self.sun_shadows.camera_bgs[cascade], &[]);
                pass.set_bind_group(1, &self.static_model_bg, &[]);
                let pipeline = &self.shadow_pipelines.static_sun;
                Self::draw_mesh_particle_shadows(&mut pass, frame.particles, pipeline, None);
                if let Some(gpu) = &self.gpu_particles {
                    gpu.draw_mesh_shadows(&mut pass, frame.particles, pipeline, None);
                }
            }
        }
    }
}
