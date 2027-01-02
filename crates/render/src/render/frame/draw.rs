use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use anyhow::Result;
use asterune_core_types::enums::RENDER_LAYER_VIEWMODEL;

use crate::render::frame::passes::{DisplayChain, FrameContext, FrameDraws, PlanStep};
use crate::render::geometry::bundle::WorldRenderBundle;
use crate::render::geometry::mesh::GpuMesh;
use crate::render::geometry::still_meshes::{self, StillCull};
use crate::render::gfx::{FrameCapture, Gfx, RenderTarget, RenderTimings};
use crate::render::gui::GuiRenderData;
use crate::render::materials::material_variants::MaterialRows;
use crate::render::particles::particle_batch::ParticleBatcher;
use crate::render::post::post_process::PostSource;
use crate::render::scene::Frustum;
use crate::render::schedule::Pass;
#[cfg(feature = "render-water")]
use crate::render::terrain::water_look::WATER_FLOW_CYCLE;
use crate::render::{GpuPassTimings, TerrainScene, buffers, effects};
use crate::settings::AntiAliasing;
use crate::{screenshots, settings};

struct FrameReadback {
    buffer: wgpu::Buffer,
    width: u32,
    height: u32,
    padded: u32,
    format: wgpu::TextureFormat,
}

impl FrameReadback {
    fn copy(
        device: &wgpu::Device,
        encoder: &mut wgpu::CommandEncoder,
        texture: &wgpu::Texture,
        [x, y, width, height]: [u32; 4],
    ) -> Self {
        let padded = (width * 4).next_multiple_of(wgpu::COPY_BYTES_PER_ROW_ALIGNMENT);
        let buffer = buffers::readback(
            device,
            "frame_capture",
            u64::from(padded) * u64::from(height),
        );
        encoder.copy_texture_to_buffer(
            wgpu::TexelCopyTextureInfo {
                origin: wgpu::Origin3d { x, y, z: 0 },
                ..texture.as_image_copy()
            },
            wgpu::TexelCopyBufferInfo {
                buffer: &buffer,
                layout: wgpu::TexelCopyBufferLayout {
                    offset: 0,
                    bytes_per_row: Some(padded),
                    rows_per_image: Some(height),
                },
            },
            wgpu::Extent3d {
                width,
                height,
                depth_or_array_layers: 1,
            },
        );
        Self {
            buffer,
            width,
            height,
            padded,
            format: texture.format(),
        }
    }

    fn pixels(&self) -> Result<screenshots::Pixels, String> {
        let mapped = self
            .buffer
            .slice(..)
            .get_mapped_range()
            .map_err(|error| error.to_string())?;
        let mut pixels = Vec::with_capacity((self.width * self.height * 4) as usize);
        for row in mapped.chunks_exact(self.padded as usize) {
            pixels.extend_from_slice(&row[..self.width as usize * 4]);
        }
        drop(mapped);
        self.buffer.unmap();
        if matches!(
            self.format,
            wgpu::TextureFormat::Bgra8Unorm | wgpu::TextureFormat::Bgra8UnormSrgb
        ) {
            for pixel in pixels.as_chunks_mut::<4>().0 {
                pixel.swap(0, 2);
            }
        }
        Ok((self.width, self.height, pixels))
    }

    fn screenshot(self, reply: impl FnOnce(Result<screenshots::Pixels, String>) + Send + 'static) {
        self.buffer
            .clone()
            .slice(..)
            .map_async(wgpu::MapMode::Read, move |result| {
                reply(
                    result
                        .map_err(|error| error.to_string())
                        .and_then(|_| self.pixels()),
                );
            });
    }
}

struct CaptureFile {
    path: std::path::PathBuf,
    frame: u32,
    last: Option<Arc<AtomicBool>>,
    gpu: Option<GpuPassTimings>,
}

impl FrameCapture {
    fn file_due(&self, gpu: Option<GpuPassTimings>) -> Option<CaptureFile> {
        let base = self.path.clone()?;
        let frame = self.frame.get();
        let mut schedule = self.schedule.borrow_mut();
        schedule.pop();
        let path = if self.numbered {
            let part = |part: Option<&std::ffi::OsStr>| {
                part.unwrap_or_default().to_string_lossy().into_owned()
            };
            let stem = part(base.file_stem());
            base.with_file_name(match base.extension() {
                Some(extension) => format!("{stem}.{frame:05}.{}", part(Some(extension))),
                None => format!("{stem}.{frame:05}"),
            })
        } else {
            base
        };
        Some(CaptureFile {
            path,
            frame,
            last: schedule.is_empty().then(|| Arc::clone(&self.complete)),
            gpu,
        })
    }
}

impl CaptureFile {
    fn save(self, width: u32, height: u32, pixels: Vec<u8>) {
        let (path, frame) = (self.path.display(), self.frame);
        let Some(image) = image::RgbaImage::from_raw(width, height, pixels) else {
            return;
        };
        match write_picture(&self.path, &image) {
            Err(error) => tracing::error!("Failed to save frame capture {path}: {error}"),
            Ok(()) => {
                tracing::info!("Saved frame capture {path} at frame {frame}");
                if let Some(gpu) = self.gpu {
                    let passes = gpu
                        .costliest()
                        .iter()
                        .map(|(pass, ms)| format!("{pass} {ms:.3}"))
                        .collect::<Vec<_>>()
                        .join(", ");
                    tracing::info!("GPU {:.3} ms at capture: {passes}", gpu.total_ms());
                }
            }
        }
        if let Some(complete) = self.last {
            tracing::info!("Captured the last scheduled frame ({frame}): the run ends here");
            complete.store(true, Ordering::Release);
        }
    }
}

