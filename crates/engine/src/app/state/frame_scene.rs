use asterune_game_protocol::WaterLook;
use glam::{Mat4, Vec3};

use crate::app::performance::{FrameCounters, FrameStages, Stage, StageClock};
use crate::color::srgb_to_linear;
use crate::render::effects::LEGACY_LIGHT_GRID_CELL_SIZE;
use crate::render::{self, CameraUniforms, PlacePostEffects, SceneLight, SkyUniforms, Tonemapper};
use crate::settings;

use self::lighting::LightGrid;
use super::EngineState;
use super::frame_camera::FrameView;

pub(super) mod lighting;
pub(super) mod resources;

pub(super) struct PreparedScene {
    pub(super) view_proj: Mat4,
    pub(super) camera: CameraUniforms,
    pub(super) sky: SkyUniforms,
    pub(super) post: render::effects::PostProcess,
    pub(super) underwater: Option<[f32; 3]>,
}

fn water_color(look: &WaterLook) -> Vec3 {
    srgb_to_linear(Vec3::from_array(look.color))
}

fn frame_fog(
    lighting: &asterune_game_core::Lighting,
    underwater: Option<&WaterLook>,
    water_medium: bool,
) -> (Vec3, f32, f32) {
    match underwater {
        Some(look) if water_medium => (water_color(look), 1.0e6, 1.0e6 + 1.0),
        Some(look) => {
            let color = water_color(look);
            let transparency = look.transparency.clamp(0.02, 0.98);
            let depth = 10.0 + (200.0 - 10.0) * transparency;
            let density = 1.0 - transparency;
            (color, -depth * density / transparency, depth)
        }
        None => (
            srgb_to_linear(Vec3::from_array(lighting.fog_color)),
            lighting.fog_start,
            lighting.fog_end,
        ),
    }
}

