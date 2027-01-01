use serde::{Deserialize, Serialize};

use crate::instance::object::ComponentKind;
use crate::world::Lighting;

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct LightingRecord {
    pub brightness: f32,
    pub ambient: [f32; 3],
    pub outdoor_ambient: [f32; 3],
    pub fog_color: [f32; 3],
    pub fog_start: f32,
    pub fog_end: f32,
    pub clock_time: f32,
    pub geographic_latitude: f32,
    pub global_shadows: bool,
    pub outlines: bool,
    pub color_shift_top: [f32; 3],
    pub color_shift_bottom: [f32; 3],
    pub exposure_compensation: f32,
    pub style: u8,
    pub shadow_softness: f32,
    pub environment_diffuse_scale: f32,
    pub environment_specular_scale: f32,
    #[serde(default)]
    pub exposure_mode: u8,
    #[serde(default = "default_min_exposure")]
    pub min_exposure: f32,
    #[serde(default = "default_max_exposure")]
    pub max_exposure: f32,
    #[serde(default = "default_adaptation_speed")]
    pub adaptation_speed: f32,
    #[serde(default)]
    pub tonemapper: u8,
    #[serde(default = "default_ambient_brightness")]
    pub ambient_brightness: f32,
    #[serde(
        default = "default_shadow_color",
        skip_serializing_if = "is_default_shadow_color"
    )]
    pub shadow_color: [f32; 3],
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub prioritize_lighting_quality: bool,
}

macro_rules! lighting_record_fields {
    ($($field:ident => $name:literal),* $(,)?) => {
        impl LightingRecord {
            pub fn of(lighting: &Lighting) -> Self {
                Self { $($field: lighting.$field),* }
            }

            pub fn apply_to(&self, lighting: &mut Lighting) {
                $(lighting.$field = self.$field;)*
            }

            pub fn changed_properties(&self, other: &Self) -> Vec<&'static str> {
                let mut changed = Vec::new();
                $(if self.$field != other.$field {
                    changed.push($name);
                })*
                changed
            }
        }
    };
}

lighting_record_fields! {
    brightness => "Brightness",
    ambient => "Ambient",
    outdoor_ambient => "OutdoorAmbient",
    fog_color => "FogColor",
    fog_start => "FogStart",
    fog_end => "FogEnd",
    clock_time => "ClockTime",
    geographic_latitude => "GeographicLatitude",
    global_shadows => "GlobalShadows",
    outlines => "Outlines",
    color_shift_top => "ColorShift_Top",
    color_shift_bottom => "ColorShift_Bottom",
    exposure_compensation => "ExposureCompensation",
    style => "Style",
    shadow_softness => "ShadowSoftness",
    environment_diffuse_scale => "EnvironmentDiffuseScale",
    environment_specular_scale => "EnvironmentSpecularScale",
    exposure_mode => "ExposureMode",
    min_exposure => "MinExposure",
    max_exposure => "MaxExposure",
    adaptation_speed => "AdaptationSpeed",
    tonemapper => "Tonemapper",
    ambient_brightness => "AmbientBrightness",
    shadow_color => "ShadowColor",
    prioritize_lighting_quality => "PrioritizeLightingQuality",
}

impl Default for LightingRecord {
    fn default() -> Self {
        Self::of(&Lighting::default())
    }
}

fn default_shadow_color() -> [f32; 3] {
    Lighting::default().shadow_color
}

fn is_default_shadow_color(color: &[f32; 3]) -> bool {
    *color == default_shadow_color()
}

fn default_ambient_brightness() -> f32 {
    1.0
}

fn default_min_exposure() -> f32 {
    -2.0
}

fn default_max_exposure() -> f32 {
    2.0
}

