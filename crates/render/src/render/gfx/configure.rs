use glam::{Mat4, Vec3};

#[cfg(feature = "render-water")]
#[cfg(feature = "render-water")]
use crate::render::constants::CAMERA_NEAR;
use crate::render::constants::SHADOW_CASCADES;
use crate::render::effects;
use crate::render::frame::targets::create_frame_targets;
use crate::render::gfx::assemble::{
    create_camera_bind_groups, create_material_sampler, create_mesh_sampler, create_sky_bind_group,
};
use crate::render::gfx::device::{
    configure_surface, create_offscreen_target, frame_latency_for, present_mode_for,
};
use crate::render::gfx::{Gfx, RenderTarget};
use crate::render::lighting::environment_capture::CapturedSky;
use crate::render::lighting::environment_maps;
#[cfg(feature = "render-atmosphere")]
use crate::render::lighting::environment_maps::SkyboxLight;
#[cfg(feature = "render-shadows")]
use crate::render::lighting::shadow::{ShadowQuality, create_shadow_targets, sun_cascades};
use crate::render::materials::material_library::{
    MaterialPacks, build_material_table, create_material_table_buffer, create_pack_texture_views,
};
use crate::render::materials::material_variants::{
    MaterialVariantDescription, SurfaceAppearanceDescription,
};
use crate::render::materials::surface_shaders;
use crate::render::post::color_lut::ColorLut;
use crate::render::post::custom_effects::{CustomEffectSpec, CustomEffects};
use crate::render::post::place_post::DepthOfFieldSettings;
#[cfg(feature = "render-atmosphere")]
use crate::render::post::screen_space::SCREEN_CLOUDS;
use crate::render::post::screen_space::{FRAME_CLUSTERED_LIGHTS, SceneTargets};
use crate::render::post::temporal::TemporalInputs;
use crate::render::post::tonemap::Tonemapper;
use crate::render::sky::atmosphere::{AtmosphereFrame, AtmosphereUniforms, KM_PER_METRE, SKY_KEY};
#[cfg(feature = "render-atmosphere")]
use crate::render::sky::clouds::{CloudFrame, CloudViewFrame};
use crate::render::sky::fog_layer::{self, FogSettings, LayerMode};
#[cfg(feature = "render-atmosphere")]
use crate::render::sky::volumetric_fog::GpuFogVolume;
#[cfg(feature = "render-water")]
use crate::render::terrain::water_look::WATER_FLOW_SHARE;
#[cfg(feature = "render-water")]
use crate::render::terrain::water_look::{WaterSheet, pool_looks};
use crate::render::uniforms::{CameraUniforms, SkyUniforms};
use crate::render::world_variants::FrameFacts;
use crate::settings::QualityProfile;
use crate::{headset, settings};
use asterune_runtime::World;

impl Gfx {
    pub fn clear_scene_shadows(&self) {
        #[cfg(feature = "render-shadows")]
        self.clear_sun_shadow_cache();
    }

    pub fn forget_mesh_textures(&mut self) {
        self.still_meshes.get_mut().clear();
        self.opaque_multi.get_mut().clear();
        self.dynamic_opaque.clear();
        for instances in &mut self.oit_instances {
            instances.get_mut().clear();
        }
        self.opaque_bundles = Default::default();
        self.prepass_bundles = Default::default();
        self.dynamic_gi.forget_meshes();
        self.reflection_probes.forget_meshes();
        #[cfg(feature = "render-shadows")]
        {
            self.clear_sun_shadow_cache();
            let shadows = &mut self.sun_shadows;
            for instances in shadows.instances.get_mut() {
                instances.clear();
            }
            for batch in shadows.multi.get_mut() {
                batch.clear();
            }
        }
        #[cfg(feature = "render-reflections")]
        {
            self.planar_batched.get_mut().clear();
            if let Some(ray_tracing) = &self.ray_tracing {
                ray_tracing.forget_textures();
            }
        }
    }

    #[cfg(feature = "render-shadows")]
    fn clear_sun_shadow_cache(&self) {
        *self.sun_shadows.cache.borrow_mut() = Default::default();
        *self.sun_shadows.cells.borrow_mut() = Default::default();
        self.sun_shadows
            .bundles
            .borrow_mut()
            .iter_mut()
            .for_each(Vec::clear);
    }

    pub fn set_skybox_environment(&mut self, side: u32, faces: &[Vec<u16>], whole: bool) {
        if faces.len() != 6
            || faces
                .iter()
                .any(|face| face.len() != (side * side * 4) as usize)
        {
            tracing::warn!("Environment map faces are not square and equal in size; ignored");
            return;
        }
        self.custom_environment.set(whole);
        #[cfg(feature = "render-atmosphere")]
        self.skybox_light.set(SkyboxLight::of(side, |face, texel| {
            let channel = |at: usize| half::f16::from_bits(faces[face][texel * 4 + at]).to_f32();
            Vec3::new(channel(0), channel(1), channel(2))
        }));
        self.environment_capture.restart();
        let format = wgpu::TextureFormat::Rgba16Float;
        if self.skybox.texture.width() != side || self.skybox.texture.format() != format {
            self.skybox.texture =
                environment_maps::create_skybox_texture_as(&self.device, side, format);
            self.rebuild_sky_bind_group();
        }
        for (face, texels) in faces.iter().enumerate() {
            self.queue.write_texture(
                wgpu::TexelCopyTextureInfo {
                    texture: &self.skybox.texture,
                    mip_level: 0,
                    origin: wgpu::Origin3d {
                        x: 0,
                        y: 0,
                        z: face as u32,
                    },
                    aspect: wgpu::TextureAspect::All,
                },
                bytemuck::cast_slice(texels),
                wgpu::TexelCopyBufferLayout {
                    offset: 0,
                    bytes_per_row: Some(8 * side),
                    rows_per_image: Some(side),
                },
                wgpu::Extent3d {
                    width: side,
                    height: side,
                    depth_or_array_layers: 1,
                },
            );
        }
    }