fn write_picture(path: &std::path::Path, image: &image::RgbaImage) -> Result<()> {
    let mut bytes = std::io::Cursor::new(Vec::new());
    image.write_to(&mut bytes, image::ImageFormat::from_path(path)?)?;
    if let Some(folder) = path.parent() {
        asterune_platform::fs::create_dir_all(folder)?;
    }
    asterune_platform::fs::write(path, bytes.into_inner())?;
    Ok(())
}

enum AcquiredTarget {
    Surface(wgpu::SurfaceTexture),
    Offscreen(wgpu::Texture),
}

impl AcquiredTarget {
    fn texture(&self) -> &wgpu::Texture {
        match self {
            Self::Surface(frame) => &frame.texture,
            Self::Offscreen(texture) => texture,
        }
    }

    fn present(self, queue: &wgpu::Queue) {
        if let Self::Surface(frame) = self {
            queue.present(frame);
        }
    }

    fn is_offscreen(&self) -> bool {
        matches!(self, Self::Offscreen(_))
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum AcquireRecovery {
    Reconfigure,
    Skip,
    Fatal,
}

fn acquire_recovery(error: &wgpu::CurrentSurfaceTexture) -> AcquireRecovery {
    match error {
        wgpu::CurrentSurfaceTexture::Lost | wgpu::CurrentSurfaceTexture::Outdated => {
            AcquireRecovery::Reconfigure
        }
        wgpu::CurrentSurfaceTexture::Timeout | wgpu::CurrentSurfaceTexture::Occluded => {
            AcquireRecovery::Skip
        }
        wgpu::CurrentSurfaceTexture::Validation => AcquireRecovery::Fatal,
        wgpu::CurrentSurfaceTexture::Success(_) | wgpu::CurrentSurfaceTexture::Suboptimal(_) => {
            unreachable!("acquired frames do not need recovery")
        }
    }
}

fn mesh_transmits(rows: &MaterialRows, mesh: &GpuMesh, realistic: bool) -> bool {
    if !realistic {
        return false;
    }
    let row = rows.row(mesh.material_word());
    row.transmissive() && (row.is_variant() || mesh.base_color[3] < 0.999)
}

pub(crate) fn sort_back_to_front(meshes: &mut [&GpuMesh], camera: glam::Vec3) {
    meshes.sort_unstable_by(|a, b| {
        b.center
            .get()
            .distance_squared(camera)
            .total_cmp(&a.center.get().distance_squared(camera))
    });
}

#[inline]
fn in_view(mesh: &GpuMesh, frustum: &Frustum, camera: glam::Vec3, draw_distance: f32) -> bool {
    let bounds = mesh.bounds();
    let max_d = draw_distance + bounds.radius;
    bounds.center.distance_squared(camera) <= max_d * max_d && frustum.intersects(bounds)
}

fn cull<'a>(
    meshes: impl Iterator<Item = &'a GpuMesh>,
    part_bundle: Option<&WorldRenderBundle>,
    camera: glam::Vec3,
    view_projection: glam::Mat4,
    draw_distance: f32,
    rows: &MaterialRows,
    check_transmits: bool,
    culling_mask: u32,
    keep_still: bool,
) -> FrameDraws<'a> {
    let (lower, _) = meshes.size_hint();
    let mut opaque = Vec::with_capacity(lower.min(512));
    let mut opaque_casters = Vec::with_capacity(lower.min(512));
    let mut transparent = Vec::with_capacity(64);
    let mut viewmodel_opaque = Vec::new();
    let mut viewmodel_transparent = Vec::new();
    let mut all_opaque = Vec::with_capacity(lower);
    let mut still = Vec::with_capacity(if keep_still { lower } else { 0 });
    let mut fading = Vec::new();
    #[cfg(feature = "render-water")]
    let mut water = Vec::new();
    let mut transmissive = Vec::new();
    #[cfg(feature = "render-shadows")]
    let mut shadow_casters = Vec::with_capacity(lower);
    let frustum = Frustum::from_view_projection(view_projection);
    for mesh in meshes {
        if mesh.is_hidden() || mesh.visibility_mask() & culling_mask == 0 {
            #[cfg(feature = "render-shadows")]
            if (mesh.shadow_only.get() || !mesh.is_hidden()) && mesh.casts_shadow() {
                shadow_casters.push(mesh);
            }
            continue;
        }
        #[cfg(feature = "render-shadows")]
        if mesh.casts_shadow() {
            shadow_casters.push(mesh);
        }
        if mesh.render_layer() == RENDER_LAYER_VIEWMODEL {
            if mesh.base_color[3] >= 0.999 {
                viewmodel_opaque.push(mesh);
            } else {
                viewmodel_transparent.push(mesh);
            }
            continue;
        }
        let is_water = mesh.is_water();
        let is_decal = mesh.is_decal();
        let transmissive_mesh =
            check_transmits && !is_water && !is_decal && mesh_transmits(rows, mesh, true);
        let solid_alpha = mesh.base_color[3] >= 0.999;
        if solid_alpha && !is_water && !is_decal && !transmissive_mesh && !mesh.alpha_blended() {
            if !mesh.alpha_masked() {
                all_opaque.push(mesh);
            }
            if keep_still && mesh.lod_fade() == 0.0 && still_meshes::holds(mesh) {
                still.push(mesh);
                continue;
            }
        }
        if !in_view(mesh, &frustum, camera, draw_distance) {
            continue;
        }
        if is_water {
            #[cfg(feature = "render-water")]
            water.push(mesh);
        } else if transmissive_mesh {
            if mesh.base_color[3] > 0.001 {
                transmissive.push(mesh);
            }
        } else if is_decal || mesh.alpha_blended() {
            transparent.push(mesh);
        } else if solid_alpha && mesh.lod_fade() != 0.0 {
            fading.push(mesh);
        } else if solid_alpha {
            if mesh.casts_shadow() {
                opaque_casters.push(mesh);
            } else {
                opaque.push(mesh);
            }
        } else if mesh.base_color[3] > 0.001 {
            transparent.push(mesh);
        }
    }
    opaque.extend(opaque_casters);
    sort_back_to_front(&mut transparent, camera);
    sort_back_to_front(&mut viewmodel_transparent, camera);
    sort_back_to_front(&mut transmissive, camera);
    FrameDraws {
        opaque,
        still,
        fading,
        all_opaque,
        transparent,
        transmissive,
        #[cfg(feature = "render-water")]
        water,
        #[cfg(feature = "render-water")]
        sheets: Default::default(),
        viewmodel_opaque,
        viewmodel_transparent,
        #[cfg(feature = "render-shadows")]
        shadow_casters,
        static_cells: part_bundle
            .map(|bundle| bundle.visible_cells(&frustum, camera, draw_distance))
            .unwrap_or_default(),
    }
}

