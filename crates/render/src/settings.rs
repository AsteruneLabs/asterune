use std::collections::BTreeMap;
use std::path::PathBuf;
use std::sync::RwLock;
use std::sync::atomic::{AtomicBool, Ordering};

use asterune_runtime::Payload;
use asterune_runtime::instance::DEFAULT_VIEW_DISTANCE;
use serde_json::Value;
#[cfg(test)]
use serde_json::json;

use asterune_player_meta::{ApplicationMetadata, directory_for};

use crate::headset;

mod persistence;

pub const MIN_RENDER_SCALE: f32 = 0.5;

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub enum Quality {
    Low,
    Medium,
    High,
    #[default]
    Ultra,
}

impl Quality {
    fn parse(value: &str) -> Option<Self> {
        match value.trim().to_ascii_lowercase().as_str() {
            "low" | "performance" => Some(Self::Low),
            "medium" | "balanced" => Some(Self::Medium),
            "high" | "quality" => Some(Self::High),
            "ultra" => Some(Self::Ultra),
            _ => None,
        }
    }

    pub fn name(self) -> &'static str {
        match self {
            Self::Low => "low",
            Self::Medium => "medium",
            Self::High => "high",
            Self::Ultra => "ultra",
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::Low => "Performance",
            Self::Medium => "Balanced",
            Self::High => "Quality",
            Self::Ultra => "Ultra",
        }
    }

    pub fn wire(self) -> u8 {
        match self {
            Self::Low => 0,
            Self::Medium => 1,
            Self::High => 2,
            Self::Ultra => 3,
        }
    }

    pub fn profile(self) -> QualityProfile {
        let mut profile = self.desktop_profile();
        if cfg!(any(target_os = "android", target_os = "ios")) {
            profile.dynamic_resolution = true;
            profile.depth_prepass = false;
            if profile.fog_resolution > 1 {
                profile.volumetric_fog = false;
            }
            if profile.cloud_panorama_block > 2 {
                profile.volumetric_clouds = false;
            }
            if self == Self::Low {
                profile.shadows = false;
            }
            if self == Self::Medium {
                profile.shadow_resolution = 1024;
            }
            match self {
                Self::Low => profile.anti_aliasing = AntiAliasing::Fxaa,
                Self::Medium => profile.anti_aliasing = AntiAliasing::Multisample,
                _ => {}
            }
        }
        if cfg!(target_os = "macos") {
            profile.dynamic_resolution = true;
        }
        if headset::active() {
            profile.for_headset();
        }
        profile
    }

    fn desktop_profile(self) -> QualityProfile {
        match self {
            Self::Low => QualityProfile {
                shadows: true,
                shadow_resolution: 2048,
                shadow_distance: 180.0,
                ambient_occlusion: false,
                glow: false,
                environment_refresh_frames: 30,
                particle_limit: 3_000,
                view_share: 0.25,
                texture_anisotropy: 1,
                local_lights: 24,
                light_grid_duty: 16.0,
                water_detail: 1,
                msaa_samples: 2,
                anti_aliasing: AntiAliasing::Temporal,
                sky_samples: 8.0,
                volumetric_clouds: false,
                cloud_steps: 0.0,
                cloud_resolution: 2,
                cloud_panorama_block: 2,
                volumetric_fog: false,
                fog_reach: 0.0,
                fog_resolution: 1,
                depth_prepass: false,
                motion_blur_samples: 0,
                bokeh_step: 1.0,
                contact_shadow_steps: 0,
                occlusion_slices: 0,
                occlusion_steps: 0,
                screen_space_indirect: false,
                reflection_steps: 0,
                reflection_refinement: 0,
                reflection_probe_faces: 1,
                reflection_half_resolution: true,
                reflection_rays: 1,
                reflection_world_fallback: false,
                reflection_heroes: 0,
                soft_local_shadows: false,
                soft_sun_shadows: false,
                parallax_steps: 0,
                terrain_relief: 0.0,
                transmission_taps: 0,
                order_independent_transparency: false,
                triplanar_terrain: false,
                decal_limit: 64,
                gpu_particles: false,
                particle_pool: 0,
                gpu_culling: false,
                mesh_detail: 0.5,
                render_scale: 0.75,
                dynamic_resolution: true,
                dynamic_gi: false,
                gi_rays: 0,
                gi_resolution: 0,
                ray_traced_reflections: false,
            },
            Self::Medium => QualityProfile {
                shadows: true,
                shadow_resolution: 2048,
                shadow_distance: 350.0,
                ambient_occlusion: false,
                glow: true,
                environment_refresh_frames: 12,
                particle_limit: 8_000,
                view_share: 0.45,
                texture_anisotropy: 4,
                local_lights: 96,
                light_grid_duty: 12.0,
                water_detail: 2,
                msaa_samples: 4,
                anti_aliasing: AntiAliasing::Temporal,
                sky_samples: 12.0,
                volumetric_clouds: true,
                cloud_steps: 32.0,
                cloud_resolution: 2,
                cloud_panorama_block: 4,
                volumetric_fog: true,
                fog_reach: 160.0,
                fog_resolution: 2,
                depth_prepass: true,
                motion_blur_samples: 6,
                bokeh_step: 1.0,
                contact_shadow_steps: 0,
                occlusion_slices: 0,
                occlusion_steps: 0,
                screen_space_indirect: false,
                reflection_steps: 0,
                reflection_refinement: 0,
                reflection_probe_faces: 1,
                reflection_half_resolution: true,
                reflection_rays: 1,
                reflection_world_fallback: false,
                reflection_heroes: 0,
                soft_local_shadows: false,
                soft_sun_shadows: false,
                parallax_steps: 8,
                terrain_relief: 0.0,
                transmission_taps: 1,
                order_independent_transparency: false,
                triplanar_terrain: true,
                decal_limit: 256,
                gpu_particles: false,
                particle_pool: 0,
                gpu_culling: false,
                mesh_detail: 0.75,
                render_scale: 1.0,
                dynamic_resolution: false,
                dynamic_gi: true,
                gi_rays: 64,
                gi_resolution: 80,
                ray_traced_reflections: false,
            },
            Self::High => QualityProfile {
                shadows: true,
                shadow_resolution: 2048,
                shadow_distance: 600.0,
                ambient_occlusion: true,
                glow: true,
                environment_refresh_frames: 4,
                particle_limit: 16_384,
                view_share: 1.0,
                texture_anisotropy: 8,
                local_lights: usize::MAX,
                light_grid_duty: 8.0,
                water_detail: 3,
                msaa_samples: 4,
                anti_aliasing: AntiAliasing::Temporal,
                sky_samples: 16.0,
                volumetric_clouds: true,
                cloud_steps: 32.0,
                cloud_resolution: 2,
                cloud_panorama_block: 2,
                volumetric_fog: true,
                fog_reach: 260.0,
                fog_resolution: 1,
                depth_prepass: true,
                motion_blur_samples: 10,
                bokeh_step: 0.75,
                contact_shadow_steps: 8,
                occlusion_slices: 2,
                occlusion_steps: 4,
                screen_space_indirect: true,
                reflection_steps: 16,
                reflection_refinement: 4,
                reflection_probe_faces: 2,
                reflection_half_resolution: true,
                reflection_rays: 1,
                reflection_world_fallback: false,
                reflection_heroes: 0,
                soft_local_shadows: true,
                soft_sun_shadows: true,
                parallax_steps: 16,
                terrain_relief: 0.01,
                transmission_taps: 4,
                order_independent_transparency: true,
                triplanar_terrain: true,
                decal_limit: 512,
                gpu_particles: true,
                particle_pool: 131_072,
                gpu_culling: true,
                mesh_detail: 1.0,
                render_scale: 1.0,
                dynamic_resolution: false,
                dynamic_gi: true,
                gi_rays: 64,
                gi_resolution: 96,
                ray_traced_reflections: true,
            },
            Self::Ultra => QualityProfile {
                shadows: true,
                shadow_resolution: 4096,
                shadow_distance: 900.0,
                ambient_occlusion: true,
                glow: true,
                environment_refresh_frames: 4,
                particle_limit: 32_768,
                view_share: 1.0,
                texture_anisotropy: 16,
                local_lights: usize::MAX,
                light_grid_duty: 4.0,
                water_detail: 3,
                msaa_samples: 4,
                anti_aliasing: AntiAliasing::Temporal,
                sky_samples: 24.0,
                volumetric_clouds: true,
                cloud_steps: 64.0,
                cloud_resolution: 1,
                cloud_panorama_block: 2,
                volumetric_fog: true,
                fog_reach: 400.0,
                fog_resolution: 1,
                depth_prepass: true,
                motion_blur_samples: 16,
                bokeh_step: 0.5,
                contact_shadow_steps: 16,
                occlusion_slices: 3,
                occlusion_steps: 6,
                screen_space_indirect: true,
                reflection_steps: 32,
                reflection_refinement: 6,
                reflection_probe_faces: 3,
                reflection_half_resolution: true,
                reflection_rays: 1,
                reflection_world_fallback: true,
                reflection_heroes: 1,
                soft_local_shadows: true,
                soft_sun_shadows: true,
                parallax_steps: 32,
                terrain_relief: 0.006,
                transmission_taps: 8,
                order_independent_transparency: true,
                triplanar_terrain: true,
                decal_limit: 1024,
                gpu_particles: true,
                particle_pool: 262_144,
                gpu_culling: true,
                mesh_detail: 1.5,
                render_scale: 1.0,
                dynamic_resolution: false,
                dynamic_gi: true,
                gi_rays: 128,
                gi_resolution: 128,
                ray_traced_reflections: true,
            },
        }
    }
}

