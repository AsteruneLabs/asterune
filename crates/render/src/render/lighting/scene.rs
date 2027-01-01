use glam::Vec3;

use crate::color::{srgb_to_linear, srgb_to_linear_unbounded};
use crate::render::sun_direction;

fn authored_light_color(value: [f32; 3]) -> Vec3 {
    Vec3::from_array(value).clamp(Vec3::ZERO, Vec3::ONE)
}

fn future_directional_key(display_key: Vec3) -> Vec3 {
    let linear = srgb_to_linear_unbounded(display_key);
    let luminance = linear.dot(Vec3::new(0.2126, 0.7152, 0.0722));
    Vec3::new(luminance * 0.92, luminance, luminance * 1.08).max(Vec3::ZERO)
}

#[derive(Clone, Copy)]
pub struct SceneLight {
    pub sun: Vec3,
    pub realistic: bool,
    pub ambient: Vec3,
    pub indoor_ambient: Vec3,
    pub legacy_sky_ambient: Vec3,
    pub key_color: Vec3,
    pub fill_color: Vec3,
}

impl SceneLight {
    pub fn of(lighting: &asterune_runtime::Lighting) -> Self {
        let sun = sun_direction(lighting.clock_time, lighting.geographic_latitude);
        let realistic = lighting.is_realistic();
        let ambient_color = if realistic && sun.y > 0.0 {
            Vec3::from_array(lighting.outdoor_ambient).max(Vec3::from_array(lighting.ambient))
        } else {
            Vec3::from_array(lighting.ambient)
        };
        let ambient_brightness = if lighting.ambient_brightness.is_finite() {
            lighting.ambient_brightness.max(0.0)
        } else {
            1.0
        };
        let ambient = ambient_brightness
            * if realistic {
                srgb_to_linear(ambient_color)
            } else {
                authored_light_color(ambient_color.to_array())
            };
        let indoor_ambient =
            srgb_to_linear(Vec3::from_array(lighting.ambient)) * ambient_brightness;
        let legacy_sky_ambient = (authored_light_color(lighting.outdoor_ambient)
            - authored_light_color(lighting.ambient))
        .max(Vec3::ZERO)
            * ambient_brightness;
        let brightness = lighting.brightness.clamp(0.05, 5.0);
        let shifted_light = |shift: [f32; 3], scale: f32| {
            let shift = authored_light_color(shift);
            let adjustment = shift - Vec3::splat(shift.element_sum() / 3.0);
            let base =
                Vec3::new(152.0 / 255.0, 137.0 / 255.0, 102.0 / 255.0) * (0.9 * brightness * scale);
            let shifted = base + adjustment * base.length();
            if realistic {
                shifted.max(Vec3::ZERO)
            } else {
                shifted.clamp(Vec3::ZERO, Vec3::ONE)
            }
        };
        let legacy_key_color = shifted_light(lighting.color_shift_top, 1.0);
        let key_color = if realistic {
            future_directional_key(legacy_key_color)
        } else {
            legacy_key_color
        };
        let fill_scale = if realistic {
            0.12 * lighting.environment_diffuse_scale
        } else {
            0.4
        };
        let fill_color = shifted_light(lighting.color_shift_bottom, fill_scale);
        Self {
            sun,
            realistic,
            ambient,
            indoor_ambient,
            legacy_sky_ambient,
            key_color,
            fill_color,
        }
    }
}

#[cfg(test)]
mod authored_lighting_color_tests {
    use super::*;

    #[test]
    fn future_sun_key_is_linear_daylight() {
        let legacy = Vec3::new(0.75, 0.68, 0.50);
        let future = future_directional_key(legacy);
        assert!(future.x < future.y && future.y < future.z);
        assert!(future.max_element() < legacy.max_element());
        let expected_luminance = srgb_to_linear(legacy).dot(Vec3::new(0.2126, 0.7152, 0.0722));
        assert!((future.y - expected_luminance).abs() < 1e-6);
    }
}