impl Gfx {
    fn acquire(&mut self, timings: &mut RenderTimings) -> Result<Option<AcquiredTarget>> {
        let surface = match &self.target {
            RenderTarget::Surface(surface) => surface,
            RenderTarget::Offscreen(texture) => {
                return Ok(Some(AcquiredTarget::Offscreen(texture.clone())));
            }
            RenderTarget::Detached => {
                self.render_timings.set(*timings);
                return Ok(None);
            }
        };
        self.finish_presenting();
        let frame = match surface.get_current_texture() {
            wgpu::CurrentSurfaceTexture::Success(frame)
            | wgpu::CurrentSurfaceTexture::Suboptimal(frame) => frame,
            error => match acquire_recovery(&error) {
                AcquireRecovery::Reconfigure => {
                    crate::render::gfx::device::configure_surface(
                        surface,
                        &self.device,
                        &self.config,
                    );
                    match surface.get_current_texture() {
                        wgpu::CurrentSurfaceTexture::Success(frame)
                        | wgpu::CurrentSurfaceTexture::Suboptimal(frame) => frame,
                        wgpu::CurrentSurfaceTexture::Timeout
                        | wgpu::CurrentSurfaceTexture::Occluded => {
                            self.surface_frames_skipped
                                .set(self.surface_frames_skipped.get() + 1);
                            self.render_timings.set(*timings);
                            return Ok(None);
                        }
                        status => anyhow::bail!("failed to reacquire surface frame: {status:?}"),
                    }
                }
                AcquireRecovery::Skip => {
                    let skipped = self.surface_frames_skipped.get() + 1;
                    self.surface_frames_skipped.set(skipped);
                    if skipped.is_power_of_two() {
                        tracing::warn!(
                            "{error:?}; skipped {skipped} frame(s) waiting for the surface"
                        );
                    }
                    self.render_timings.set(*timings);
                    return Ok(None);
                }
                AcquireRecovery::Fatal => {
                    anyhow::bail!("failed to acquire surface frame: {error:?}");
                }
            },
        };
        Ok(Some(AcquiredTarget::Surface(frame)))
    }

    fn can_cull_still_meshes(&self) -> bool {
        !self.secondary_view.get()
            && self.gpu_cull.is_some()
            && self.opaque_multi.borrow().enabled
            && self.device.features().contains(StillCull::FEATURES)
            && self.can_cull_by_depth()
            && self.still_meshes.borrow().may_hold(self.frame_serial.get())
            && {
                let plan = self.plan.borrow();
                [Pass::Cull, Pass::Prepass, Pass::Opaque]
                    .into_iter()
                    .all(|pass| plan.contains(&PlanStep::Builtin(pass)))
            }
    }

    fn transparent_pipeline_for(&self, blend: effects::BlendMode) -> &wgpu::RenderPipeline {
        match blend {
            effects::BlendMode::Alpha => &self.pipelines.transparent,
            effects::BlendMode::Multiply => &self.pipelines.multiply,
            effects::BlendMode::Additive => &self.pipelines.additive,
            effects::BlendMode::PremultipliedAlpha => &self.pipelines.premultiplied_alpha,
        }
    }