impl QualityProfile {
    fn for_headset(&mut self) {
        self.motion_blur_samples = 0;
        self.bokeh_step = 1.0;
        self.screen_space_indirect = false;
        self.reflection_steps = 0;
        self.reflection_refinement = 0;
        self.reflection_heroes = 0;
        self.contact_shadow_steps = 0;
        self.occlusion_slices = self.occlusion_slices.min(1);
        self.occlusion_steps = self.occlusion_steps.min(4);
        self.cloud_steps = (self.cloud_steps * 0.5).floor();
        self.fog_reach = self.fog_reach.min(200.0);
        self.environment_refresh_frames = self.environment_refresh_frames.max(8);
        self.parallax_steps = self.parallax_steps.min(8);
        self.terrain_relief = 0.0;
        self.transmission_taps = self.transmission_taps.min(2);
        self.shadow_resolution = self.shadow_resolution.min(2048);
        self.mesh_detail = self.mesh_detail.min(1.0);
        self.gi_rays = self.gi_rays.min(64);
        self.gi_resolution = self.gi_resolution.min(64);
        self.ray_traced_reflections = false;
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct QualityProfile {
    pub shadows: bool,
    pub shadow_resolution: u32,
    pub shadow_distance: f32,
    pub ambient_occlusion: bool,
    pub glow: bool,
    pub environment_refresh_frames: u32,
    pub particle_limit: usize,
    pub view_share: f32,
    pub texture_anisotropy: u16,
    pub local_lights: usize,
    pub light_grid_duty: f64,
    pub water_detail: usize,
    pub msaa_samples: u32,
    pub anti_aliasing: AntiAliasing,
    pub sky_samples: f32,
    pub volumetric_clouds: bool,
    pub cloud_steps: f32,
    pub cloud_resolution: u32,
    pub cloud_panorama_block: u32,
    pub volumetric_fog: bool,
    pub fog_reach: f32,
    pub fog_resolution: u32,
    pub depth_prepass: bool,
    pub motion_blur_samples: u32,
    pub bokeh_step: f32,
    pub contact_shadow_steps: u32,
    pub occlusion_slices: u32,
    pub occlusion_steps: u32,
    pub screen_space_indirect: bool,
    pub reflection_steps: u32,
    pub reflection_refinement: u32,
    pub reflection_probe_faces: u32,
    pub reflection_half_resolution: bool,
    pub reflection_rays: u32,
    pub reflection_world_fallback: bool,
    pub reflection_heroes: u32,
    pub soft_local_shadows: bool,
    pub soft_sun_shadows: bool,
    pub parallax_steps: u32,
    pub terrain_relief: f32,
    pub transmission_taps: u32,
    pub order_independent_transparency: bool,
    pub triplanar_terrain: bool,
    pub decal_limit: u32,
    pub gpu_particles: bool,
    pub particle_pool: u32,
    pub gpu_culling: bool,
    pub mesh_detail: f32,
    pub render_scale: f32,
    pub dynamic_resolution: bool,
    pub dynamic_gi: bool,
    pub gi_rays: u32,
    pub gi_resolution: u32,
    pub ray_traced_reflections: bool,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum AntiAliasing {
    Temporal,
    TemporalMultisample,
    Multisample,
    /// Jimenez et al.'s subpixel morphological anti-aliasing, alone
    /// (`render/post/smaa.rs`).
    Smaa,
    SmaaT2x,
    Fxaa,
    Off,
}

impl AntiAliasing {
    fn for_view(self, headset: bool) -> Self {
        if headset && self.jitters() {
            Self::Multisample
        } else {
            self
        }
    }

    fn parse(value: &str) -> Option<Self> {
        match value.trim().to_ascii_lowercase().as_str() {
            "taa" | "temporal" => Some(Self::Temporal),
            "msaa_taa" | "msaa+taa" | "taa_msaa" => Some(Self::TemporalMultisample),
            "msaa" | "multisample" => Some(Self::Multisample),
            "smaa" => Some(Self::Smaa),
            "smaa_t2x" | "t2x" => Some(Self::SmaaT2x),
            "fxaa" | "fast" => Some(Self::Fxaa),
            "off" | "none" => Some(Self::Off),
            _ => None,
        }
    }

    pub fn name(self) -> &'static str {
        match self {
            Self::Temporal => "taa",
            Self::TemporalMultisample => "msaa_taa",
            Self::Multisample => "msaa",
            Self::Smaa => "smaa",
            Self::SmaaT2x => "smaa_t2x",
            Self::Fxaa => "fxaa",
            Self::Off => "off",
        }
    }

    pub fn wire(self) -> u8 {
        match self {
            Self::Off => 0,
            Self::Fxaa => 1,
            Self::Multisample => 2,
            Self::Temporal => 3,
            Self::Smaa => 4,
            Self::SmaaT2x => 5,
            Self::TemporalMultisample => 6,
        }
    }

    pub fn multisampled(self) -> bool {
        matches!(self, Self::Multisample | Self::TemporalMultisample)
    }

    pub fn temporal(self) -> bool {
        matches!(self, Self::Temporal | Self::TemporalMultisample)
    }

    pub fn smaa(self) -> Option<bool> {
        match self {
            Self::Smaa => Some(false),
            Self::SmaaT2x => Some(true),
            _ => None,
        }
    }

    pub fn jitters(self) -> bool {
        self.temporal() || self == Self::SmaaT2x
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum CloudQuality {
    Off,
    Low,
    Medium,
    High,
    Ultra,
}

impl CloudQuality {
    fn parse(value: &str) -> Option<Self> {
        match value.trim().to_ascii_lowercase().as_str() {
            "off" => Some(Self::Off),
            "low" => Some(Self::Low),
            "medium" => Some(Self::Medium),
            "high" => Some(Self::High),
            "ultra" => Some(Self::Ultra),
            _ => None,
        }
    }

    pub fn name(self) -> &'static str {
        match self {
            Self::Off => "off",
            Self::Low => "low",
            Self::Medium => "medium",
            Self::High => "high",
            Self::Ultra => "ultra",
        }
    }

    fn apply(self, profile: &mut QualityProfile) {
        let (steps, resolution, panorama_block) = match self {
            Self::Off => {
                profile.volumetric_clouds = false;
                profile.cloud_steps = 0.0;
                return;
            }
            Self::Low => (24.0, 2, 4),
            Self::Medium => (32.0, 2, 2),
            Self::High => (64.0, 2, 2),
            Self::Ultra => (64.0, 1, 2),
        };
        profile.volumetric_clouds = true;
        profile.cloud_steps = steps;
        profile.cloud_resolution = resolution;
        profile.cloud_panorama_block = panorama_block;
    }
}

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub enum VsyncMode {
    #[default]
    Fifo,
    Adaptive,
    Mailbox,
}

impl VsyncMode {
    fn parse(value: &str) -> Option<Self> {
        match value.trim().to_ascii_lowercase().as_str() {
            "fifo" | "on" => Some(Self::Fifo),
            "adaptive" | "relaxed" => Some(Self::Adaptive),
            "mailbox" => Some(Self::Mailbox),
            _ => None,
        }
    }

    pub fn name(self) -> &'static str {
        match self {
            Self::Fifo => "fifo",
            Self::Adaptive => "adaptive",
            Self::Mailbox => "mailbox",
        }
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Upscaler {
    /// Temporally, with the anti-aliasing's history (TAA's resolve): the
    /// sharpest, at TAA's cost.
    Temporal,
    /// One frame at a time (`render/post/upscale.rs`), with an
    /// anti-aliasing that keeps no history (SMAA in place of TAA).
    Spatial,
}

impl Upscaler {
    fn parse(value: &str) -> Option<Self> {
        match value.trim().to_ascii_lowercase().as_str() {
            "temporal" | "taau" => Some(Self::Temporal),
            "spatial" => Some(Self::Spatial),
            _ => None,
        }
    }

    pub fn name(self) -> &'static str {
        match self {
            Self::Temporal => "temporal",
            Self::Spatial => "spatial",
        }
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum ReflectionQuality {
    Low,
    Medium,
    High,
    Ultra,
}

impl ReflectionQuality {
    fn parse(value: &str) -> Option<Self> {
        match value.trim().to_ascii_lowercase().as_str() {
            "low" => Some(Self::Low),
            "medium" => Some(Self::Medium),
            "high" => Some(Self::High),
            "ultra" => Some(Self::Ultra),
            _ => None,
        }
    }

    pub fn name(self) -> &'static str {
        match self {
            Self::Low => "low",
            Self::Medium => "medium",
            Self::High => "high",
            Self::Ultra => "ultra",
        }
    }

    fn apply(self, profile: &mut QualityProfile) {
        let (steps, refinement, half, rays, fallback, heroes) = match self {
            Self::Low => (0, 0, true, 1, false, 0),
            Self::Medium => (16, 4, true, 1, false, 0),
            Self::High => (32, 6, true, 1, true, 1),
            Self::Ultra => (32, 6, false, 2, true, 3),
        };
        profile.reflection_steps = steps;
        profile.reflection_refinement = refinement;
        profile.reflection_half_resolution = half;
        profile.reflection_rays = rays;
        profile.reflection_world_fallback = fallback;
        profile.reflection_heroes = heroes;
        if heroes > 0 {
            profile.reflection_probe_faces = profile.reflection_probe_faces.max(1);
        }
    }
}

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub enum ColorMode {
    #[default]
    None,
    Protanopia,
    Deuteranopia,
    Tritanopia,
}

impl ColorMode {
    fn parse(value: &str) -> Option<Self> {
        match value.trim().to_ascii_lowercase().as_str() {
            "none" | "off" => Some(Self::None),
            "protanopia" => Some(Self::Protanopia),
            "deuteranopia" => Some(Self::Deuteranopia),
            "tritanopia" => Some(Self::Tritanopia),
            _ => None,
        }
    }

    pub fn name(self) -> &'static str {
        match self {
            Self::None => "none",
            Self::Protanopia => "protanopia",
            Self::Deuteranopia => "deuteranopia",
            Self::Tritanopia => "tritanopia",
        }
    }

    pub fn as_index(self) -> f32 {
        match self {
            Self::None => 0.0,
            Self::Protanopia => 1.0,
            Self::Deuteranopia => 2.0,
            Self::Tritanopia => 3.0,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ClientSettings {
    pub quality: Quality,
    pub vsync: bool,
    pub frame_cap: Option<u32>,
    pub volume: f32,
    pub mute_when_unfocused: bool,
    pub sensitivity: f32,
    pub invert_y: bool,
    pub ui_scale: f32,
    pub high_contrast: bool,
    pub reduce_motion: bool,
    pub focus_ring_always: bool,
    pub color_mode: ColorMode,
    pub anti_aliasing: Option<AntiAliasing>,
    pub render_scale: Option<f32>,
    pub dynamic_resolution: Option<bool>,
    pub cloud_quality: Option<CloudQuality>,
    pub ray_tracing: Option<bool>,
    pub reflection_quality: Option<ReflectionQuality>,
    pub shadows: Option<bool>,
    pub ambient_occlusion: Option<bool>,
    pub indirect_light: Option<bool>,
    pub global_illumination: Option<bool>,
    pub volumetric_fog: Option<bool>,
    pub glow: Option<bool>,
    pub msaa_samples: Option<u32>,
    pub vsync_mode: VsyncMode,
    /// The player's upscaler, or `None` for the anti-aliasing's own.
    pub upscaler: Option<Upscaler>,
}

impl Default for ClientSettings {
    fn default() -> Self {
        Self {
            quality: if cfg!(any(target_os = "android", target_os = "ios")) {
                Quality::Medium
            } else {
                Quality::Ultra
            },
            vsync: true,
            frame_cap: Some(144),
            volume: 0.8,
            mute_when_unfocused: true,
            sensitivity: 0.5,
            invert_y: false,
            ui_scale: 1.0,
            high_contrast: false,
            reduce_motion: false,
            focus_ring_always: false,
            color_mode: ColorMode::None,
            anti_aliasing: None,
            render_scale: None,
            dynamic_resolution: None,
            cloud_quality: None,
            ray_tracing: None,
            reflection_quality: None,
            shadows: None,
            ambient_occlusion: None,
            indirect_light: None,
            global_illumination: None,
            volumetric_fog: None,
            glow: None,
            msaa_samples: None,
            vsync_mode: VsyncMode::Fifo,
            upscaler: None,
        }
    }
}

impl ClientSettings {
    fn from_store(store: &BTreeMap<String, Value>) -> Self {
        let mut settings = Self::default();
        let text = |key: &str| store.text(key);
        let flag = |key: &str| store.boolean(key);
        let number = |key: &str| store.float(key);
        if let Some(quality) = text("quality").and_then(Quality::parse) {
            settings.quality = quality;
        }
        if let Some(vsync) = flag("vsync") {
            settings.vsync = vsync;
        }
        if let Some(cap) = text("frameCap") {
            settings.frame_cap = cap.parse::<u32>().ok().filter(|cap| *cap >= 10);
        }
        if let Some(volume) = number("volume") {
            settings.volume = volume.clamp(0.0, 1.0);
        }
        if let Some(mute) = flag("muteWhenUnfocused") {
            settings.mute_when_unfocused = mute;
        }
        if let Some(sensitivity) = number("sensitivity") {
            settings.sensitivity = sensitivity.clamp(0.05, 4.0);
        }
        if let Some(invert) = flag("invertY") {
            settings.invert_y = invert;
        }
        if let Some(scale) = number("uiScale") {
            settings.ui_scale = scale.clamp(0.5, 2.0);
        }
        if let Some(contrast) = flag("highContrast") {
            settings.high_contrast = contrast;
        }
        if let Some(reduce) = flag("reduceMotion") {
            settings.reduce_motion = reduce;
        }
        if let Some(ring) = text("focusRing") {
            settings.focus_ring_always = ring == "always";
        }
        if let Some(mode) = text("colorMode").and_then(ColorMode::parse) {
            settings.color_mode = mode;
        }
        settings.anti_aliasing = text("antiAliasing").and_then(AntiAliasing::parse);
        settings.cloud_quality = text("cloudQuality").and_then(CloudQuality::parse);
        settings.render_scale = text("renderScale")
            .and_then(|scale| scale.trim().trim_end_matches('%').parse::<f32>().ok())
            .map(|percent| (percent / 100.0).clamp(MIN_RENDER_SCALE, 1.0));
        settings.dynamic_resolution = text("dynamicResolution").and_then(|value| match value {
            "on" => Some(true),
            "off" => Some(false),
            _ => None,
        });
        settings.reflection_quality = text("reflectionQuality").and_then(ReflectionQuality::parse);
        settings.ray_tracing = text("rayTracing").and_then(|value| match value {
            "on" => Some(true),
            "off" => Some(false),
            _ => None,
        });
        let switch = |key: &str| {
            text(key).and_then(|value| match value.trim() {
                "on" => Some(true),
                "off" => Some(false),
                _ => None,
            })
        };
        settings.shadows = switch("shadows");
        settings.ambient_occlusion = switch("ambientOcclusion");
        settings.indirect_light = switch("indirectLight");
        settings.global_illumination = switch("globalIllumination");
        settings.volumetric_fog = switch("volumetricFog");
        settings.glow = switch("glow");
        settings.msaa_samples = text("msaaSamples")
            .and_then(|samples| samples.trim().parse::<u32>().ok())
            .filter(|samples| matches!(samples, 2 | 4 | 8));
        settings.vsync_mode = text("vsyncMode")
            .and_then(VsyncMode::parse)
            .unwrap_or_default();
        settings.upscaler = text("upscaler").and_then(Upscaler::parse);
        settings
    }

    pub fn profile(&self) -> QualityProfile {
        self.profile_on(RAY_TRACES_IN_SOFTWARE.load(Ordering::Relaxed))
    }

    fn profile_on(&self, ray_traces_in_software: bool) -> QualityProfile {
        let mut profile = self.quality.profile();
        if let Some(clouds) = self.cloud_quality {
            clouds.apply(&mut profile);
            if headset::active() {
                profile.cloud_steps = (profile.cloud_steps * 0.5).floor();
            }
        }
        if let Some(reflections) = self.reflection_quality
            && !headset::active()
        {
            reflections.apply(&mut profile);
        }
        if ray_traces_in_software {
            profile.ray_traced_reflections = false;
        }
        if let Some(ray_tracing) = self.ray_tracing {
            profile.ray_traced_reflections = ray_tracing && !headset::active();
        }
        if let Some(shadows) = self.shadows {
            profile.shadows = shadows;
        }
        if let Some(occlusion) = self.ambient_occlusion {
            profile.ambient_occlusion = occlusion;
        }
        if let Some(indirect) = self.indirect_light {
            profile.screen_space_indirect = indirect;
            if indirect {
                profile.ambient_occlusion |= self.ambient_occlusion.is_none();
            }
        }
        if let Some(gi) = self.global_illumination {
            profile.dynamic_gi = gi;
            if gi && profile.gi_rays == 0 {
                let ultra = Quality::Ultra.desktop_profile();
                profile.gi_rays = ultra.gi_rays;
                profile.gi_resolution = profile.gi_resolution.max(32);
            }
        }
        if let Some(fog) = self.volumetric_fog {
            profile.volumetric_fog = fog;
            if fog && profile.fog_reach <= 0.0 {
                profile.fog_reach = Quality::High.desktop_profile().fog_reach;
            }
            profile.fog_resolution = profile.fog_resolution.max(1);
        }
        if let Some(glow) = self.glow {
            profile.glow = glow;
        }
        if let Some(samples) = self.msaa_samples {
            profile.msaa_samples = samples;
        }
        profile
    }

    pub fn anti_aliasing(&self) -> AntiAliasing {
        asterune_env::ANTI_ALIASING
            .string()
            .and_then(|value| AntiAliasing::parse(&value))
            .or_else(|| headset::active().then_some(AntiAliasing::Multisample))
            .unwrap_or_else(|| {
                self.upscaled_with(self.anti_aliasing.unwrap_or(self.profile().anti_aliasing))
            })
            .for_view(headset::active())
    }

    /// `method`, as the player's upscaler wants it: a spatial upscaler
    /// takes an anti-aliasing without history, a temporal one TAA.
    fn upscaled_with(&self, method: AntiAliasing) -> AntiAliasing {
        match (self.upscaler, method) {
            (Some(Upscaler::Spatial), AntiAliasing::Temporal | AntiAliasing::SmaaT2x) => {
                AntiAliasing::Smaa
            }
            (Some(Upscaler::Spatial), AntiAliasing::TemporalMultisample) => {
                AntiAliasing::Multisample
            }
            (
                Some(Upscaler::Temporal),
                AntiAliasing::Smaa | AntiAliasing::Fxaa | AntiAliasing::Off,
            ) => AntiAliasing::Temporal,
            (Some(Upscaler::Temporal), AntiAliasing::Multisample) => {
                AntiAliasing::TemporalMultisample
            }
            _ => method,
        }
    }

    pub fn render_scale(&self) -> f32 {
        asterune_env::RENDER_SCALE
            .parse::<f32>()
            .or(self.render_scale)
            .unwrap_or(self.profile().render_scale)
            .clamp(MIN_RENDER_SCALE, 1.0)
    }

    pub fn dynamic_resolution(&self) -> bool {
        self.asked_dynamic_resolution()
            .unwrap_or(self.profile().dynamic_resolution)
    }

    pub(crate) fn asked_dynamic_resolution(&self) -> Option<bool> {
        match asterune_env::DYNAMIC_RESOLUTION
            .string()
            .as_deref()
            .map(str::trim)
        {
            Some("on") | Some("1") => Some(true),
            Some("off") | Some("0") => Some(false),
            _ => self.dynamic_resolution,
        }
    }

    pub fn frame_interval(&self) -> Option<asterune_platform::time::Duration> {
        if self.vsync {
            return None;
        }
        self.frame_cap.map(|cap| {
            asterune_platform::time::Duration::from_secs_f64(1.0 / f64::from(cap.max(10)))
        })
    }
}

struct SettingsState {
    store: BTreeMap<String, Value>,
    resolved: ClientSettings,
    writer: Option<persistence::SettingsWriter>,
}

fn state() -> &'static RwLock<SettingsState> {
    static STATE: std::sync::OnceLock<RwLock<SettingsState>> = std::sync::OnceLock::new();
    STATE.get_or_init(|| {
        let store = read_store();
        let resolved = ClientSettings::from_store(&store);
        RwLock::new(SettingsState {
            store,
            resolved,
            writer: None,
        })
    })
}

static RAY_TRACES_IN_SOFTWARE: AtomicBool = AtomicBool::new(false);

pub(crate) fn set_ray_traces_in_software(software: bool) {
    RAY_TRACES_IN_SOFTWARE.store(software, Ordering::Relaxed);
}

pub fn current() -> ClientSettings {
    state().read().map_or_else(
        |poisoned| poisoned.into_inner().resolved,
        |state| state.resolved,
    )
}

pub fn stored_json() -> String {
    let state = state().read();
    let store = match &state {
        Ok(state) => &state.store,
        Err(poisoned) => &poisoned.get_ref().store,
    };
    serde_json::to_string(store).unwrap_or_else(|_| "{}".into())
}

pub mod player {
    use serde_json::Value;

    pub fn store(name: &str, value: Value) -> bool {
        super::store(name, value).is_some()
    }

    pub fn store_deferred(name: &str, value: Value) -> bool {
        super::store_with_persistence(name, value, true).is_some()
    }

    pub fn stored(name: &str) -> Option<Value> {
        let state = super::state().read().unwrap_or_else(|p| p.into_inner());
        state.store.get(name).cloned()
    }

    pub fn flush() {
        let state = super::state().read().unwrap_or_else(|p| p.into_inner());
        if let Some(writer) = &state.writer {
            writer.flush();
        }
    }

    pub fn resolved() -> Value {
        let mut resolved = describe(super::current());
        let state = super::state().read().unwrap_or_else(|p| p.into_inner());
        if let Value::Object(fields) = &mut resolved {
            for (name, value) in &state.store {
                fields.entry(name.clone()).or_insert_with(|| value.clone());
            }
        }
        resolved
    }

    pub fn defaults() -> Value {
        describe(super::ClientSettings::from_store(
            &std::collections::BTreeMap::new(),
        ))
    }

    fn switch(value: Option<bool>) -> &'static str {
        value.map_or("auto", |on| if on { "on" } else { "off" })
    }

    fn describe(settings: super::ClientSettings) -> Value {
        serde_json::json!({
            "quality": settings.quality.name(),
            "vsync": settings.vsync,
            "frameCap": settings.frame_cap.map_or("none".to_owned(), |cap| cap.to_string()),
            "volume": settings.volume,
            "muteWhenUnfocused": settings.mute_when_unfocused,
            "sensitivity": settings.sensitivity,
            "invertY": settings.invert_y,
            "uiScale": settings.ui_scale,
            "highContrast": settings.high_contrast,
            "reduceMotion": settings.reduce_motion,
            "focusRing": if settings.focus_ring_always { "always" } else { "keyboard" },
            "colorMode": settings.color_mode.name(),
            "antiAliasing": settings.anti_aliasing.map_or("auto", super::AntiAliasing::name),
            "renderScale": settings.render_scale.map_or("auto".to_owned(), |scale| format!("{}", (scale * 100.0).round())),
            "dynamicResolution": settings.dynamic_resolution.map_or("auto", |on| if on { "on" } else { "off" }),
            "cloudQuality": settings.cloud_quality.map_or("auto", super::CloudQuality::name),
            "rayTracing": settings.ray_tracing.map_or("auto", |on| if on { "on" } else { "off" }),
            "reflectionQuality": settings.reflection_quality.map_or("auto", super::ReflectionQuality::name),
            "shadows": switch(settings.shadows),
            "ambientOcclusion": switch(settings.ambient_occlusion),
            "indirectLight": switch(settings.indirect_light),
            "globalIllumination": switch(settings.global_illumination),
            "volumetricFog": switch(settings.volumetric_fog),
            "glow": switch(settings.glow),
            "msaaSamples": settings.msaa_samples.map_or("auto".to_owned(), |samples| samples.to_string()),
            "vsyncMode": settings.vsync_mode.name(),
            "upscaler": settings.upscaler.map_or("auto", super::Upscaler::name),
        })
    }
}

pub fn store(name: &str, value: Value) -> Option<ClientSettings> {
    store_with_persistence(name, value, false)
}

fn store_with_persistence(name: &str, value: Value, deferred: bool) -> Option<ClientSettings> {
    let mut state = match state().write() {
        Ok(state) => state,
        Err(poisoned) => poisoned.into_inner(),
    };
    if state.store.get(name) == Some(&value) {
        return None;
    }
    if !deferred && let Some(writer) = &state.writer {
        writer.flush();
    }
    state.store.insert(name.to_string(), value);
    state.resolved = ClientSettings::from_store(&state.store);
    let resolved = state.resolved;
    if let Some(path) = settings_path() {
        if deferred {
            let snapshot = state.store.clone();
            state
                .writer
                .get_or_insert_with(persistence::SettingsWriter::new)
                .queue(path, snapshot);
        } else {
            write_store_at(&path, &state.store);
        }
    }
    Some(resolved)
}

static APPLICATION: std::sync::OnceLock<ApplicationMetadata> = std::sync::OnceLock::new();

pub fn set_application(application: ApplicationMetadata) {
    let _ = APPLICATION.set(application);
}

pub fn application() -> Option<ApplicationMetadata> {
    APPLICATION.get().cloned()
}

pub fn application_directory() -> Option<PathBuf> {
    let application = APPLICATION
        .get()
        .cloned()
        .unwrap_or_else(ApplicationMetadata::asterune_client);
    directory_for(&application)
}

fn settings_path() -> Option<PathBuf> {
    if let Some(path) = asterune_env::SETTINGS_PATH.os() {
        let path = PathBuf::from(path);
        return (!path.as_os_str().is_empty()).then_some(path);
    }
    if cfg!(any(test, feature = "test-support")) {
        return None;
    }
    Some(application_directory()?.join("settings.json"))
}

fn read_store() -> BTreeMap<String, Value> {
    let Some(path) = settings_path() else {
        return BTreeMap::new();
    };
    let Ok(contents) = asterune_platform::fs::read_to_string(&path) else {
        return BTreeMap::new();
    };
    match serde_json::from_str::<BTreeMap<String, Value>>(&contents) {
        Ok(store) => store,
        Err(error) => {
            tracing::warn!(
                "Settings file {} is unreadable; using defaults: {error}",
                path.display()
            );
            BTreeMap::new()
        }
    }
}

fn write_store_at(path: &std::path::Path, store: &BTreeMap<String, Value>) {
    if let Some(parent) = path.parent()
        && let Err(error) = asterune_platform::fs::create_dir_all(parent)
    {
        tracing::error!("Cannot create {}: {error}", parent.display());
        return;
    }
    let contents = serde_json::to_string_pretty(store).unwrap_or_else(|_| "{}".into());
    let written = asterune_fs::atomic::Options::default()
        .sync(false)
        .write(path, contents.as_bytes());
    if let Err(error) = written {
        tracing::error!("Cannot replace {}: {error}", path.display());
    }
}

#[cfg(test)]
pub(crate) struct TestQuality {
    before: Option<Value>,
    _lease: crate::render::gpu_lease::GpuLease,
}

#[cfg(test)]
impl TestQuality {
    pub(crate) fn new(name: &str) -> Self {
        let _lease = crate::render::gpu_lease::GpuLease::acquire();
        let before = player::stored("quality");
        let quality = Self { before, _lease };
        quality.set(name);
        quality
    }

    pub(crate) fn set(&self, name: &str) {
        store("quality", Value::from(name));
    }
}

#[cfg(test)]
impl Drop for TestQuality {
    fn drop(&mut self) {
        let mut state = state().write().unwrap_or_else(|p| p.into_inner());
        match self.before.take() {
            Some(before) => state.store.insert("quality".into(), before),
            None => state.store.remove("quality"),
        };
        state.resolved = ClientSettings::from_store(&state.store);
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn schema_player_settings_match_client_settings() {
        use asterune_runtime::project_settings::SCHEMA;
        let defaults = super::player::defaults();
        let mut client: Vec<&str> = defaults
            .as_object()
            .unwrap()
            .keys()
            .map(String::as_str)
            .collect();
        for key in &client {
            assert!(
                SCHEMA.iter().any(|spec| spec.user && spec.store == *key),
                "the client resolves {key}, which the schema does not declare"
            );
        }
        client.sort_unstable();
        let resolved = {
            let mut layers = asterune_runtime::project_settings::SettingsLayers::default();
            layers.read_client_store(&defaults);
            layers.resolve(asterune_runtime::project_settings::Platform::Desktop)
        };
        let engine = asterune_runtime::project_settings::SettingsLayers::default()
            .resolve(asterune_runtime::project_settings::Platform::Desktop);
        let same = |value: &asterune_runtime::reflection::Variant| match value {
            asterune_runtime::reflection::Variant::Float(number) => {
                asterune_runtime::reflection::Variant::Float(f64::from(*number as f32))
            }
            other => other.clone(),
        };
        for (index, spec) in SCHEMA.iter().enumerate().filter(|(_, spec)| spec.user) {
            assert_eq!(
                same(resolved.value(index)),
                same(engine.value(index)),
                "{} defaults differently in the schema and the client",
                spec.id
            );
        }
    }

    #[test]
    fn temporal_history_is_never_shared_between_headset_eyes() {
        use super::AntiAliasing::*;
        for mode in [Temporal, TemporalMultisample, SmaaT2x] {
            assert_eq!(mode.for_view(true), Multisample);
            assert_eq!(mode.for_view(false), mode);
        }
        for mode in [Multisample, Smaa, Fxaa, Off] {
            assert_eq!(mode.for_view(true), mode);
        }
    }

    #[test]
    fn anti_aliasing_names_and_values_round_trip() {
        use super::AntiAliasing::*;
        let all = [
            Temporal,
            TemporalMultisample,
            Multisample,
            Smaa,
            SmaaT2x,
            Fxaa,
            Off,
        ];
        for mode in all {
            assert_eq!(super::AntiAliasing::parse(mode.name()), Some(mode));
            let (name, value) = asterune_core_types::enums::ANTI_ALIASING_METHODS
                .iter()
                .find(|(_, value)| *value == u32::from(mode.wire()))
                .unwrap_or_else(|| panic!("{mode:?} has no Enum.AntiAliasing item"));
            assert_eq!(u32::from(mode.wire()), *value, "{name}");
        }
        assert_eq!(
            asterune_core_types::enums::ANTI_ALIASING_METHODS.len(),
            all.len()
        );
    }
    #[test]
    fn effect_switches_override_preset() {
        use super::{AntiAliasing, ClientSettings, Quality, VsyncMode};
        use serde_json::Value;
        use std::collections::BTreeMap;
        let settings = |pairs: &[(&str, &str)]| {
            let store: BTreeMap<String, Value> = pairs
                .iter()
                .map(|(name, value)| ((*name).to_owned(), Value::from(*value)))
                .collect();
            ClientSettings::from_store(&store)
        };
        let low = Quality::Low.desktop_profile();
        assert!(!low.ambient_occlusion && !low.glow && !low.dynamic_gi && !low.volumetric_fog);
        let raised = settings(&[
            ("quality", "low"),
            ("ambientOcclusion", "on"),
            ("glow", "on"),
            ("globalIllumination", "on"),
            ("volumetricFog", "on"),
            ("msaaSamples", "8"),
        ])
        .profile();
        assert!(
            raised.ambient_occlusion && raised.glow && raised.dynamic_gi && raised.volumetric_fog
        );
        assert!(raised.gi_rays > 0, "GI turned on traces rays");
        assert!(raised.fog_reach > 0.0, "fog turned on reaches somewhere");
        assert_eq!(raised.msaa_samples, 8);
        let lowered = settings(&[
            ("quality", "ultra"),
            ("shadows", "off"),
            ("indirectLight", "off"),
        ])
        .profile();
        assert!(!lowered.shadows && !lowered.screen_space_indirect);
        let auto = settings(&[
            ("quality", "high"),
            ("shadows", "auto"),
            ("msaaSamples", "3"),
        ]);
        assert_eq!(
            auto.profile(),
            Quality::High.profile(),
            "auto and nonsense keep the preset"
        );

        assert_eq!(
            settings(&[("vsyncMode", "mailbox")]).vsync_mode,
            VsyncMode::Mailbox
        );
        assert_eq!(
            settings(&[("vsyncMode", "adaptive")]).vsync_mode,
            VsyncMode::Adaptive
        );
        assert_eq!(settings(&[]).vsync_mode, VsyncMode::Fifo);

        let spatial = settings(&[("antiAliasing", "taa"), ("upscaler", "spatial")]);
        assert_eq!(
            spatial.upscaled_with(AntiAliasing::Temporal),
            AntiAliasing::Smaa
        );
        assert_eq!(
            spatial.upscaled_with(AntiAliasing::Fxaa),
            AntiAliasing::Fxaa
        );
        let temporal = settings(&[("upscaler", "temporal")]);
        assert_eq!(
            temporal.upscaled_with(AntiAliasing::Fxaa),
            AntiAliasing::Temporal
        );
        assert_eq!(
            temporal.upscaled_with(AntiAliasing::Multisample),
            AntiAliasing::TemporalMultisample
        );
    }

    #[test]
    fn cloud_quality_overrides_preset() {
        use super::{ClientSettings, Quality};
        use serde_json::Value;
        use std::collections::BTreeMap;
        let settings = |quality: &str, clouds: &str| {
            let store = BTreeMap::from([
                ("quality".to_owned(), Value::from(quality)),
                ("cloudQuality".to_owned(), Value::from(clouds)),
            ]);
            ClientSettings::from_store(&store)
        };
        let ultra = settings("ultra", "auto");
        assert_eq!(ultra.cloud_quality, None);
        assert_eq!(ultra.profile(), Quality::Ultra.profile());
        assert_eq!(
            ultra.profile().cloud_resolution,
            1,
            "Ultra marches every pixel"
        );
        assert_eq!(Quality::High.profile().cloud_resolution, 2);

        let lowered = settings("ultra", "high").profile();
        assert!(lowered.volumetric_clouds);
        assert_eq!((lowered.cloud_steps, lowered.cloud_resolution), (64.0, 2));
        assert_eq!(
            lowered.shadow_resolution,
            Quality::Ultra.profile().shadow_resolution
        );

        let raised = settings("medium", "ultra").profile();
        assert!(
            raised.volumetric_clouds,
            "a cheaper preset can still have them"
        );
        assert_eq!(raised.cloud_resolution, 1);

        assert!(!settings("ultra", "off").profile().volumetric_clouds);
        let medium = Quality::Medium.profile();
        assert_eq!(
            (
                medium.volumetric_clouds,
                medium.cloud_steps,
                medium.cloud_panorama_block
            ),
            (true, 32.0, 4),
            "Medium draws volumetric clouds"
        );
        assert_eq!(settings("ultra", "bogus").cloud_quality, None);
    }

    #[test]
    fn ray_tracing_overrides_preset() {
        use super::{ClientSettings, Quality};
        use serde_json::Value;
        use std::collections::BTreeMap;
        let settings = |quality: &str, choice: &str| {
            let store = BTreeMap::from([
                ("quality".to_owned(), Value::from(quality)),
                ("rayTracing".to_owned(), Value::from(choice)),
            ]);
            ClientSettings::from_store(&store)
        };
        assert!(Quality::Ultra.profile().ray_traced_reflections);
        assert!(Quality::High.profile().ray_traced_reflections);
        assert!(!Quality::Medium.profile().ray_traced_reflections);
        assert_eq!(settings("ultra", "auto").ray_tracing, None);
        assert!(settings("ultra", "auto").profile().ray_traced_reflections);
        assert!(!settings("ultra", "off").profile().ray_traced_reflections);
        assert!(settings("medium", "on").profile().ray_traced_reflections);
        assert_eq!(settings("ultra", "bogus").ray_tracing, None);
        assert!(
            !settings("ultra", "auto")
                .profile_on(true)
                .ray_traced_reflections
        );
        assert!(
            settings("ultra", "on")
                .profile_on(true)
                .ray_traced_reflections
        );
    }

    use super::*;

    #[test]
    fn quality_preset_read_and_unknown_keys_kept() {
        let mut store = BTreeMap::new();
        store.insert("quality".into(), json!("low"));
        store.insert("weather".into(), json!("rain"));
        let settings = ClientSettings::from_store(&store);
        assert_eq!(settings.quality, Quality::Low);
        assert_eq!(settings.profile(), Quality::Low.profile());
        assert_eq!(store.get("weather"), Some(&json!("rain")));
    }

    #[cfg(not(any(target_os = "android", target_os = "ios")))]
    #[test]
    fn every_desktop_preset_casts_sun_shadows() {
        for quality in [Quality::Low, Quality::Medium, Quality::High, Quality::Ultra] {
            let profile = quality.profile();
            assert!(profile.shadows, "{quality:?} lets sunlight through roofs");
            assert!(
                profile.shadow_resolution >= 1024,
                "{quality:?}'s map is too coarse"
            );
        }
    }

    #[test]
    fn high_density_displays_default_to_dynamic_resolution() {
        let dense = cfg!(any(
            target_os = "macos",
            target_os = "android",
            target_os = "ios"
        ));
        let mut settings = ClientSettings::default();
        assert_eq!(settings.dynamic_resolution(), dense);
        settings.dynamic_resolution = Some(!dense);
        assert_eq!(settings.dynamic_resolution(), !dense);
    }

    #[test]
    fn frame_cap_requires_vsync_off() {
        let mut store = BTreeMap::new();
        store.insert("frameCap".into(), json!("60"));
        store.insert("vsync".into(), json!(true));
        assert_eq!(ClientSettings::from_store(&store).frame_interval(), None);
        store.insert("vsync".into(), json!(false));
        let interval = ClientSettings::from_store(&store).frame_interval();
        assert_eq!(
            interval,
            Some(asterune_platform::time::Duration::from_secs_f64(1.0 / 60.0))
        );
    }

    #[test]
    fn invalid_frame_cap_is_unlimited() {
        for cap in ["none", "", "0"] {
            let mut store = BTreeMap::new();
            store.insert("vsync".into(), json!(false));
            store.insert("frameCap".into(), json!(cap));
            assert_eq!(ClientSettings::from_store(&store).frame_interval(), None);
        }
    }

    #[test]
    fn settings_values_clamped() {
        let mut store = BTreeMap::new();
        store.insert("volume".into(), json!(4.0));
        store.insert("sensitivity".into(), json!(-1.0));
        store.insert("uiScale".into(), json!(11.0));
        let settings = ClientSettings::from_store(&store);
        assert_eq!(settings.volume, 1.0);
        assert_eq!(settings.sensitivity, 0.05);
        assert_eq!(settings.ui_scale, 2.0);
    }
}

pub const ALWAYS_DRAWN: f32 = 140.0;

impl QualityProfile {
    pub fn draw_distance(&self, view_distance: f32) -> f32 {
        let view_distance = if view_distance.is_finite() && view_distance > 0.0 {
            view_distance
        } else {
            DEFAULT_VIEW_DISTANCE
        };
        (view_distance * self.view_share)
            .max(ALWAYS_DRAWN)
            .min(view_distance)
    }
}

#[cfg(test)]
mod draw_distance_tests {
    use super::{ALWAYS_DRAWN, DEFAULT_VIEW_DISTANCE, Quality};

    #[test]
    fn draw_distance_scales_by_preset() {
        let draw = |quality: Quality, view: f32| quality.profile().draw_distance(view);
        let near = |got: f32, want: f32| assert!((got - want).abs() < 1e-3, "{got} vs {want}");
        near(draw(Quality::Low, 2240.0), 560.0);
        near(draw(Quality::Medium, 2240.0), 1008.0);
        near(draw(Quality::High, 2240.0), 2240.0);
        near(draw(Quality::Ultra, 2240.0), 2240.0);
        near(draw(Quality::Low, 5600.0), 1400.0);
        near(draw(Quality::Ultra, 5600.0), 5600.0);
        near(draw(Quality::Low, 168.0), ALWAYS_DRAWN);
        near(draw(Quality::Low, 56.0), 56.0);
        near(draw(Quality::High, f32::NAN), DEFAULT_VIEW_DISTANCE);
        near(draw(Quality::High, 0.0), DEFAULT_VIEW_DISTANCE);
    }
}