    pub fn set_skybox(&mut self, faces: Option<&[Vec<u8>; 6]>) {
        self.custom_environment.set(faces.is_some());
        self.environment_capture.restart();
        let Some(faces) = faces else {
            return;
        };
        let side = ((faces[0].len() / 4) as f64).sqrt() as u32;
        if side == 0
            || faces
                .iter()
                .any(|face| face.len() != (side * side * 4) as usize)
        {
            tracing::warn!("Skybox faces are not square and equal in size; ignored");
            return;
        }
        #[cfg(feature = "render-atmosphere")]
        self.skybox_light.set(SkyboxLight::of(side, |face, texel| {
            let channel = |at: usize| f32::from(faces[face][texel * 4 + at]) / 255.0;
            crate::color::srgb_to_linear(Vec3::new(channel(0), channel(1), channel(2)))
        }));
        if self.skybox.texture.width() != side
            || self.skybox.texture.format() != wgpu::TextureFormat::Rgba8UnormSrgb
        {
            self.skybox.texture = environment_maps::create_skybox_texture(&self.device, side);
            self.rebuild_sky_bind_group();
        }
        for (face, pixels) in faces.iter().enumerate() {
            self.queue.write_texture(
                wgpu::TexelCopyTextureInfo {
                    texture: &self.skybox.texture,
                    mip_level: 0,
                    origin: wgpu::Origin3d {
                        x: 0,
                        y: 0,
                        z: face as u32,
                    },
                    aspect: wgpu::TextureAspect::All,
                },
                pixels,
                wgpu::TexelCopyBufferLayout {
                    offset: 0,
                    bytes_per_row: Some(4 * side),
                    rows_per_image: Some(side),
                },
                wgpu::Extent3d {
                    width: side,
                    height: side,
                    depth_or_array_layers: 1,
                },
            );
        }
    }

    pub fn scene_depth_view(&self) -> &wgpu::TextureView {
        &self.targets.depth_view
    }

    pub fn set_secondary_view(&self, secondary: bool) {
        self.secondary_view.set(secondary);
    }

    pub fn set_custom_effects(&self, specs: &[CustomEffectSpec], near: f32) {
        let mut effects = self.custom_effects.borrow_mut();
        if specs.is_empty() && effects.is_none() {
            return;
        }
        effects
            .get_or_insert_with(|| CustomEffects::new(&self.device, self.post.format()))
            .set(&self.device, specs, near);
    }

    pub fn set_culling_mask(&self, mask: u32) {
        self.culling_mask.set(mask);
    }

    #[cfg(all(feature = "xr", not(target_os = "android")))]
    pub fn set_frame_texture(&mut self, texture: wgpu::Texture) {
        debug_assert_eq!(
            (texture.width(), texture.height()),
            (self.config.width, self.config.height)
        );
        if matches!(self.target, RenderTarget::Surface(_)) {
            self.finish_presenting();
        }
        self.target = RenderTarget::Offscreen(texture);
    }

    #[cfg(all(feature = "xr", not(target_os = "android")))]
    pub fn release_frame_texture(&mut self) {
        if matches!(self.target, RenderTarget::Offscreen(_)) {
            self.target = RenderTarget::Detached;
        }
    }

    pub fn resize(&mut self, width: u32, height: u32) {
        self.finish_presenting();
        if width == 0 || height == 0 {
            return;
        }
        self.config.width = width;
        self.config.height = height;
        match &mut self.target {
            RenderTarget::Surface(surface) => {
                configure_surface(surface, &self.device, &self.config)
            }
            RenderTarget::Offscreen(texture) => {
                *texture = create_offscreen_target(&self.device, &self.config)
            }
            RenderTarget::Detached => {}
        }
        self.targets = create_frame_targets(&self.device, &self.config);
        self.auto_exposure
            .resize(&self.device, &self.targets.hdr_view, width, height);
        self.tonemap.rebind(
            &self.device,
            &self.targets.hdr_view,
            self.auto_exposure.adapted_views(),
            &self.local_exposure,
        );
        self.tonemap.clear_history_bind_groups();
        self.local_exposure.rebind(
            &self.device,
            &self.targets.hdr_view,
            self.auto_exposure.adapted_views(),
        );
        *self.tonemap_source.borrow_mut() = Some(self.targets.hdr_view.clone());
        #[cfg(feature = "render-water")]
        self.water
            .resize(&self.device, &self.targets.depth_view, width, height);
        if let Some(cull) = &mut self.gpu_cull {
            cull.resize();
        }
        self.screen_space.resize(
            &self.device,
            SceneTargets {
                depth: &self.targets.world_depth_view,
                color: &self.targets.hdr_view,
                surface: &self.targets.surface_view,
                #[cfg(feature = "render-reflections")]
                reflection: &self.targets.reflection_view,
                #[cfg(feature = "render-reflections")]
                adapted: self.auto_exposure.adapted_views(),
            },
            width,
            height,
            headset::active(),
        );
        #[cfg(feature = "render-atmosphere")]
        {
            self.clouds
                .view
                .resize(&self.device, &self.screen_space.depth_view, width, height);
            self.camera_resources.clouds.view = self.clouds.view.texture_view().clone();
        }
        self.transmission.resize(&self.device, width, height);
        if let Some(oit) = &mut self.oit {
            oit.resize(width, height);
        }
        self.camera_resources.transmission = self.transmission.view.clone();
        self.rebuild_world_bind_groups();
        self.rebuild_sky_bind_group();
        self.resize_temporal();
        self.spatial_upscale
            .resize(&self.device, &self.targets.hdr_view, width, height);
        if let Some(resolve) = &mut self.msaa_resolve {
            resolve.resize(
                &self.device,
                &self.targets,
                self.auto_exposure.adapted_views(),
            );
        }
        self.glow.resize(width, height);
        #[cfg(feature = "render-post")]
        {
            self.bloom.resize(width, height);
            self.sun_rays.resize(&self.device, width, height);
            self.lens_flare.resize(width, height);
            self.motion_blur.resize(&self.device, width, height);
            self.fog_diffusion.resize(width, height);
        }
        self.post.resize(
            &self.device,
            self.config.format,
            self.gui_surface_format,
            width,
            height,
        );
    }