    pub(crate) fn draw_transparent_meshes<'a>(
        &'a self,
        pass: &mut wgpu::RenderPass<'a>,
        meshes: &[&'a GpuMesh],
    ) {
        if meshes.is_empty() {
            return;
        }
        let frame_key = self.world_variants.frame_key().without_screen_gi();
        let rows = self.material_rows.borrow();
        let mut last_wanted = None;
        let mut bound = None;
        for mesh in meshes {
            let blend = mesh.blend();
            let wanted = if blend == effects::BlendMode::Alpha {
                Some(frame_key.for_draw(mesh.draw_needs().off(&rows)))
            } else {
                None
            };
            if last_wanted != Some((blend, wanted)) {
                last_wanted = Some((blend, wanted));
                let resolved = if blend == effects::BlendMode::Alpha {
                    self.world_variants
                        .resolve_key(frame_key, &mesh.draw_needs(), &rows)
                } else {
                    None
                };
                let chosen = (blend, resolved);
                if bound != Some(chosen) {
                    let pipeline = resolved.and_then(|k| {
                        self.world_variants
                            .pipeline_for(k, |p| p.transparent.clone())
                    });
                    match &pipeline {
                        Some(p) => pass.set_pipeline(p),
                        None => pass.set_pipeline(self.transparent_pipeline_for(blend)),
                    }
                    bound = Some(chosen);
                }
            }
            mesh.draw_whole(pass);
        }
    }

    fn copy_view_picture(
        &self,
        frame: &mut FrameContext<'_>,
    ) -> Option<(FrameReadback, screenshots::ScreenshotReply)> {
        let [x, y, width, height] = self
            .world_viewport
            .get()
            .filter(|_| !self.secondary_view.get())?;
        let reply = screenshots::take_view()?;
        let source = self.under_interface(frame);
        if !source.usage().contains(wgpu::TextureUsages::COPY_SRC) {
            reply(Err("this device's screen cannot be read back".to_owned()));
            return None;
        }
        let inside = |from: f32, length: f32, whole: u32| {
            let start = (from.ceil().max(0.0) as u32).min(whole);
            (start, ((from + length).floor().max(0.0) as u32).min(whole))
        };
        let (left, right) = inside(x, width, source.width());
        let (top, bottom) = inside(y, height, source.height());
        if right <= left || bottom <= top {
            reply(Err("the 3D view is out of sight".to_owned()));
            return None;
        }
        let rect = [left, top, right - left, bottom - top];
        let picture = FrameReadback::copy(&self.device, &mut frame.encoder, &source, rect);
        Some((picture, reply))
    }

    pub(crate) fn apply_world_viewport(&self, pass: &mut wgpu::RenderPass<'_>) {
        if self.world_viewport.get().is_none() && self.render_scale.get() >= 0.999 {
            return;
        }
        let [x, y, width, height] = self.world_rect();
        let frame = (self.config.width as f32, self.config.height as f32);
        let x = x.clamp(0.0, frame.0);
        let y = y.clamp(0.0, frame.1);
        let width = width.min(frame.0 - x);
        let height = height.min(frame.1 - y);
        if width < 1.0 || height < 1.0 {
            return;
        }
        pass.set_viewport(x, y, width, height, 0.0, 1.0);
    }

