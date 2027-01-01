use asterune_runtime::instance::FogEffect;
use glam::Vec3;

use crate::color::srgb_to_linear;
use crate::render::sky::atmosphere::AtmosphereUniforms;

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct FogSettings {
    pub density: f32,
    pub albedo: Vec3,
    pub height: f32,
    pub inverse_falloff: f32,
    pub start: f32,
    pub anisotropy: f32,
    pub emission: Vec3,
    pub sun: f32,
    pub lights: f32,
    pub ambient: f32,
    pub multiple: f32,
    pub diffusion: f32,
    pub diffusion_size: f32,
    pub noise: f32,
    pub noise_frequency: f32,
    pub noise_offset: Vec3,
    pub volumetric: bool,
    pub distance: f32,
    pub smoothing: f32,
}

const NOISE_PERIOD: f64 = 4096.0;

pub(crate) fn noise_offset(velocity: Vec3, seconds: f64) -> Vec3 {
    let offset = -velocity.as_dvec3() * seconds;
    Vec3::from_array(
        offset
            .to_array()
            .map(|value| value.rem_euclid(NOISE_PERIOD) as f32),
    )
}

pub(crate) const DEFAULT_SMOOTHING: f32 = 0.85;

fn finite(value: f32, low: f32, high: f32, fallback: f32) -> f32 {
    if value.is_finite() {
        value.clamp(low, high)
    } else {
        fallback
    }
}

impl FogSettings {
    pub fn new(fog: &FogEffect, seconds: f64) -> Option<Self> {
        if !fog.enabled {
            return None;
        }
        let color =
            |value: [f32; 3]| srgb_to_linear(Vec3::from_array(value).clamp(Vec3::ZERO, Vec3::ONE));
        let falloff = finite(fog.height_falloff, 0.0, 1.0e4, 0.0);
        let noise = finite(fog.noise, 0.0, 1.0, 0.0);
        let noise_frequency = 1.0 / finite(fog.noise_scale, 0.1, 1.0e3, 12.0);
        let velocity = Vec3::from_array(fog.noise_velocity);
        let velocity = if velocity.is_finite() {
            velocity
        } else {
            Vec3::ZERO
        };
        let noise_offset = noise_offset(velocity * noise_frequency, seconds);
        Some(Self {
            density: finite(fog.density, 0.0, 2.0, 0.0),
            albedo: color(fog.color),
            height: finite(fog.height, -1.0e6, 1.0e6, 0.0),
            inverse_falloff: if falloff > 0.01 { 1.0 / falloff } else { 0.0 },
            start: finite(fog.start_distance, 0.0, 1.0e5, 0.0),
            anisotropy: finite(fog.anisotropy, -0.9, 0.9, 0.0),
            emission: color(fog.emission) * finite(fog.emission_brightness, 0.0, 100.0, 1.0),
            sun: finite(fog.sun_scattering, 0.0, 16.0, 1.0),
            lights: finite(fog.light_scattering, 0.0, 16.0, 1.0),
            ambient: finite(fog.ambient_scattering, 0.0, 16.0, 1.0),
            multiple: finite(fog.multiple_scattering, 0.0, 1.0, 0.0),
            diffusion: finite(fog.diffusion, 0.0, 1.0, 0.0),
            diffusion_size: finite(fog.diffusion_size, 0.0, 1.0, 0.5),
            noise,
            noise_frequency,
            noise_offset,
            volumetric: fog.volumetric,
            distance: finite(fog.volumetric_distance, 0.0, 2.0e3, 0.0),
            smoothing: finite(fog.smoothing, 0.0, 0.98, DEFAULT_SMOOTHING),
        })
    }

    pub fn has_layer(&self) -> bool {
        self.density > 0.0
    }

    #[cfg_attr(not(feature = "render-atmosphere"), allow(dead_code))]
    pub(crate) fn reach(fog: Option<&Self>, preset: f32) -> f32 {
        match fog {
            Some(fog) if fog.distance > 0.0 => fog.distance.max(8.0),
            _ => preset,
        }
    }

    fn mean_noise(&self) -> f32 {
        1.0 - 0.5 * self.noise
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum LayerMode {
    None = 0,
    Analytic = 1,
    Volumetric = 2,
}

pub(crate) fn write_layer(
    block: &mut AtmosphereUniforms,
    fog: Option<&FogSettings>,
    mode: LayerMode,
    eye: Vec3,
) {
    let Some(fog) = fog.filter(|_| mode != LayerMode::None) else {
        block.fog_layer = [0.0; 4];
        block.fog_layer_color = [0.0; 4];
        block.fog_layer_emission = [0.0, 0.0, 0.0, fog.map_or(0.0, |fog| fog.multiple)];
        block.fog_layer_light = [0.0; 4];
        block.fog_layer_origin = eye.extend(1.0).to_array();
        return;
    };
    block.fog_layer = [fog.density, fog.height, fog.inverse_falloff, fog.start];
    block.fog_layer_color = fog.albedo.extend(fog.anisotropy).to_array();
    block.fog_layer_emission = fog.emission.extend(fog.multiple).to_array();
    block.fog_layer_light = [fog.sun, fog.ambient, fog.lights, mode as u8 as f32];
    block.fog_layer_origin = eye.extend(fog.mean_noise()).to_array();
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn disabled_fog_is_none() {
        let fog = FogEffect {
            enabled: false,
            ..FogEffect::default()
        };
        assert!(FogSettings::new(&fog, 0.0).is_none());
    }

    #[test]
    fn falloff_becomes_inverse_metres() {
        let fog = FogEffect {
            height_falloff: 25.0,
            ..FogEffect::default()
        };
        let settings = FogSettings::new(&fog, 0.0).unwrap();
        assert_eq!(settings.inverse_falloff, 0.04);
        let flat = FogEffect {
            height_falloff: 0.0,
            ..FogEffect::default()
        };
        assert_eq!(FogSettings::new(&flat, 0.0).unwrap().inverse_falloff, 0.0);
    }

    #[test]
    fn noise_drifts_against_velocity() {
        let fog = FogEffect {
            noise: 1.0,
            noise_scale: 10.0,
            noise_velocity: [2.0, 0.0, 0.0],
            ..FogEffect::default()
        };
        let offset = FogSettings::new(&fog, 3.0).unwrap().noise_offset;
        assert!((offset.x - (4096.0 - 0.6)).abs() < 1e-3, "{offset}");
    }

    #[test]
    fn volumetric_distance_overrides_preset_reach() {
        let mut fog = FogSettings::new(&FogEffect::default(), 0.0).unwrap();
        assert_eq!(FogSettings::reach(Some(&fog), 260.0), 260.0);
        fog.distance = 90.0;
        assert_eq!(FogSettings::reach(Some(&fog), 260.0), 90.0);
        assert_eq!(FogSettings::reach(None, 260.0), 260.0);
    }
}