    pub fn texture_anisotropy(&self) -> u16 {
        self.texture_anisotropy
    }

    pub fn set_render_graph(&self, graph: crate::render::graph::RenderGraph) {
        if !graph.is_builtin() {
            tracing::info!("render graph: {}", graph.plan().join(", "));
        }
        *self.plan.borrow_mut() = crate::render::frame::passes::plan_steps(&graph);
        *self.graph.borrow_mut() = graph;
        *self.graph_targets.borrow_mut() = Default::default();
    }

    pub fn extract_render_graph(&self, scene: asterune_runtime::world_api::WorldRead<'_>) {
        self.graph.borrow_mut().extract(scene);
    }

    pub fn apply_quality(&mut self, profile: QualityProfile) -> bool {
        #[cfg(feature = "render-shadows")]
        let wanted = ShadowQuality::for_resolution(profile.shadow_resolution);
        #[cfg(feature = "render-shadows")]
        let shadows_changed =
            wanted != self.sun_shadows.quality && !asterune_env::SHADOW_QUALITY.is_set();
        #[cfg(not(feature = "render-shadows"))]
        let shadows_changed = false;
        let filtering_changed = profile.texture_anisotropy != self.texture_anisotropy;
        let (clouds_changed, fog_changed) = self.resize_air(&profile);
        if !shadows_changed && !filtering_changed && !clouds_changed && !fog_changed {
            return false;
        }
        #[cfg(feature = "render-shadows")]
        if shadows_changed {
            self.sun_shadows.quality = wanted;
            let targets = create_shadow_targets(&self.device, wanted.resolution());
            self.camera_resources.shadow_array_view = targets.array_view;
            self.sun_shadows.target_views = targets.cascade_target_views;
            self.sun_shadows.texture = targets.texture;
            *self.sun_shadows.cache.borrow_mut() = Default::default();
            self.sun_shadows
                .bundles
                .borrow_mut()
                .iter_mut()
                .for_each(Vec::clear);
            self.local_shadows_dirty.set(true);
        }
        if filtering_changed {
            self.texture_anisotropy = profile.texture_anisotropy;
            self.camera_resources.material_sampler =
                create_material_sampler(&self.device, profile.texture_anisotropy);
            self.sampler_repeat =
                create_mesh_sampler(&self.device, true, profile.texture_anisotropy);
            self.sampler_clamp =
                create_mesh_sampler(&self.device, false, profile.texture_anisotropy);
            self.still_meshes.get_mut().clear();
        }
        self.rebuild_world_bind_groups();
        true
    }

    fn resize_temporal(&mut self) {
        self.temporal.resize(
            &self.device,
            self.config.width,
            self.config.height,
            TemporalInputs {
                scene: &self.targets.hdr_view,
                depth: &self.targets.depth_view,
                adapted: self.auto_exposure.adapted_views(),
            },
        );
        self.tonemap.clear_history_bind_groups();
    }

    pub(crate) fn make_wanted_targets(&mut self, refracts: bool) {
        if self.temporal.make_held(&self.device) {
            self.resize_temporal();
        }
        let refracts = refracts && self.transmission.want(&self.device);
        if refracts {
            self.camera_resources.transmission = self.transmission.view.clone();
        }
        #[cfg(feature = "render-atmosphere")]
        let clouds = self
            .clouds
            .view
            .make_wanted(&self.device, &self.screen_space.depth_view);
        #[cfg(not(feature = "render-atmosphere"))]
        let clouds = false;
        #[cfg(feature = "render-atmosphere")]
        if clouds {
            self.camera_resources.clouds.view = self.clouds.view.texture_view().clone();
            self.rebuild_sky_bind_group();
        }
        if refracts || clouds {
            self.rebuild_world_bind_groups();
        }
    }

    pub(crate) fn rebuild_sky_bind_group(&mut self) {
        self.skybox.bind_group = create_sky_bind_group(
            &self.device,
            &self.skybox.layout,
            &self.skybox.uniforms,
            &self.skybox.texture,
            &self.skybox.sampler,
            &self.camera_resources,
        );
    }

    pub(crate) fn rebuild_world_bind_groups(&mut self) {
        self.camera_resources.screen_depth = self.screen_space.depth_view.clone();
        self.camera_resources.screen_light = self.screen_space.light_view.clone();
        self.camera_resources.screen_gi_light = self.screen_space.gi_light_view.clone();
        self.camera_resources.screen_gi_dir = self.screen_space.gi_dir_view.clone();
        self.camera_resources.screen_probe_light = self.screen_space.probes.light_view().clone();
        self.camera_resources.screen_probe_geo = self.screen_space.probes.geo_view().clone();
        self.screen_space.rebind_gi(
            &self.device,
            &self.camera_buf,
            &self.camera_resources.gi,
            &self.camera_resources.environment_sampler,
        );
        self.camera_bgs = create_camera_bind_groups(
            &self.device,
            &self.camera_bgl,
            &self.camera_buf,
            &self.temporal_view_buf,
            &self.legacy_light_grid_buf,
            &self.local_light_buf,
            &self.light_tree_buf,
            &self.camera_resources,
        );
        if let Some(scenes) = self.scene_views.as_mut() {
            scenes.rebind_camera(
                &self.device,
                &self.camera_bgl,
                &self.legacy_light_grid_buf,
                &self.local_light_buf,
                &self.light_tree_buf,
                &self.camera_resources,
            );
        }
        self.reflection_probes.capturer.bind_faces(
            &self.device,
            &self.camera_bgl,
            &self.legacy_light_grid_buf,
            &self.local_light_buf,
            &self.light_tree_buf,
            &self.camera_resources,
        );
        self.dynamic_gi.forget_cameras();
        self.opaque_bundles = Default::default();
        self.prepass_bundles = Default::default();
        self.world_bind_generation
            .set(self.world_bind_generation.get() + 1);
    }