impl EngineState {
    pub(super) fn prepare_frame_scene(
        &mut self,
        view: FrameView,
        dt: f32,
        stages: &mut FrameStages,
        clock: &mut StageClock,
        counters: &mut FrameCounters,
    ) -> PreparedScene {
        let FrameView {
            focus_feet,
            view_proj,
        } = view;
        let mut lighting = self.world.borrow().lighting;
        let environment = render::environment_uniforms(&self.world.borrow());
        let [cloud_pattern, mut cloud_motion] =
            environment.classic_cloud_pattern(self.clock.elapsed_time);
        self.gfx.set_frame_seconds(dt);
        let scenario_weights = self
            .scenery
            .lighting
            .advance_scenarios(&self.world.borrow(), dt);
        let quality = settings::current().profile();
        lighting.global_shadows &= quality.shadows;
        stages[Stage::Camera] = clock.lap();
        #[cfg(feature = "particles")]
        {
            let eye = self.camera.eye_position();
            self.effects.sim.draw(
                &mut self.effects.batcher,
                &self.gfx,
                eye,
                view_proj,
                dt,
                &self.effects.custom_texture_keys,
            );
            counters.particles =
                self.effects.batcher.instance_count() + self.gfx.gpu_particle_slots() as usize;
        }
        stages[Stage::Particles] += clock.lap();
        let (star_count, celestial_bodies_shown) = self.sync_sky();
        cloud_motion[3] = self.scenery.sky.high_cover(cloud_motion[3]);
        stages[Stage::Sky] = clock.lap();
        let light = SceneLight::of(&lighting);
        let SceneLight {
            sun,
            realistic: realistic_lighting,
            ambient,
            indoor_ambient,
            key_color,
            fill_color,
            ..
        } = light;

        let submerged = self
            .scenery
            .resources
            .submerged_water(&self.world.borrow(), self.camera.eye_position());
        let underwater_color = submerged.map(|water| water_color(&water.look));
        #[cfg(feature = "render-atmosphere")]
        let water_medium = submerged.filter(|_| quality.volumetric_fog).map(|water| {
            render::GpuFogVolume::water(
                water.position,
                water.rotation,
                water.size,
                Vec3::from_array(water.look.color),
                water.look.transparency,
            )
        });
        #[cfg(not(feature = "render-atmosphere"))]
        let water_medium: Option<()> = None;
        stages[Stage::Submerged] = clock.lap();
        #[cfg(feature = "audio")]
        self.update_listener(underwater_color.is_some(), dt);
        #[cfg(not(feature = "audio"))]
        self.sync_videos();
        stages[Stage::Audio] = clock.lap();

        let (fog_color, fog_start, fog_end) = frame_fog(
            &lighting,
            submerged.as_ref().map(|water| &water.look),
            water_medium.is_some(),
        );
        let fog_range = (fog_end - fog_start).max(0.001);
        let atmosphere_params = if underwater_color.is_none() || water_medium.is_some() {
            environment.params
        } else {
            [0.0; 4]
        };
        let shadow_distance = self.gfx.shadow_distance();
        let cascades = self.gfx.sun_cascades(
            self.camera.lod_eye(),
            self.camera.forward(),
            self.camera.field_of_view(),
            sun,
        );
        let LightGrid {
            meta: local_meta,
            shadow_matrices: local_shadow_matrices,
            origin: legacy_grid_origin,
            size: legacy_grid_size,
            border: legacy_grid_border,
        } = self.scenery.lighting.prepare(
            &self.world.borrow(),
            &mut self.gfx,
            &mut self.asset_loader,
            self.camera.focus_position(),
            render::LightView {
                eye: self.camera.eye_position(),
                forward: self.camera.forward(),
            },
            self.camera.light_focus(focus_feet),
            &light,
            &lighting,
            &quality,
            &scenario_weights,
            shadow_distance,
            (stages, clock),
            counters,
        );
        self.gfx
            .set_tonemapper(Tonemapper::from_wire(lighting.tonemapper));
        self.gfx.set_atmosphere(
            environment.atmosphere_frame(realistic_lighting, lighting.geographic_latitude),
        );
        #[cfg(feature = "render-atmosphere")]
        self.gfx.set_fog_volumes({
            let mut volumes = render::fog_volumes(&self.world.borrow());
            volumes.extend(water_medium);
            volumes
        });
        let reflection_probes = render::reflection_probes(&self.world.borrow());
        let light_probe_volumes = render::light_probe_volumes(&self.world.borrow());
        self.scenery.bakes.step(
            &mut self.gfx,
            &mut self.world.borrow_mut(),
            &light_probe_volumes,
            &reflection_probes,
        );
        if let Some(script) = &self.script {
            script.dispatch_instance_signals();
        }
        self.gfx.set_reflection_probes(reflection_probes);
        self.gfx.set_light_probe_volumes(light_probe_volumes);
        self.gfx.set_lightmaps(self.world.borrow().lightmap_bake());
        self.gfx.set_scenario_weights(scenario_weights);
        self.scenery
            .resources
            .sync(&self.world.borrow(), &mut self.gfx, &mut self.asset_loader);
        #[cfg(feature = "render-atmosphere")]
        if self
            .scenery
            .resources
            .should_sync_fog_textures(&self.world.borrow())
        {
            self.scenery.fog_textures.sync(
                &self.world.borrow(),
                &mut self.gfx,
                &mut self.asset_loader,
            );
        }
        let camera_uniforms = CameraUniforms {
            view_proj: view_proj.to_cols_array_2d(),
            cascade_view_proj: cascades.map(|(map, _)| map.to_cols_array_2d()),
            cascade_blend: cascades.map(|(_, blend)| blend),
            camera_pos: self
                .camera
                .eye_position()
                .extend(self.gfx.shadow_resolution())
                .to_array(),
            sun_dir: sun.extend(lighting.brightness.max(0.0)).to_array(),
            ambient: ambient
                .extend(if lighting.global_shadows { 1.0 } else { 0.0 })
                .to_array(),
            indoor_ambient: indoor_ambient.extend(1.0).to_array(),
            fog_color: fog_color.extend(1.0).to_array(),
            fog_params: [
                fog_start,
                fog_end,
                1.0 / fog_range,
                if lighting.outlines { 1.0 } else { 0.0 },
            ],
            local_shadow_matrices,
            local_meta,
            key_color: key_color
                .extend(2.0_f32.powf(lighting.exposure_compensation))
                .to_array(),
            fill_color: fill_color.extend(1.0).to_array(),
            lighting_params: [
                if realistic_lighting { 1.0 } else { 0.0 },
                lighting.shadow_softness,
                lighting.environment_diffuse_scale,
                lighting.environment_specular_scale,
            ],
            light_grid_origin: legacy_grid_origin
                .extend(1.0 / LEGACY_LIGHT_GRID_CELL_SIZE)
                .to_array(),
            light_grid_size: [
                legacy_grid_size[0] as f32,
                legacy_grid_size[1] as f32,
                legacy_grid_size[2] as f32,
                if legacy_grid_size[0] == 0 { 0.0 } else { 1.0 },
            ],
            light_grid_border: legacy_grid_border.to_array(),
            submerged_water: match submerged {
                Some(water) => [
                    render::surface_height(water.position, water.rotation, water.size),
                    render::caustic_strength(1.0 - water.look.transparency)
                        * water.look.caustics.max(0.0),
                    self.clock.elapsed_time,
                    1.0,
                ],
                None => [0.0, 0.0, self.clock.elapsed_time, 0.0],
            },
            atmosphere_color: environment.color,
            atmosphere_decay: environment.decay,
            atmosphere_params,
            auto_exposure: [
                f32::from(lighting.exposure_mode.min(1)),
                lighting.min_exposure,
                lighting.max_exposure,
                lighting.adaptation_speed,
            ],
            projection: [0.0; 4],
            viewport: [0.0; 4],
            screen_space: [0.0; 4],
            distance: [0.0; 4],
            weather: [0.0; 4],
            effects: [0.0; 4],
            clip_plane: [0.0; 4],
        };
        let sky_uniforms = SkyUniforms {
            ndc_to_ray: render::sky_ray_matrix(self.camera.sky_view_proj(self.gfx.aspect())),
            sun_dir: sun.extend(lighting.brightness.max(0.0)).to_array(),
            settings: [
                self.scenery.sky.shader_kind(),
                star_count as f32,
                if celestial_bodies_shown { 1.0 } else { 0.0 },
                self.clock.elapsed_time,
            ],
            cloud_params: environment.cloud_params,
            cloud_color: [
                environment.cloud_color[0],
                environment.cloud_color[1],
                environment.cloud_color[2],
                environment.cloud_wind[0],
            ],
            cloud_wind: [
                environment.cloud_wind[1],
                match &submerged {
                    Some(water) if water_medium.is_some() => {
                        1.0 + water.hides_sky(self.camera.eye_position())
                    }
                    _ => 0.0,
                },
                0.0,
                0.0,
            ],
            cloud_pattern,
            cloud_motion,
            atmosphere_color: environment.color,
            atmosphere_decay: environment.decay,
            atmosphere_params,
        };
        self.gfx.set_waters(&self.world.borrow());
        #[cfg(feature = "render-water")]
        {
            let eye = self.camera.eye_position();
            let stirs = self.effects.wakes.stirs(&self.world.borrow(), eye, dt);
            self.gfx.stir_waters(eye, dt, &stirs);
        }
        if !self.has_headset() {
            self.gfx
                .write_frame_uniforms(&camera_uniforms, &sky_uniforms);
        }

        stages[Stage::Uniforms] = clock.lap();
        let post_settings = {
            let world = self.world.borrow();
            let PlacePostEffects {
                mut settings,
                grading_table,
                depth_of_field,
                local_exposure,
                global_illumination,
                weather,
                snow,
                fog,
            } = render::place_post_effects(&world, &quality);
            self.gfx.set_weather(weather);
            self.gfx.set_snow(snow);
            self.gfx.set_place_fog(fog);
            self.gfx.set_local_exposure(local_exposure);
            self.gfx.set_place_gi(global_illumination);
            render::project_sun_rays(&mut settings, view_proj, sun);
            self.gfx
                .set_depth_of_field(depth_of_field.filter(|_| !self.has_headset()));
            drop(world);
            settings.lut_strength = self.sync_grading_table(grading_table.as_ref());
            settings
        };
        stages[Stage::PostSettings] = clock.lap();
        PreparedScene {
            view_proj,
            camera: camera_uniforms,
            sky: sky_uniforms,
            post: post_settings,
            underwater: underwater_color
                .filter(|_| water_medium.is_none())
                .map(|color| color.to_array()),
        }
    }
}