fn default_adaptation_speed() -> f32 {
    1.5
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct SceneEnvironment {
    pub record: LightingRecord,
    #[serde(default)]
    pub components: super::environment::EnvironmentComponents,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct SkyComponent {
    pub skybox_bk: String,
    pub skybox_dn: String,
    pub skybox_ft: String,
    pub skybox_lf: String,
    pub skybox_rt: String,
    pub skybox_up: String,
    pub star_count: u16,
    pub celestial_bodies_shown: bool,
    pub sun_angular_size: f32,
    pub moon_angular_size: f32,
    pub moon_phase: f32,
    pub sky_brightness: f32,
    pub twilight_glow: f32,
    pub skybox_hdr: String,
    pub skybox_brightness: f32,
    pub skybox_rotation: f32,
}

impl SkyComponent {
    pub const DEFAULT_SUN_ANGULAR_SIZE: f32 = 1.49;
    pub const DEFAULT_MOON_ANGULAR_SIZE: f32 = 10.58;
    pub const DEFAULT_MOON_PHASE: f32 = 0.5;
    pub const DEFAULT_SKY_BRIGHTNESS: f32 = 1.0;
    pub const DEFAULT_TWILIGHT_GLOW: f32 = 1.0;
    pub const MAX_SKYBOX_BRIGHTNESS: f32 = 10_000.0;
}

impl Default for SkyComponent {
    fn default() -> Self {
        Self {
            skybox_bk: String::new(),
            skybox_dn: String::new(),
            skybox_ft: String::new(),
            skybox_lf: String::new(),
            skybox_rt: String::new(),
            skybox_up: String::new(),
            star_count: 3000,
            celestial_bodies_shown: true,
            sun_angular_size: Self::DEFAULT_SUN_ANGULAR_SIZE,
            moon_angular_size: Self::DEFAULT_MOON_ANGULAR_SIZE,
            moon_phase: Self::DEFAULT_MOON_PHASE,
            sky_brightness: Self::DEFAULT_SKY_BRIGHTNESS,
            twilight_glow: Self::DEFAULT_TWILIGHT_GLOW,
            skybox_hdr: String::new(),
            skybox_brightness: 1.0,
            skybox_rotation: 0.0,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct AtmosphereComponent {
    pub density: f32,
    pub offset: f32,
    pub color: [f32; 3],
    pub decay: [f32; 3],
    pub glare: f32,
    pub haze: f32,
    pub height_falloff: f32,
    pub height_offset: f32,
    #[serde(default = "default_planet_radius")]
    pub planet_radius: f32,
    #[serde(default = "default_species_scale")]
    pub rayleigh_scattering: f32,
    #[serde(default = "default_species_scale")]
    pub mie_scattering: f32,
    #[serde(default = "default_species_scale")]
    pub ozone_absorption: f32,
}

impl AtmosphereComponent {
    pub const EARTH_RADIUS_KM: f32 = 6360.0;
}

impl Default for AtmosphereComponent {
    fn default() -> Self {
        Self {
            density: 0.3,
            offset: 0.0,
            color: [0.78, 0.667, 0.42],
            decay: [0.416, 0.439, 0.49],
            glare: 0.0,
            haze: 0.0,
            height_falloff: 0.0,
            height_offset: 0.0,
            planet_radius: Self::EARTH_RADIUS_KM,
            rayleigh_scattering: 1.0,
            mie_scattering: 1.0,
            ozone_absorption: 1.0,
        }
    }
}

fn default_planet_radius() -> f32 {
    AtmosphereComponent::EARTH_RADIUS_KM
}

fn default_species_scale() -> f32 {
    1.0
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct LightmapsComponent {
    pub enabled: bool,
    pub texels_per_metre: f32,
    pub max_atlas_size: i32,
    pub padding: i32,
    pub max_charts: i32,
    pub bounces: i32,
    pub samples: i32,
    pub baked_lighting: String,
}

impl Default for LightmapsComponent {
    fn default() -> Self {
        Self {
            enabled: true,
            texels_per_metre: 4.0,
            max_atlas_size: 1024,
            padding: 2,
            max_charts: 256,
            bounces: 2,
            samples: 128,
            baked_lighting: String::new(),
        }
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct CloudsComponent {
    pub enabled: bool,
    pub cover: f32,
    pub density: f32,
    pub color: [f32; 3],
    pub wind_speed: f32,
    pub wind_direction: [f32; 3],
    #[serde(default = "default_cloud_altitude")]
    pub altitude: f32,
    #[serde(default = "default_cloud_thickness")]
    pub thickness: f32,
    #[serde(default = "default_cloud_detail")]
    pub detail: f32,
    #[serde(default)]
    pub seed: i32,
    #[serde(default = "default_cloud_scale")]
    pub scale: f32,
    #[serde(default = "default_cloud_variation")]
    pub variation: f32,
    #[serde(default = "default_cloud_evolution")]
    pub evolution: f32,
    #[serde(default)]
    pub high_cover: f32,
    #[serde(default)]
    pub high_image: String,
}

impl CloudsComponent {
    pub const DEFAULT_ALTITUDE: f32 = 1400.0;
    pub const DEFAULT_THICKNESS: f32 = 1120.0;
    pub const DEFAULT_DETAIL: f32 = 0.6;
    pub const DEFAULT_SCALE: f32 = 1.0;
    pub const DEFAULT_VARIATION: f32 = 0.5;
    pub const DEFAULT_EVOLUTION: f32 = 1.0;
}

impl Default for CloudsComponent {
    fn default() -> Self {
        Self {
            enabled: true,
            cover: 0.5,
            density: 0.7,
            color: [1.0; 3],
            wind_speed: 2.0,
            wind_direction: [1.0, 0.0, 0.0],
            altitude: Self::DEFAULT_ALTITUDE,
            thickness: Self::DEFAULT_THICKNESS,
            detail: Self::DEFAULT_DETAIL,
            seed: 0,
            scale: Self::DEFAULT_SCALE,
            variation: Self::DEFAULT_VARIATION,
            evolution: Self::DEFAULT_EVOLUTION,
            high_cover: 0.0,
            high_image: String::new(),
        }
    }
}

fn default_cloud_altitude() -> f32 {
    CloudsComponent::DEFAULT_ALTITUDE
}

fn default_cloud_thickness() -> f32 {
    CloudsComponent::DEFAULT_THICKNESS
}

fn default_cloud_detail() -> f32 {
    CloudsComponent::DEFAULT_DETAIL
}

fn default_cloud_scale() -> f32 {
    CloudsComponent::DEFAULT_SCALE
}

fn default_cloud_variation() -> f32 {
    CloudsComponent::DEFAULT_VARIATION
}

fn default_cloud_evolution() -> f32 {
    CloudsComponent::DEFAULT_EVOLUTION
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct LightingScenarioComponent {
    pub enabled: bool,
    pub brightness: f32,
    pub fade_time: f32,
    #[serde(default)]
    pub components: super::environment::EnvironmentComponents,
}

impl LightingScenarioComponent {
    pub fn target_weight(&self) -> f32 {
        if self.enabled {
            self.brightness.clamp(0.0, 16.0)
        } else {
            0.0
        }
    }
}

impl Default for LightingScenarioComponent {
    fn default() -> Self {
        Self {
            enabled: true,
            brightness: 1.0,
            fade_time: 1.0,
            components: Default::default(),
        }
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct LightComponent {
    pub enabled: bool,
    pub shadows: bool,
    pub color: [f32; 3],
    pub brightness: f32,
    pub range: f32,
    pub angle: f32,
    pub face: u8,
    #[serde(default = "default_temperature")]
    pub temperature: f32,
    #[serde(default = "default_source_radius")]
    pub source_radius: f32,
    #[serde(default)]
    pub render_layer: u8,
    #[serde(default = "default_area_extent")]
    pub width: f32,
    #[serde(default = "default_area_extent")]
    pub height: f32,
    #[serde(default)]
    pub two_sided: bool,
    #[serde(default)]
    pub volumetric: bool,
    #[serde(default = "unit")]
    pub volumetric_intensity: f32,
    #[serde(default)]
    pub contact_shadows: bool,
    #[serde(default)]
    pub texture: String,
    #[serde(default)]
    pub ies_profile: String,
}

impl LightComponent {
    pub const NEUTRAL_TEMPERATURE: f32 = 6500.0;

    pub fn planckian_uv(kelvin: f32) -> [f32; 2] {
        let t = kelvin.clamp(1000.0, 15_000.0);
        let t2 = t * t;
        let u = (0.860_117_73 + 1.541_182_6e-4 * t + 1.286_412_2e-7 * t2)
            / (1.0 + 8.424_202e-4 * t + 7.081_451_4e-7 * t2);
        let v = (0.317_398_73 + 4.228_062_6e-5 * t + 4.204_816_8e-8 * t2)
            / (1.0 - 2.897_418_2e-5 * t + 1.614_560_6e-7 * t2);
        [u, v]
    }

    pub fn uv_to_linear_rgb([u, v]: [f32; 2]) -> [f32; 3] {
        let d = 2.0 * u - 8.0 * v + 4.0;
        let x = 3.0 * u / d;
        let y = (2.0 * v / d).max(1e-6);
        let [x, y, z] = [x / y, 1.0, (1.0 - x - y) / y];
        [
            3.240_454_2 * x - 1.537_138_5 * y - 0.498_531_4 * z,
            -0.969_266 * x + 1.876_010_8 * y + 0.041_556_0 * z,
            0.055_643_4 * x - 0.204_025_9 * y + 1.057_225_2 * z,
        ]
    }

    pub fn temperature_gain(kelvin: f32) -> [f32; 3] {
        let rgb = Self::uv_to_linear_rgb(Self::planckian_uv(kelvin));
        let reference = Self::uv_to_linear_rgb(Self::planckian_uv(Self::NEUTRAL_TEMPERATURE));
        let mut gain = [
            rgb[0] / reference[0],
            rgb[1] / reference[1],
            rgb[2] / reference[2],
        ];
        let luminance = 0.2126 * gain[0] + 0.7152 * gain[1] + 0.0722 * gain[2];
        for channel in &mut gain {
            *channel = (*channel / luminance.max(1e-4)).max(0.0);
        }
        gain
    }

    pub fn temperature_tint(&self) -> [f32; 3] {
        Self::temperature_gain(self.temperature)
    }
}

impl Default for LightComponent {
    fn default() -> Self {
        Self {
            enabled: true,
            shadows: false,
            color: [1.0; 3],
            brightness: 1.0,
            range: 2.0,
            angle: 90.0,
            face: 5,
            temperature: Self::NEUTRAL_TEMPERATURE,
            source_radius: 0.07,
            render_layer: 0,
            width: 1.0,
            height: 1.0,
            two_sided: false,
            volumetric: false,
            volumetric_intensity: 1.0,
            contact_shadows: false,
            texture: String::new(),
            ies_profile: String::new(),
        }
    }
}

fn default_temperature() -> f32 {
    LightComponent::NEUTRAL_TEMPERATURE
}

fn default_source_radius() -> f32 {
    0.07
}

fn default_area_extent() -> f32 {
    1.0
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub enum PostEffectComponent {
    Blur {
        enabled: bool,
        size: f32,
    },
    ColorCorrection {
        enabled: bool,
        brightness: f32,
        contrast: f32,
        saturation: f32,
        tint: [f32; 3],
    },
    SunRays {
        enabled: bool,
        intensity: f32,
        spread: f32,
    },
    Bloom {
        enabled: bool,
        threshold: f32,
        size: f32,
        intensity: f32,
        #[serde(default)]
        energy_conserving: bool,
        #[serde(default = "unit")]
        glow_halo: f32,
        #[serde(default = "unit")]
        glow_halo_size: f32,
    },
    DepthOfField {
        enabled: bool,
        focus_distance: f32,
        in_focus_radius: f32,
        near_intensity: f32,
        far_intensity: f32,
    },
    ColorGrading {
        enabled: bool,
        shadows_tint: [f32; 3],
        midtones_tint: [f32; 3],
        highlights_tint: [f32; 3],
        temperature: f32,
        tint: f32,
        lookup_table: String,
        lookup_strength: f32,
    },
    Vignette {
        enabled: bool,
        intensity: f32,
        size: f32,
        smoothness: f32,
        color: [f32; 3],
    },
    ChromaticAberration {
        enabled: bool,
        intensity: f32,
    },
    LensDistortion {
        enabled: bool,
        intensity: f32,
        zoom: f32,
    },
    FilmGrain {
        enabled: bool,
        intensity: f32,
        size: f32,
    },
    MotionBlur {
        enabled: bool,
        intensity: f32,
    },
    LocalExposure {
        enabled: bool,
        highlight_contrast: f32,
        shadow_contrast: f32,
        detail_strength: f32,
    },
    GlobalIllumination {
        enabled: bool,
        indirect_intensity: f32,
    },
    LensFlare {
        enabled: bool,
        intensity: f32,
        threshold: f32,
        color: [f32; 3],
        halo: f32,
        dirt: f32,
    },
    Wetness {
        enabled: bool,
        wetness: f32,
        puddles: f32,
        rain: f32,
    },
    Snow {
        enabled: bool,
        coverage: f32,
    },
    Fog(FogEffect),
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct FogEffect {
    pub enabled: bool,
    pub density: f32,
    pub color: [f32; 3],
    pub height: f32,
    pub height_falloff: f32,
    pub start_distance: f32,
    pub anisotropy: f32,
    pub emission: [f32; 3],
    pub emission_brightness: f32,
    pub sun_scattering: f32,
    pub light_scattering: f32,
    pub ambient_scattering: f32,
    pub multiple_scattering: f32,
    pub diffusion: f32,
    pub diffusion_size: f32,
    pub noise: f32,
    pub noise_scale: f32,
    pub noise_velocity: [f32; 3],
    pub volumetric: bool,
    pub volumetric_distance: f32,
    pub smoothing: f32,
}

impl Default for FogEffect {
    fn default() -> Self {
        Self {
            enabled: true,
            density: 0.03,
            color: [0.9, 0.91, 0.93],
            height: 0.0,
            height_falloff: 20.0,
            start_distance: 0.0,
            anisotropy: 0.6,
            emission: [0.0; 3],
            emission_brightness: 1.0,
            sun_scattering: 1.0,
            light_scattering: 1.0,
            ambient_scattering: 1.0,
            multiple_scattering: 0.5,
            diffusion: 0.5,
            diffusion_size: 0.6,
            noise: 0.0,
            noise_scale: 12.0,
            noise_velocity: [0.0; 3],
            volumetric: true,
            volumetric_distance: 0.0,
            smoothing: 0.85,
        }
    }
}

impl PostEffectComponent {
    pub const fn enabled(&self) -> bool {
        match self {
            Self::Blur { enabled, .. }
            | Self::ColorCorrection { enabled, .. }
            | Self::SunRays { enabled, .. }
            | Self::Bloom { enabled, .. }
            | Self::DepthOfField { enabled, .. }
            | Self::ColorGrading { enabled, .. }
            | Self::Vignette { enabled, .. }
            | Self::ChromaticAberration { enabled, .. }
            | Self::LensDistortion { enabled, .. }
            | Self::FilmGrain { enabled, .. }
            | Self::MotionBlur { enabled, .. }
            | Self::LocalExposure { enabled, .. }
            | Self::GlobalIllumination { enabled, .. }
            | Self::LensFlare { enabled, .. }
            | Self::Wetness { enabled, .. }
            | Self::Snow { enabled, .. } => *enabled,
            Self::Fog(fog) => fog.enabled,
        }
    }

    pub fn kind(&self) -> ComponentKind {
        match self {
            Self::Blur { .. } => ComponentKind::Blur,
            Self::ColorCorrection { .. } => ComponentKind::ColorCorrection,
            Self::SunRays { .. } => ComponentKind::SunRays,
            Self::Bloom { .. } => ComponentKind::Bloom,
            Self::DepthOfField { .. } => ComponentKind::DepthOfField,
            Self::ColorGrading { .. } => ComponentKind::ColorGrading,
            Self::Vignette { .. } => ComponentKind::Vignette,
            Self::ChromaticAberration { .. } => ComponentKind::ChromaticAberration,
            Self::LensDistortion { .. } => ComponentKind::LensDistortion,
            Self::FilmGrain { .. } => ComponentKind::FilmGrain,
            Self::MotionBlur { .. } => ComponentKind::MotionBlur,
            Self::LocalExposure { .. } => ComponentKind::LocalExposure,
            Self::GlobalIllumination { .. } => ComponentKind::GlobalIllumination,
            Self::LensFlare { .. } => ComponentKind::LensFlare,
            Self::Wetness { .. } => ComponentKind::Wetness,
            Self::Snow { .. } => ComponentKind::Snow,
            Self::Fog(_) => ComponentKind::Fog,
        }
    }

    pub fn default_of(kind: ComponentKind) -> Option<Self> {
        Some(match kind {
            ComponentKind::Blur => Self::Blur {
                enabled: true,
                size: 0.0,
            },
            ComponentKind::ColorCorrection => Self::ColorCorrection {
                enabled: true,
                brightness: 0.0,
                contrast: 0.0,
                saturation: 0.0,
                tint: [1.0; 3],
            },
            ComponentKind::SunRays => Self::SunRays {
                enabled: true,
                intensity: 0.25,
                spread: 1.0,
            },
            ComponentKind::Bloom => Self::Bloom {
                enabled: true,
                threshold: 1.0,
                size: 24.0,
                intensity: 0.4,
                energy_conserving: false,
                glow_halo: 1.0,
                glow_halo_size: 1.0,
            },
            ComponentKind::DepthOfField => Self::DepthOfField {
                enabled: true,
                focus_distance: 7.0,
                in_focus_radius: 2.8,
                near_intensity: 0.6,
                far_intensity: 0.75,
            },
            ComponentKind::ColorGrading => Self::ColorGrading {
                enabled: true,
                shadows_tint: [0.5; 3],
                midtones_tint: [0.5; 3],
                highlights_tint: [0.5; 3],
                temperature: LightComponent::NEUTRAL_TEMPERATURE,
                tint: 0.0,
                lookup_table: String::new(),
                lookup_strength: 1.0,
            },
            ComponentKind::Vignette => Self::Vignette {
                enabled: true,
                intensity: 0.4,
                size: 0.6,
                smoothness: 0.45,
                color: [0.0; 3],
            },
            ComponentKind::ChromaticAberration => Self::ChromaticAberration {
                enabled: true,
                intensity: 0.3,
            },
            ComponentKind::LensDistortion => Self::LensDistortion {
                enabled: true,
                intensity: 0.2,
                zoom: 1.0,
            },
            ComponentKind::FilmGrain => Self::FilmGrain {
                enabled: true,
                intensity: 0.15,
                size: 1.0,
            },
            ComponentKind::MotionBlur => Self::MotionBlur {
                enabled: true,
                intensity: 0.5,
            },
            ComponentKind::LocalExposure => Self::LocalExposure {
                enabled: true,
                highlight_contrast: 0.8,
                shadow_contrast: 0.8,
                detail_strength: 1.0,
            },
            ComponentKind::GlobalIllumination => Self::GlobalIllumination {
                enabled: true,
                indirect_intensity: 1.0,
            },
            ComponentKind::LensFlare => Self::LensFlare {
                enabled: true,
                intensity: 1.0,
                threshold: 8.0,
                color: [1.0; 3],
                halo: 0.5,
                dirt: 0.0,
            },
            ComponentKind::Wetness => Self::Wetness {
                enabled: true,
                wetness: 1.0,
                puddles: 0.5,
                rain: 0.0,
            },
            ComponentKind::Snow => Self::Snow {
                enabled: true,
                coverage: 0.7,
            },
            ComponentKind::Fog => Self::Fog(FogEffect::default()),
            _ => return None,
        })
    }

    pub const fn enabled_mut(&mut self) -> &mut bool {
        match self {
            Self::Blur { enabled, .. }
            | Self::ColorCorrection { enabled, .. }
            | Self::SunRays { enabled, .. }
            | Self::Bloom { enabled, .. }
            | Self::DepthOfField { enabled, .. }
            | Self::ColorGrading { enabled, .. }
            | Self::Vignette { enabled, .. }
            | Self::ChromaticAberration { enabled, .. }
            | Self::LensDistortion { enabled, .. }
            | Self::FilmGrain { enabled, .. }
            | Self::MotionBlur { enabled, .. }
            | Self::LocalExposure { enabled, .. }
            | Self::GlobalIllumination { enabled, .. }
            | Self::LensFlare { enabled, .. }
            | Self::Wetness { enabled, .. }
            | Self::Snow { enabled, .. } => enabled,
            Self::Fog(fog) => &mut fog.enabled,
        }
    }
}

fn unit() -> f32 {
    1.0
}