    pub fn reload_materials(&mut self) {
        self.material_library = MaterialPacks::discover();
        let compressed = self
            .device
            .features()
            .contains(wgpu::Features::TEXTURE_COMPRESSION_BC);
        self.camera_resources.pack_materials =
            create_pack_texture_views(&self.device, &self.queue, &self.material_library);
        let table = build_material_table(&self.material_library, compressed);
        self.material_library.release_maps();
        self.camera_resources.material_table_buf =
            create_material_table_buffer(&self.device, &table);
        self.material_rows.borrow_mut().reset(&table);
        self.note_material_facts();
        self.rebuild_world_bind_groups();
    }

    #[cfg_attr(not(feature = "render-water"), allow(unused_variables))]
    pub fn set_water_flow(&self, wind: glam::Vec3) {
        #[cfg(feature = "render-water")]
        self.water
            .flow
            .set([wind.x * WATER_FLOW_SHARE, wind.z * WATER_FLOW_SHARE]);
    }

    pub fn set_material_variants(
        &self,
        variants: Vec<MaterialVariantDescription>,
        surfaces: Vec<SurfaceAppearanceDescription>,
    ) {
        let changed = self.material_rows.borrow_mut().update(
            &self.queue,
            &self.camera_resources.material_table_buf,
            variants,
            surfaces,
        );
        self.material_rows.borrow_mut().tick(
            &self.queue,
            &self.camera_resources.material_table_buf,
            self.frame_seconds.get(),
        );
        if changed {
            self.note_material_facts();
        }
    }

    pub fn unresolved_material_variants(&self) -> Vec<String> {
        self.material_rows.borrow().unresolved().to_vec()
    }

    pub fn refresh_material_variants(&self) {
        let changed = self
            .material_rows
            .borrow_mut()
            .refresh(&self.queue, &self.camera_resources.material_table_buf);
        self.material_rows.borrow_mut().tick(
            &self.queue,
            &self.camera_resources.material_table_buf,
            self.frame_seconds.get(),
        );
        if changed {
            self.note_material_facts();
        }
    }

    fn note_material_facts(&self) {
        let facts = self.material_rows.borrow().facts();
        let scripts = surface_shaders::current();
        self.world_variants.update_scene(|scene| {
            scene.materials = facts;
            scene.scripts = scripts;
        });
    }

    pub fn material_library(&self) -> asterune_core_types::materials::MaterialLibrary {
        self.material_library.library().clone()
    }

    pub fn detach_surface(&mut self) {
        self.finish_presenting();
        if matches!(self.target, RenderTarget::Surface(_)) {
            self.target = RenderTarget::Detached;
        }
    }

    pub fn attach_surface(
        &mut self,
        window: impl wgpu::DisplayAndWindowHandle + 'static,
        (width, height): (u32, u32),
    ) -> anyhow::Result<()> {
        use anyhow::Context as _;
        self.finish_presenting();
        if !matches!(self.target, RenderTarget::Detached) {
            return Ok(());
        }
        let instance = self
            .instance
            .as_ref()
            .context("this renderer never had a window surface")?;
        let surface = instance
            .create_surface(window)
            .context("failed to make the render surface again")?;
        self.target = RenderTarget::Surface(surface);
        if width > 0 && height > 0 && (width, height) != (self.config.width, self.config.height) {
            self.resize(width, height);
        } else if let RenderTarget::Surface(surface) = &self.target {
            configure_surface(surface, &self.device, &self.config);
        }
        Ok(())
    }

    pub fn set_vsync(&mut self, vsync: bool) {
        self.finish_presenting();
        if asterune_env::PRESENT_MODE.is_set() {
            return;
        }
        let RenderTarget::Surface(surface) = &self.target else {
            return;
        };
        let wanted = present_mode_for(vsync, &self.present_modes);
        if !vsync && wanted == wgpu::PresentMode::Fifo {
            tracing::warn!(
                "Surface supports only synchronized present modes; vertical sync cannot be disabled (modes: {:?})",
                self.present_modes
            );
        }
        if self.config.present_mode == wanted {
            return;
        }
        self.config.present_mode = wanted;
        if self.config.desired_maximum_frame_latency != 1 {
            self.config.desired_maximum_frame_latency = frame_latency_for(wanted);
        }
        configure_surface(surface, &self.device, &self.config);
        tracing::info!("Present mode: {wanted:?}");
    }

    pub fn set_low_latency(&mut self, low: bool) {
        let RenderTarget::Surface(surface) = &self.target else {
            return;
        };
        let wanted = if low {
            1
        } else {
            frame_latency_for(self.config.present_mode)
        };
        if self.config.desired_maximum_frame_latency == wanted {
            return;
        }
        self.finish_presenting();
        self.config.desired_maximum_frame_latency = wanted;
        configure_surface(surface, &self.device, &self.config);
        tracing::info!("Frames queued for the display: at most {wanted}");
    }