    #[cfg(test)]
    pub fn render<'a>(
        &mut self,
        meshes: impl Iterator<Item = &'a GpuMesh>,
        part_bundle: Option<&'a WorldRenderBundle>,
        particles: &'a ParticleBatcher,
        gui_render_data: &'a GuiRenderData,
        camera: glam::Vec3,
        view_projection: glam::Mat4,
        post_settings: effects::PostProcess,
        underwater: Option<[f32; 3]>,
    ) -> Result<Option<Vec<u8>>> {
        self.render_with_terrain(
            meshes,
            part_bundle,
            None,
            particles,
            gui_render_data,
            camera,
            view_projection,
            post_settings,
            underwater,
        )
    }

    pub fn render_with_terrain<'a>(
        &mut self,
        meshes: impl Iterator<Item = &'a GpuMesh>,
        part_bundle: Option<&'a WorldRenderBundle>,
        terrain: Option<&'a TerrainScene>,
        particles: &'a ParticleBatcher,
        gui_render_data: &'a GuiRenderData,
        camera: glam::Vec3,
        view_projection: glam::Mat4,
        post_settings: effects::PostProcess,
        underwater: Option<[f32; 3]>,
    ) -> Result<Option<Vec<u8>>> {
        self.render_with_terrain_and_overlay(
            meshes,
            part_bundle,
            terrain,
            particles,
            gui_render_data,
            camera,
            view_projection,
            post_settings,
            underwater,
            |_, _, _| {},
        )
    }

    pub fn wait_for_gpu(&self) {
        if let Some(submitter) = &self.submitter {
            submitter.wait_for_retirement();
        }
    }

    pub(crate) fn finish_presenting(&self) {
        self.finish_gpu_work();
        if let Some(submitter) = &self.submitter {
            submitter.wait_for_present();
        }
    }

    pub fn finish_gpu_work(&self) {
        if let Some(submitter) = &self.submitter {
            submitter.wait();
        }
        if self.timer_owed.replace(false) {
            if let Some(timer) = &self.gpu_timer {
                timer.after_submit();
            }
            if let Some(scopes) = &self.gpu_scopes {
                scopes.after_submit();
            }
            #[cfg(feature = "render-shadows")]
            if let Some(cull) = &self.gpu_cull {
                cull.sight.after_submit();
            }
            #[cfg(feature = "particles")]
            if let Some(particles) = &self.gpu_particles {
                particles.after_submit();
            }
        }
    }

    #[cfg(all(feature = "xr", not(target_os = "android")))]
    pub fn set_threaded_submit(&self, enabled: bool) {
        if !enabled {
            self.finish_gpu_work();
        }
        self.threaded_submit.set(enabled);
    }

    pub fn render_with_terrain_and_overlay<'a>(
        &mut self,
        meshes: impl Iterator<Item = &'a GpuMesh>,
        part_bundle: Option<&'a WorldRenderBundle>,
        terrain: Option<&'a TerrainScene>,
        particles: &'a ParticleBatcher,
        gui_render_data: &'a GuiRenderData,
        camera: glam::Vec3,
        view_projection: glam::Mat4,
        post_settings: effects::PostProcess,
        underwater: Option<[f32; 3]>,
        overlay: impl FnOnce(&Gfx, &mut wgpu::CommandEncoder, &wgpu::Texture),
    ) -> Result<Option<Vec<u8>>> {
        self.finish_gpu_work();
        self.frame_serial
            .set(self.frame_serial.get().wrapping_add(1));
        let held = self.world_held();
        if !held {
            self.picture_entity_meshes();
        }
        let meshes = meshes.take(if held { 0 } else { usize::MAX });
        let terrain = terrain.filter(|_| !held);
        let part_bundle = part_bundle.filter(|_| !held);
        let part_bundle = part_bundle.filter(|_| self.culling_mask.get() & 1 != 0);
        if !self.secondary_view.get() {
            if let Some(scene) = terrain {
                self.upload_terrain_look(scene);
            }
            self.check_device()?;
            self.take_reflection_probes();
        }
        let quality = settings::current().profile();
        let draw_distance = self.draw_distance();
        let mut timings = RenderTimings::default();
        let mut clock = asterune_platform::time::Instant::now();
        let lap = |clock: &mut asterune_platform::time::Instant| {
            let now = asterune_platform::time::Instant::now();
            let elapsed = (now - *clock).as_secs_f64() * 1_000.0;
            *clock = now;
            elapsed
        };
        let mut draws = {
            let rows = self.material_rows.borrow();
            let realistic = self.frame_camera.get().lighting_params[0] > 0.5;
            let check_transmits =
                realistic && self.world_variants.scene.get().materials.transmission;
            cull(
                meshes,
                part_bundle,
                camera,
                view_projection,
                draw_distance,
                &rows,
                check_transmits,
                self.culling_mask.get(),
                !held && self.can_cull_still_meshes(),
            )
        };
        self.make_wanted_targets(
            quality.transmission_taps > 0 && self.world_variants.scene.get().materials.transmission,
        );
        #[cfg(feature = "render-water")]
        if !held {
            draws.sheets = self.water.see(
                &self.device,
                &self.queue,
                camera,
                &Frustum::from_view_projection(view_projection),
            );
        }
        if !self.secondary_view.get() {
            self.take_light_probe_volumes();
            self.take_lightmaps();
            self.bake_step(&draws.all_opaque, part_bundle, terrain);
        }
        timings.static_instances =
            part_bundle.map_or(0, |bundle| bundle.visible_instances(&draws.static_cells));
        self.geometry_arena.borrow_mut().collect();
        let still_culled = draws.still.len() >= still_meshes::LEAST_MESHES
            && self.still_meshes.borrow_mut().sync(
                self,
                &draws.still,
                &self.material_rows.borrow(),
            );
        if !still_culled && !held {
            if !self.secondary_view.get() {
                self.still_meshes.borrow_mut().clear();
            }
            let frustum = Frustum::from_view_projection(view_projection);
            draws.opaque.extend(
                draws
                    .still
                    .drain(..)
                    .filter(|mesh| in_view(mesh, &frustum, camera, draw_distance)),
            );
        }
        // A mesh that moved last frame stops reporting that motion. Before
        // the opaque ones are batched: an instance takes its previous model
        // from what its mesh uploaded, and a batched mesh leaves the list, so
        // one moved once (a Drop to Floor in Studio, a part a script placed)
        // went on reporting the move every frame, and temporal anti-aliasing
        // reprojected its history from where it had been into a blur.
        for mesh in draws
            .opaque
            .iter()
            .chain(&draws.viewmodel_opaque)
            .chain(&draws.transmissive)
        {
            mesh.settle(self);
        }
        #[cfg(feature = "render-reflections")]
        if let Some(ray_tracing) = &self.ray_tracing {
            ray_tracing.collect();
        }
        if !held {
            if !still_culled {
                self.opaque_multi.borrow_mut().prepare(
                    self,
                    &mut draws.opaque,
                    Some(&self.material_rows.borrow()),
                );
            }
            self.dynamic_opaque.prepare(
                &self.device,
                &self.queue,
                &mut draws.opaque,
                Some(&self.material_rows.borrow()),
                crate::render::geometry::drawn_as::DrawnAs::Seen,
            );
        }
        timings.cull_ms = lap(&mut clock);
        let Some(target) = self.acquire(&mut timings)? else {
            self.flush_light_grid();
            return Ok(None);
        };
        timings.acquire_ms = lap(&mut clock);

        let _timed = self
            .gpu_scopes
            .as_ref()
            .map(|scopes| scopes.begin_frame(!self.secondary_view.get()));
        crate::render::gfx::paced::begin_frame(self.frame_seconds.get());
        let frame_encoder = wgpu::CommandEncoderDescriptor {
            label: Some("frame_encoder"),
        };
        let mut encoder = self.device.create_command_encoder(&frame_encoder);
        let mut encoders = Vec::new();
        self.copy_light_grid(&mut encoder);
        self.pending_skinning.encode(&mut encoder);
        let background_clear = match underwater {
            Some([r, g, b]) => wgpu::Color {
                r: f64::from(r),
                g: f64::from(g),
                b: f64::from(b),
                a: 1.0,
            },
            None => {
                let [r, g, b, a] = self.world_clear.get();
                wgpu::Color {
                    r: f64::from(r),
                    g: f64::from(g),
                    b: f64::from(b),
                    a: f64::from(a),
                }
            }
        };
        let static_present = part_bundle.is_some();
        let static_left = self.static_bundle_present.replace(static_present) && !static_present;
        #[cfg(feature = "render-shadows")]
        let refresh_local_shadows = self.local_shadows_dirty.replace(false) || static_left;
        #[cfg(feature = "render-shadows")]
        if refresh_local_shadows {
            self.point_shadows.invalidate();
            self.projected_shadows.invalidate();
        }
        #[cfg(not(feature = "render-shadows"))]
        let _ = static_left;
        #[cfg(feature = "render-water")]
        {
            let sun =
                glam::Vec3::from_slice(&self.frame_camera.get().sun_dir[..3]).normalize_or_zero();
            let water_seen = draws.has_water() || underwater.is_some();
            if water_seen {
                self.water.ocean.pending.set(true);
            }
            if water_seen && sun.y > 0.05 && quality.water_detail >= 2 {
                let [x, z] = self.water.flow.get();
                self.caustics.pending.set(Some((
                    camera,
                    sun,
                    self.water.elapsed.get(),
                    [x, z, WATER_FLOW_CYCLE],
                )));
            }
        }
        let settings = settings::current();
        let frame_texture = target.texture().clone();
        let mut frame = FrameContext {
            encoder,
            quality,
            draw_distance,
            camera,
            view_projection,
            draws,
            part_bundle,
            terrain,
            particles,
            gui: gui_render_data,
            post: post_settings,
            underwater,
            background_clear,
            #[cfg(feature = "render-shadows")]
            refresh_local_shadows,
            #[cfg(feature = "render-shadows")]
            casters: None,
            temporal: self.temporal.enabled(),
            smaa: self.temporal.smaa_mode(),
            upscaled: false,
            gpu_culled: false,
            still_culled,
            frame_view: frame_texture.create_view(&wgpu::TextureViewDescriptor {
                label: Some("frame_view"),
                format: Some(self.config.format),
                ..Default::default()
            }),
            frame_texture,
            lens_output: self.targets.hdr_view.clone(),
            direct_tonemap: false,
            display: DisplayChain {
                edge_smoothing: settings.anti_aliasing() == AntiAliasing::Fxaa,
                place_effects: post_settings != effects::PostProcess::default(),
                custom_effects: self
                    .custom_effects
                    .borrow()
                    .as_ref()
                    .map_or(0, |effects| effects.count()),
                writers: 0,
                filter: [
                    settings.color_mode.as_index(),
                    f32::from(u8::from(settings.high_contrast)),
                ],
                current: PostSource::A,
            },
            scene_uvs: Vec::new(),
            world_tail: Default::default(),
        };
        let plan = self.plan.borrow().clone();
        {
            let graph = self.graph.borrow();
            let display = &mut frame.display;
            display.writers = plan
                .iter()
                .map(|step| match *step {
                    PlanStep::Builtin(Pass::Tonemap) => 1,
                    PlanStep::Builtin(Pass::EdgeSmoothing) => usize::from(display.edge_smoothing),
                    PlanStep::Builtin(Pass::PlaceEffects) => usize::from(display.place_effects),
                    PlanStep::Builtin(Pass::CustomEffects) => display.custom_effects,
                    PlanStep::Game { step, .. } => usize::from(
                        graph
                            .contract(step)
                            .writes
                            .contains(&crate::render::graph::Resource::Display),
                    ),
                    PlanStep::Builtin(_) => 0,
                })
                .sum();
            if !display.edge_smoothing || !plan.contains(&PlanStep::Builtin(Pass::EdgeSmoothing)) {
                display.edge_smoothing = false;
            }
            if !plan.contains(&PlanStep::Builtin(Pass::PlaceEffects)) {
                display.place_effects = false;
            }
            if !plan.contains(&PlanStep::Builtin(Pass::CustomEffects)) {
                display.custom_effects = 0;
            }
            if !graph.runs_builtin("opaque") {
                frame.temporal = false;
                frame.smaa = frame.smaa.map(|_| false);
            }
        }
        self.graph.borrow_mut().prepare(
            &self.device,
            &self.queue,
            self.post.size(),
            self.frame_seconds.get(),
        );
        if let Some(timer) = &self.gpu_timer {
            timer.begin_frame(
                &self.device,
                usize::from(self.secondary_view.get()),
                self.submitter.is_none() || !self.threaded_submit.get(),
            );
        }
        self.draw_hidden_area(&mut frame.encoder);
        if self.keep_scene_first.replace(false) {
            self.encode_keep_main_scene(&mut frame.encoder);
        }
        let interface_only = self.interface_only.get() && !self.secondary_view.get();
        if interface_only || held {
            frame.temporal = false;
            frame.smaa = None;
        }
        let animated = frame.draws.has_water()
            || self
                .entity_meshes
                .as_ref()
                .is_some_and(|meshes| !meshes.is_empty())
            || self.weather.get()[2] > 0.0
            || self.snow.get() > 0.0;
        let split_encoders = !interface_only
            && !held
            && (frame.draws.opaque.len()
                + frame.draws.transparent.len()
                + frame.draws.transmissive.len()
                + frame.draws.shadow_caster_count())
                >= 128;
        let has_gui_work = frame.gui.has_text_runs() || frame.gui.quads.len() >= 64;
        let mut view_picture = None;
        for step in plan {
            let pass = match step {
                PlanStep::Builtin(pass) => pass,
                PlanStep::Game { .. } if interface_only => continue,
                PlanStep::Game { pass, step } => {
                    self.run_graph_pass(pass, step, &mut frame);
                    lap(&mut clock);
                    continue;
                }
            };
            if interface_only || held {
                match pass {
                    Pass::Interface if held => self.restore_world_picture(&mut frame),
                    Pass::Interface => self.clear_under_interface(&mut frame),
                    Pass::SceneFrames | Pass::AccessibilityFilter => {}
                    _ => continue,
                }
            } else if pass == Pass::Interface {
                self.hold_world_picture(&mut frame);
            }
            if pass == Pass::Interface && !interface_only {
                view_picture = self.copy_view_picture(&mut frame);
            }
            let split_here = if split_encoders {
                pass.starts_encoder()
            } else {
                !interface_only
                    && !held
                    && !cfg!(target_os = "macos")
                    && (pass == Pass::TemporalResolve || (has_gui_work && pass == Pass::Interface))
            };
            if split_here {
                let next = self.device.create_command_encoder(&frame_encoder);
                encoders.push(crate::render::frame::submitter::start_finishing(
                    std::mem::replace(&mut frame.encoder, next),
                ));
            }
            if cfg!(debug_assertions) {
                frame.encoder.push_debug_group(pass.label());
            }
            if let Some(timer) = &self.gpu_timer {
                timer.stamp(&mut frame.encoder, pass, false);
            }
            crate::render::gfx::gpu_scopes::set_stage(Some(pass));
            self.run_pass(pass, &mut frame)?;
            crate::render::gfx::gpu_scopes::set_stage(None);
            if let Some(timer) = &self.gpu_timer {
                timer.stamp(&mut frame.encoder, pass, true);
            }
            if cfg!(debug_assertions) {
                frame.encoder.pop_debug_group();
            }
            timings.pass_cpu_ms[pass.index()] = lap(&mut clock);
        }
        overlay(self, &mut frame.encoder, &frame.frame_texture);
        self.draw_window_edge(&mut frame.encoder, &frame.frame_texture);
        timings.gather_pass_buckets();
        timings.gpu = self.gpu_pass_timings();
        let resolved_temporally = frame.reprojects();
        let mut encoder = frame.encoder;
        if let Some(timer) = &self.gpu_timer {
            timer.resolve(&mut encoder);
        }
        if let Some(scopes) = &self.gpu_scopes {
            scopes.resolve(&mut encoder);
        }
        let offscreen = target.is_offscreen() && self.offscreen_readback.get();
        let capture_file = self.capture.path.is_some()
            && !self.capture.schedule.borrow().is_empty()
            && self.config.usage.contains(wgpu::TextureUsages::COPY_SRC);
        let mut reply = if target.is_offscreen() {
            None
        } else {
            screenshots::take()
        };
        if !self.config.usage.contains(wgpu::TextureUsages::COPY_SRC)
            && let Some(reply) = reply.take()
        {
            reply(Err("this device's screen cannot be read back".to_owned()));
        }
        let screenshot = reply.is_some();
        let capture = if (offscreen || capture_file || screenshot)
            && self.config.usage.contains(wgpu::TextureUsages::COPY_SRC)
        {
            let due = {
                let schedule = self.capture.schedule.borrow();
                schedule.last().copied()
            };
            if !offscreen
                && !screenshot
                && due.is_some_and(|frame| self.capture.frame.get() + 1 < frame)
            {
                self.capture.frame.set(self.capture.frame.get() + 1);
                None
            } else {
                self.capture.frame.set(self.capture.frame.get() + 1);
                Some(FrameReadback::copy(
                    &self.device,
                    &mut encoder,
                    target.texture(),
                    [0, 0, self.config.width, self.config.height],
                ))
            }
        } else {
            None
        };
        let streamed = if target.is_offscreen() && self.streaming_frames() {
            self.stream_copy(&mut encoder, target.texture())
        } else {
            None
        };
        self.flush_model_updates();
        encoders.push(crate::render::frame::submitter::start_finishing(encoder));
        let mut target = Some(target);
        let handed_over = if capture.is_none()
            && view_picture.is_none()
            && (!self.secondary_view.get() || self.drawing_world_view.get())
            && self.threaded_submit.get()
            && let Some(submitter) = &self.submitter
            && let Some(target) = target.take()
        {
            let queue = self.queue.unguarded().clone();
            let device = self.device.clone();
            submitter.run(move || {
                let index = queue.submit(crate::render::frame::submitter::finish(encoders));
                let oldest = crate::render::frame::submitter::submitted_threaded(index);
                if let Some(streamed) = streamed {
                    crate::render::frame_stream::submitted(streamed);
                }
                let present = move || target.present(&queue);
                let retire = move || crate::render::frame::submitter::retire(&device, oldest);
                (present, retire)
            });
            true
        } else {
            let index = self
                .queue
                .submit(crate::render::frame::submitter::finish(encoders));
            let oldest = crate::render::frame::submitter::submitted(index);
            if let Some(streamed) = streamed {
                crate::render::frame_stream::submitted(streamed);
            }
            crate::render::frame::submitter::retire(&self.device, oldest);
            false
        };
        self.submitted_model_updates();
        if !held {
            self.temporal.commit(resolved_temporally);
            self.screen_space.history_valid.set(!interface_only);
        }
        self.held_world_frame_done(held, animated);
        if handed_over {
            self.timer_owed.set(true);
        } else {
            if let Some(timer) = &self.gpu_timer {
                timer.after_submit();
            }
            if let Some(scopes) = &self.gpu_scopes {
                scopes.after_submit();
            }
            #[cfg(feature = "render-shadows")]
            if let Some(cull) = &self.gpu_cull {
                cull.sight.after_submit();
            }
            #[cfg(feature = "particles")]
            if let Some(particles) = &self.gpu_particles {
                particles.after_submit();
            }
        }
        if let Some((picture, reply)) = view_picture {
            picture.screenshot(reply);
        }
        let mut rendered_pixels = None;
        if let Some(capture) = capture {
            let file = if capture_file {
                self.capture.file_due(self.gpu_pass_timings())
            } else {
                None
            };
            if !offscreen && (file.is_none() || !asterune_platform::HAS_THREADS) {
                capture.screenshot(move |pixels| {
                    if let (Some(file), Ok((width, height, pixels))) = (file, &pixels) {
                        file.save(*width, *height, pixels.clone());
                    }
                    if let Some(reply) = reply {
                        reply(pixels);
                    }
                });
            } else {
                let slice = capture.buffer.slice(..);
                let (sender, receiver) = std::sync::mpsc::channel();
                slice.map_async(wgpu::MapMode::Read, move |result| {
                    let _ = sender.send(result);
                });
                self.device.poll(wgpu::PollType::wait_indefinitely())?;
                receiver.recv()??;
                let (width, height, pixels) = capture.pixels().map_err(anyhow::Error::msg)?;
                if offscreen {
                    rendered_pixels = Some(pixels.clone());
                }
                if let Some(reply) = reply {
                    reply(Ok((width, height, pixels.clone())));
                }
                if let Some(file) = file {
                    file.save(width, height, pixels);
                }
            }
        }
        if let Some(target) = target {
            target.present(&self.queue);
        }
        timings.submit_ms = lap(&mut clock);
        self.render_timings.set(timings);
        Ok(rendered_pixels)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn screenshot_preserves_frame_and_unpads_bgra() {
        let _lease = crate::render::gpu_lease::GpuLease::acquire();
        let instance = wgpu::Instance::new(wgpu::InstanceDescriptor::new_without_display_handle());
        let Ok(adapter) = pollster::block_on(instance.request_adapter(&Default::default())) else {
            return;
        };
        let (device, queue) =
            pollster::block_on(adapter.request_device(&Default::default())).unwrap();
        let buffer = buffers::readback(&device, "test_screenshot", 512);
        queue.write_buffer(&buffer, 0, &[1, 2, 3, 4]);
        queue.write_buffer(&buffer, 256, &[5, 6, 7, 8]);
        queue.submit([]);
        let (send, recv) = std::sync::mpsc::channel();
        screenshots::request_screenshot(move |result| send.send(result).unwrap());
        let frame = FrameReadback {
            buffer,
            width: 1,
            height: 2,
            padded: 256,
            format: wgpu::TextureFormat::Bgra8UnormSrgb,
        };
        frame.screenshot(screenshots::take().unwrap());
        let (later, next) = std::sync::mpsc::channel();
        screenshots::request_screenshot(move |result| later.send(result).unwrap());
        device.poll(wgpu::PollType::wait_indefinitely()).unwrap();
        assert_eq!(
            recv.try_recv().unwrap().unwrap(),
            (1, 2, vec![3, 2, 1, 4, 7, 6, 5, 8])
        );
        assert!(next.try_recv().is_err());
        screenshots::take().unwrap()(Err("cancelled".into()));
        assert_eq!(next.try_recv().unwrap().unwrap_err(), "cancelled");
    }

    #[test]
    fn surface_error_recovery() {
        assert_eq!(
            acquire_recovery(&wgpu::CurrentSurfaceTexture::Timeout),
            AcquireRecovery::Skip
        );
        assert_eq!(
            acquire_recovery(&wgpu::CurrentSurfaceTexture::Lost),
            AcquireRecovery::Reconfigure
        );
        assert_eq!(
            acquire_recovery(&wgpu::CurrentSurfaceTexture::Outdated),
            AcquireRecovery::Reconfigure
        );
        assert_eq!(
            acquire_recovery(&wgpu::CurrentSurfaceTexture::Validation),
            AcquireRecovery::Fatal
        );
        assert_eq!(
            acquire_recovery(&wgpu::CurrentSurfaceTexture::Occluded),
            AcquireRecovery::Skip
        );
    }
}