    pub fn frame_size(&self) -> (u32, u32) {
        (self.config.width, self.config.height)
    }

    pub fn frame_format(&self) -> wgpu::TextureFormat {
        self.config.format
    }

    pub fn aspect(&self) -> f32 {
        self.config.width as f32 / self.config.height.max(1) as f32
    }

    pub fn cascade_view_projections(
        &self,
        eye: glam::Vec3,
        forward: glam::Vec3,
        field_of_view: f32,
        sun: glam::Vec3,
    ) -> [glam::Mat4; SHADOW_CASCADES] {
        self.sun_cascades(eye, forward, field_of_view, sun)
            .map(|(map, _)| map)
    }

    #[cfg_attr(not(feature = "render-shadows"), allow(unused_variables))]
    pub fn sun_cascades(
        &self,
        eye: glam::Vec3,
        forward: glam::Vec3,
        field_of_view: f32,
        sun: glam::Vec3,
    ) -> [(glam::Mat4, [f32; 4]); SHADOW_CASCADES] {
        #[cfg(feature = "render-shadows")]
        {
            sun_cascades(
                eye,
                forward,
                field_of_view,
                self.aspect(),
                sun,
                self.sun_shadows.quality,
                self.shadow_distance(),
                self.draw_distance(),
            )
        }
        #[cfg(not(feature = "render-shadows"))]
        {
            [(crate::render::uniforms::far_cascade_off(), [0.0; 4]); SHADOW_CASCADES]
        }
    }

    pub fn shadow_distance(&self) -> f32 {
        #[cfg(feature = "render-shadows")]
        {
            self.sun_shadows
                .quality
                .distance()
                .min(self.draw_distance())
        }
        #[cfg(not(feature = "render-shadows"))]
        {
            0.0
        }
    }

    pub fn set_lod_offset(&mut self, offset: glam::Vec3) {
        self.lod_offset = offset;
    }

    pub fn shadow_resolution(&self) -> f32 {
        #[cfg(feature = "render-shadows")]
        {
            self.sun_shadows
                .quality
                .resolution()
                .min(self.device.limits().max_texture_dimension_2d) as f32
        }
        #[cfg(not(feature = "render-shadows"))]
        {
            0.0
        }
    }

    pub fn capture_complete(&self) -> bool {
        self.capture
            .complete
            .load(std::sync::atomic::Ordering::Acquire)
    }

    #[cfg_attr(not(feature = "render-shadows"), allow(unused_variables))]
    pub fn write_point_shadow_casters(&self, casters: &[effects::PointShadowLight]) {
        #[cfg(feature = "render-shadows")]
        self.point_shadow_casters(casters);
    }

    #[cfg(feature = "render-shadows")]
    fn point_shadow_casters(&self, casters: &[effects::PointShadowLight]) {
        let casters = &casters[..casters.len().min(self.point_shadows.max_casters())];
        let key = |hash, light: &effects::PointShadowLight| {
            light
                .position
                .to_array()
                .into_iter()
                .chain([light.range, light.near, light.layers.mask() as f32])
                .fold(hash, shadow_hash_f32)
        };
        let signature = casters.iter().fold(casters.len() as u64, key);
        self.point_shadows.set_casters(
            &self.queue,
            casters
                .iter()
                .map(|light| (light.position, light.range, light.layers)),
            signature,
            casters.iter().map(|light| {
                let views = effects::point_shadow_views(light.position, light.range, light.near);
                (key(0, light), views)
            }),
        );
    }

    #[cfg_attr(not(feature = "render-shadows"), allow(unused_variables))]
    pub fn write_projected_shadow_casters(&self, layers: &[effects::ProjectedShadowLight]) {
        #[cfg(feature = "render-shadows")]
        self.projected_shadow_casters(layers);
    }

    #[cfg_attr(not(feature = "render-shadows"), allow(unused_variables))]
    pub fn hold_shadow_views(
        &self,
        lights: &mut crate::render::lighting::local_lights::PackedLocalLights,
    ) {
        #[cfg(feature = "render-shadows")]
        {
            let layers = &mut lights.projected_shadow_casters;
            self.projected_shadows
                .hold(self.frame_seconds.get(), layers);
            for (matrix, held) in lights.shadow_matrices.iter_mut().zip(layers) {
                *matrix = held.view.to_cols_array_2d();
            }
        }
    }

    #[cfg(feature = "render-shadows")]
    fn projected_shadow_casters(&self, layers: &[effects::ProjectedShadowLight]) {
        let layers = &layers[..layers.len().min(self.projected_shadows.max_casters())];
        let key = |hash, light: &effects::ProjectedShadowLight| {
            light
                .view
                .to_cols_array()
                .into_iter()
                .chain([light.layers.mask() as f32])
                .fold(hash, shadow_hash_f32)
        };
        let signature = layers.iter().fold(layers.len() as u64, key);
        self.projected_shadows.set_casters(
            &self.queue,
            layers
                .iter()
                .map(|light| (light.position, light.range, light.layers)),
            signature,
            layers.iter().map(|light| (key(0, light), [light.view])),
        );
    }

    pub fn write_legacy_light_grid(&self, mut upload: effects::LegacyLightGridUpload) {
        let mut copies = self.light_grid_copies.borrow_mut();
        if upload.staged.is_none() && !copies.is_empty() {
            upload.stage(&self.device);
        }
        if upload.staged.is_some() {
            copies.push(upload);
            return;
        }
        const CELL_BYTES: u64 = std::mem::size_of::<[f32; 4]>() as u64;
        for (start, cells) in &upload.runs {
            debug_assert!(start + cells.len() <= effects::LEGACY_LIGHT_GRID_CELL_COUNT);
            self.queue.write_buffer(
                &self.legacy_light_grid_buf,
                *start as u64 * CELL_BYTES,
                bytemuck::cast_slice(cells),
            );
        }
    }

    pub(crate) fn flush_light_grid(&self) {
        if self.light_grid_copies.borrow().is_empty() {
            return;
        }
        let mut encoder = self
            .device
            .create_command_encoder(&wgpu::CommandEncoderDescriptor {
                label: Some("light_grid_copies"),
            });
        self.copy_light_grid(&mut encoder);
        self.queue.submit([encoder.finish()]);
    }

    pub(crate) fn copy_light_grid(&self, encoder: &mut wgpu::CommandEncoder) {
        for upload in self.light_grid_copies.borrow_mut().drain(..) {
            upload.copy(encoder, &self.legacy_light_grid_buf);
        }
    }

    #[cfg_attr(not(feature = "render-water"), allow(unused_variables))]
    pub fn set_waters(&self, world: &World) {
        #[cfg(feature = "render-water")]
        {
            let sheets = world.waters().bodies().map(|body| WaterSheet {
                id: (body.id, body.spilt),
                version: body.version,
                surface: &body.surface,
                look: body.look,
            });
            self.water
                .sync(&self.device, &self.queue, sheets, pool_looks(world));
            self.water.sea.replace(world.waters().sea().clone());
        }
    }

    #[cfg(feature = "render-water")]
    pub fn stir_waters(
        &self,
        eye: glam::Vec3,
        seconds: f32,
        stirs: &[crate::render::terrain::ripples::Stir],
    ) {
        self.water.stir(&self.queue, eye, seconds, stirs);
    }

    pub fn write_frame_uniforms(&self, camera: &CameraUniforms, sky: &SkyUniforms) {
        let mut camera = *camera;
        if !self.secondary_view.get() {
            self.held_world
                .note_inputs(bytemuck::bytes_of(&camera), bytemuck::bytes_of(sky));
            self.update_render_scale();
            if camera.local_meta[3] != self.frame_camera.get().local_meta[3] {
                self.reset_temporal_history();
            }
            let rect = self.display_rect();
            if self
                .history_rect
                .replace(Some(rect))
                .is_some_and(|last| last != rect)
            {
                self.reset_temporal_history();
            }
        }
        camera.local_meta[2] = if self.secondary_view.get() {
            self.frame_camera.get().local_meta[2]
        } else {
            self.environment_capture.blend()
        };
        let (jittered, temporal_view) = self.temporal.prepare(
            Mat4::from_cols_array_2d(&camera.view_proj),
            self.world_rect(),
            [self.config.width as f32, self.config.height as f32],
        );
        camera.view_proj = jittered.to_cols_array_2d();
        let quality = settings::current().profile();
        let atmosphere = self.atmosphere_frame.get();
        let physical = self.physical_sky() && !self.custom_environment.get();
        if camera.submerged_water[3] > 0.5 && !physical {
            camera.atmosphere_params = [0.0; 4];
        }
        #[cfg(feature = "render-atmosphere")]
        let clouds_active =
            self.physical_sky() && quality.volumetric_clouds && atmosphere.clouds.enabled;
        #[cfg(not(feature = "render-atmosphere"))]
        let clouds_active = false;
        let in_air = physical || clouds_active;
        #[cfg(feature = "render-atmosphere")]
        self.clouds
            .view
            .set_wanted(clouds_active && !self.secondary_view.get());
        self.write_screen_space_terms(&mut camera);
        let draw_distance = self.draw_distance();
        camera.distance = [draw_distance, draw_distance * DRAW_FADE_START, 0.0, 0.0];
        let [wetness, puddles, rain] = self.weather.get();
        camera.weather = [wetness, puddles, rain, sky.settings[3]];
        camera.effects = [self.snow.get(), 0.0, 0.0, 0.0];
        #[cfg(feature = "render-atmosphere")]
        let clouds_in_view = camera.screen_space[0] as u32 & SCREEN_CLOUDS != 0;
        #[cfg(not(feature = "render-atmosphere"))]
        let clouds_in_view = false;
        if self.light_clusters.prepare(
            &self.queue,
            self.temporal.view_proj.get(),
            camera.projection,
            camera.local_meta[0].max(0.0) as u32,
        ) {
            camera.screen_space[0] =
                (camera.screen_space[0] as u32 | FRAME_CLUSTERED_LIGHTS) as f32;
        }
        if self.atmosphere.active() != in_air {
            self.environment_capture.restart();
        }
        if !self.secondary_view.get() {
            self.environment_capture.set_period(
                settings::current().profile().environment_refresh_frames,
                self.frame_seconds.get(),
            );
        }
        let sun = glam::Vec3::from_slice(&sky.sun_dir[..3]).normalize_or(glam::Vec3::Y);
        let eye = glam::Vec3::from_slice(&camera.camera_pos[..3]);
        let authored_key = glam::Vec3::from_slice(&camera.key_color[..3]);
        if physical {
            let attenuation = atmosphere.medium.key_attenuation(
                (eye.y * KM_PER_METRE).max(0.001),
                sun,
                atmosphere.sun_angular_radius,
            );
            let key = authored_key * attenuation;
            camera.key_color[..3].copy_from_slice(&key.to_array());
        }
        self.frame_camera.set(camera);
        if !self.secondary_view.get() {
            self.sun_light
                .set(glam::Vec3::from_slice(&camera.key_color[..3]).max(glam::Vec3::ZERO));
        }
        let sky_sun = if in_air {
            authored_key
                .dot(glam::Vec3::new(0.2126, 0.7152, 0.0722))
                .max(0.0)
        } else {
            SKY_KEY * sky.sun_dir[3].clamp(0.0, 1.0)
        };
        let sky_key = glam::Vec3::splat(sky_sun * atmosphere.sky_brightness.clamp(0.0, 4.0));
        let mut block =
            AtmosphereUniforms::new(&atmosphere, sun, sky_key, eye, sky.settings[3], physical);
        block.key = [
            camera.key_color[0],
            camera.key_color[1],
            camera.key_color[2],
            0.0,
        ];
        block.ambient = camera.ambient;
        #[cfg(feature = "render-atmosphere")]
        self.prepare_air(&mut block, &camera, sky, eye, clouds_active, clouds_in_view);
        let place_fog = self.place_fog.get();
        let layer_mode = match place_fog {
            Some(fog) if fog.has_layer() => {
                if block.fog[1] > 0.5 && fog.volumetric {
                    LayerMode::Volumetric
                } else {
                    LayerMode::Analytic
                }
            }
            _ => LayerMode::None,
        };
        fog_layer::write_layer(&mut block, place_fog.as_ref(), layer_mode, eye);
        self.atmosphere.write(&self.queue, block);
        if !self.secondary_view.get() {
            self.environment_capture
                .note_sky(CapturedSky::new(sky, &block));
        }
        self.world_variants.set_frame(FrameFacts {
            camera,
            physical_sky: block.sun_illuminance[3] > 0.5,
            volumetric_fog: block.fog[1] > 0.5 || layer_mode != LayerMode::None,
            cloud_shadows: block.cloud_shape[1] >= 0.5,
            dynamic_gi: crate::render::lighting::dynamic_gi::dynamic_gi_wanted(
                quality.dynamic_gi && quality.gi_rays > 0,
                camera.lighting_params[0] > 0.5,
                self.dynamic_gi.place.get().enabled,
            ),
            #[cfg(feature = "render-water")]
            waterside: self.water.wets_the_ground(),
            #[cfg(not(feature = "render-water"))]
            waterside: false,
        });
        self.post.set_seconds(sky.settings[3]);
        self.queue.write_buffer(
            &self.temporal_view_buf,
            0,
            bytemuck::bytes_of(&temporal_view),
        );
        self.queue
            .write_buffer(&self.camera_buf, 0, bytemuck::bytes_of(&camera));
        self.exposure.set(camera.key_color[3].max(0.0));
        self.auto_exposure_settings.set((
            camera.auto_exposure[0] > 0.5,
            camera.auto_exposure[1],
            camera.auto_exposure[2],
            camera.auto_exposure[3],
        ));
        #[cfg(feature = "render-shadows")]
        if !self.secondary_view.get() {
            for (buffer, matrix) in self
                .sun_shadows
                .cameras
                .iter()
                .zip(camera.cascade_view_proj.iter())
            {
                self.queue
                    .write_buffer(buffer, 0, bytemuck::cast_slice(&matrix[..]));
            }
            self.sun_shadows.matrices.set(
                camera
                    .cascade_view_proj
                    .map(|matrix| glam::Mat4::from_cols_array_2d(&matrix)),
            );
        }
        let mut sky = *sky;
        sky.cloud_wind[2] = if clouds_in_view { 1.0 } else { 0.0 };
        let jitter = self.temporal.ndc_jitter(self.world_rect());
        sky.ndc_to_ray = (Mat4::from_cols_array_2d(&sky.ndc_to_ray)
            * Mat4::from_translation(-jitter.extend(0.0)))
        .to_cols_array_2d();
        self.queue
            .write_buffer(&self.skybox.uniforms, 0, bytemuck::bytes_of(&sky));
        #[cfg(feature = "render-water")]
        self.water.update(
            &self.queue,
            sky.settings[3],
            self.temporal_accumulates()
                .then(|| self.temporal.sequence.get()),
            Vec3::from_slice(&camera.camera_pos[..3]),
            if camera.projection[2] > 0.5 {
                [camera.projection[0], camera.projection[1]]
            } else {
                [0.0, CAMERA_NEAR]
            },
            self.config.width,
            self.config.height,
        );
    }

    #[cfg(feature = "render-atmosphere")]
    fn prepare_air(
        &self,
        block: &mut AtmosphereUniforms,
        camera: &CameraUniforms,
        sky: &SkyUniforms,
        eye: glam::Vec3,
        clouds_active: bool,
        clouds_in_view: bool,
    ) {
        let quality = settings::current().profile();
        let atmosphere = self.atmosphere_frame.get();
        let physical = self.physical_sky() && !self.custom_environment.get();
        let clouds = atmosphere.clouds;
        let cloud_frame = CloudFrame {
            active: clouds_active,
            altitude: clouds.altitude,
            thickness: clouds.thickness,
            cover: clouds.cover,
            density: clouds.density,
            detail: clouds.detail,
            seed: clouds.seed,
            scale: clouds.scale,
            variation: clouds.variation,
            evolved: self.clouds.evolved(clouds.evolution, sky.settings[3]),
            color: clouds.color,
            drift: clouds.wind * sky.settings[3],
            steps: quality.cloud_steps,
            draw_distance: self.draw_distance(),
        };
        cloud_frame.apply(block, eye, self.clouds.frame_numbers(cloud_frame.active));
        if self.custom_environment.get() {
            let light = self.skybox_light.get();
            block.skybox_top = light.top.extend(sky.settings[0]).to_array();
            block.skybox_sides = light.sides.map(|side| side.extend(0.0).to_array());
        }
        block.cloud_view = [
            self.config.width as f32,
            self.config.height as f32,
            self.clouds.view.resolution() as f32,
            quality.cloud_panorama_block as f32,
        ];
        let (fog, fog_ray_to_clip) = if self.secondary_view.get() {
            self.clouds.view.suspend();
            self.volumetric_fog.suspend()
        } else {
            self.clouds.view.prepare(
                &self.queue,
                clouds_in_view.then(|| CloudViewFrame {
                    ndc_to_ray: glam::Mat4::from_cols_array_2d(&sky.ndc_to_ray),
                    field_eye: cloud_frame.field_eye(eye),
                    crept: cloud_frame.crept(),
                    rect: self.world_rect(),
                    depth_terms: [camera.projection[0], camera.projection[1]],
                    steps: if self.temporal.draws_sequence() {
                        quality.cloud_steps
                    } else {
                        quality.cloud_steps * 2.0
                    },
                    sequence: self.temporal.draws_sequence(),
                    still_cycle: self.temporal.still_cycle(),
                    keep: !self.temporal.holding(),
                }),
            );
            let place = self.place_fog.get();
            let layer = place.filter(|fog| fog.has_layer() && fog.volumetric);
            self.volumetric_fog.prepare(
                &self.device,
                &self.queue,
                quality.volumetric_fog,
                FogSettings::reach(place.as_ref(), quality.fog_reach),
                physical && camera.atmosphere_params[0] > 0.0,
                layer.as_ref(),
                place.as_ref(),
                glam::Mat4::from_cols_array_2d(&sky.ndc_to_ray),
                eye,
            )
        };
        block.fog = fog;
        block.fog_ray_to_clip = fog_ray_to_clip;
    }

    fn resize_air(&mut self, profile: &QualityProfile) -> (bool, bool) {
        #[cfg(feature = "render-atmosphere")]
        {
            let clouds_changed = self.clouds.view.set_resolution(
                &self.device,
                &self.screen_space.depth_view,
                self.config.width,
                self.config.height,
                cloud_resolution(profile, self.temporal.draws_sequence()),
            );
            if clouds_changed {
                self.camera_resources.clouds.view = self.clouds.view.texture_view().clone();
            }
            let fog_changed = self.volumetric_fog.resize(
                &self.device,
                crate::render::sky::volumetric_fog::fog_grid(profile.fog_resolution),
            );
            if fog_changed {
                self.camera_resources.clouds.fog = self.volumetric_fog.integrated_view.clone();
            }
            if clouds_changed || fog_changed {
                self.rebuild_sky_bind_group();
            }
            (clouds_changed, fog_changed)
        }
        #[cfg(not(feature = "render-atmosphere"))]
        {
            let _ = profile;
            (false, false)
        }
    }

    pub(crate) fn physical_sky(&self) -> bool {
        cfg!(feature = "render-atmosphere") && self.atmosphere_frame.get().physical
    }
}

#[cfg(feature = "render-shadows")]
pub(crate) fn shadow_hash_f32(hash: u64, value: f32) -> u64 {
    hash.wrapping_mul(0x100_0000_01b3) ^ u64::from(value.to_bits())
}

impl Gfx {
    pub fn set_color_lut(&mut self, lut: Option<&ColorLut>) {
        self.post.set_lut(&self.device, &self.queue, lut);
    }

    #[cfg(feature = "render-atmosphere")]
    pub fn set_fog_volumes(&self, volumes: Vec<GpuFogVolume>) {
        self.volumetric_fog.set_volumes(volumes);
    }

    #[cfg(feature = "render-atmosphere")]
    pub fn set_fog_density_texture(
        &mut self,
        key: u32,
        volume: &asterune_texture::volume::DensityVolume,
    ) {
        self.volumetric_fog
            .set_density_texture(&self.device, &self.queue, key, volume);
    }

    #[cfg(feature = "render-atmosphere")]
    pub fn has_fog_density_texture(&self, key: u32) -> bool {
        self.volumetric_fog.has_density_texture(key)
    }

    #[cfg(feature = "render-atmosphere")]
    pub fn forget_fog_density_textures(&mut self, keys: &[u32]) {
        self.volumetric_fog
            .forget_density_textures(&self.device, keys);
    }

    pub fn set_atmosphere(&self, frame: AtmosphereFrame) {
        self.atmosphere_frame.set(frame);
    }

    pub fn set_depth_of_field(&self, settings: Option<DepthOfFieldSettings>) {
        self.dof_settings
            .set(settings.filter(DepthOfFieldSettings::is_active));
    }

    pub fn set_place_fog(&self, fog: Option<FogSettings>) {
        self.place_fog.set(fog);
    }

    pub fn set_weather(&self, weather: [f32; 3]) {
        self.weather.set(weather);
    }

    pub fn set_snow(&self, coverage: f32) {
        self.snow.set(coverage);
    }

    pub fn set_place_gi(&self, place: crate::render::lighting::dynamic_gi::PlaceGi) {
        self.dynamic_gi.place.set(place);
    }

    pub fn set_local_exposure(
        &self,
        settings: crate::render::post::local_exposure::LocalExposureSettings,
    ) {
        self.local_exposure_settings.set(settings);
    }

    pub fn set_tonemapper(&self, tonemapper: Tonemapper) {
        self.tonemapper.set(tonemapper);
    }

    pub fn set_frame_seconds(&self, seconds: f32) {
        self.frame_seconds.set(seconds.clamp(0.0, 0.25));
    }

    pub fn set_view_distance(&self, metres: f32) {
        if metres.is_finite() && metres > 0.0 {
            self.view_distance.set(metres);
        }
    }

    pub fn draw_distance(&self) -> f32 {
        settings::current()
            .profile()
            .draw_distance(self.view_distance.get())
    }
}

const DRAW_FADE_START: f32 = 0.85;

#[cfg(feature = "render-atmosphere")]
pub(crate) fn cloud_resolution(profile: &settings::QualityProfile, sequence: bool) -> u32 {
    if sequence {
        profile.cloud_resolution
    } else {
        1
    }
}
