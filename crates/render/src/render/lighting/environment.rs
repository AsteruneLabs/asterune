use asterune_runtime::world::World;

use crate::color::srgb_to_linear;
#[cfg(feature = "render-atmosphere")]
use crate::render::sky::atmosphere::CloudSettings;
use crate::render::sky::atmosphere::{AtmosphereFrame, AtmosphereMedium, CloudPattern};
use crate::settings;

const CLASSIC_CHURN_PER_SECOND: f32 = 0.01;

#[derive(Clone, Copy)]
pub struct EnvironmentUniforms {
    pub color: [f32; 4],
    pub decay: [f32; 4],
    pub params: [f32; 4],
    pub cloud_params: [f32; 4],
    pub cloud_color: [f32; 4],
    pub cloud_wind: [f32; 2],
    pub medium: AtmosphereMedium,
    pub bodies: [f32; 3],
    pub sky_authored: bool,
    pub sky_look: [f32; 2],
    pub cloud_shape: [f32; 3],
    pub cloud_pattern: [f32; 3],
    pub cloud_seed: i32,
    pub high_cover: f32,
}

const PHYSICAL_SUN_DEGREES: f32 = 0.53;
const PHYSICAL_MOON_DEGREES: f32 = 1.0;

impl Default for EnvironmentUniforms {
    fn default() -> Self {
        use asterune_runtime::instance::SkyComponent;
        Self {
            color: [0.0; 4],
            decay: [0.0; 4],
            params: [0.0; 4],
            cloud_params: [0.0; 4],
            cloud_color: [0.0; 4],
            cloud_wind: [0.0; 2],
            medium: AtmosphereMedium::earth(),
            bodies: [
                SkyComponent::DEFAULT_SUN_ANGULAR_SIZE,
                SkyComponent::DEFAULT_MOON_ANGULAR_SIZE,
                SkyComponent::DEFAULT_MOON_PHASE,
            ],
            sky_authored: false,
            sky_look: [
                SkyComponent::DEFAULT_SKY_BRIGHTNESS,
                SkyComponent::DEFAULT_TWILIGHT_GLOW,
            ],
            cloud_shape: [0.0; 3],
            cloud_pattern: [1.0, 0.0, 0.0],
            cloud_seed: 0,
            high_cover: 0.0,
        }
    }
}

impl EnvironmentUniforms {
    pub fn classic_cloud_pattern(&self, seconds: f32) -> [[f32; 4]; 2] {
        let pattern = CloudPattern::of(self.cloud_seed);
        let [scale, variation, evolution] = self.cloud_pattern;
        let churn = (seconds * evolution * CLASSIC_CHURN_PER_SECOND).rem_euclid(512.0);
        [
            [
                pattern.offset.x * 64.0,
                pattern.offset.y * 64.0,
                pattern.turn.cos(),
                pattern.turn.sin(),
            ],
            [
                1.0 / scale.max(0.1),
                variation,
                256.0 - (churn - 256.0).abs(),
                self.high_cover,
            ],
        ]
    }

    pub fn atmosphere_frame(&self, realistic: bool, latitude_degrees: f32) -> AtmosphereFrame {
        let radius = |degrees: f32| (degrees.clamp(0.0, 60.0).to_radians() * 0.5).sin();
        let (sun_degrees, moon_degrees) = if realistic && !self.sky_authored {
            (PHYSICAL_SUN_DEGREES, PHYSICAL_MOON_DEGREES)
        } else {
            (self.bodies[0], self.bodies[1])
        };
        AtmosphereFrame {
            medium: self.medium,
            physical: realistic,
            sun_angular_radius: radius(sun_degrees),
            moon_angular_radius: radius(moon_degrees),
            moon_phase: self.bodies[2],
            latitude_degrees,
            sky_brightness: self.sky_look[0],
            twilight_glow: self.sky_look[1],
            sky_samples: settings::current().profile().sky_samples,
            #[cfg(feature = "render-atmosphere")]
            clouds: CloudSettings {
                enabled: self.cloud_params[3] > 0.5,
                cover: self.cloud_params[0],
                density: self.cloud_params[1],
                color: glam::Vec3::from_slice(&self.cloud_color[..3]),
                wind: glam::Vec2::from_array(self.cloud_wind) * self.cloud_params[2],
                altitude: self.cloud_shape[0],
                thickness: self.cloud_shape[1],
                detail: self.cloud_shape[2],
                seed: self.cloud_seed,
                scale: self.cloud_pattern[0],
                variation: self.cloud_pattern[1],
                evolution: self.cloud_pattern[2],
            },
        }
    }
}

pub fn environment_uniforms(world: &World) -> EnvironmentUniforms {
    use glam::Vec3;

    let mut result = EnvironmentUniforms::default();
    if let Some(value) = world.sky() {
        result.sky_authored = true;
        result.bodies = [
            value.sun_angular_size,
            value.moon_angular_size,
            value.moon_phase,
        ];
        result.sky_look = [value.sky_brightness, value.twilight_glow];
    }
    if let Some(value) = world.atmosphere() {
        let value = &value;
        result.medium = AtmosphereMedium::from_instance(Some(value));
        let density = value.density.clamp(0.0, 1.0);
        if density > 0.0 {
            let extinction = 0.00125 * (density * 6.4).exp_m1();
            let clearance = value.offset.clamp(-1.0, 1.0) * 16.8;
            let inverse_height = if value.height_falloff > 0.01 {
                1.0 / value.height_falloff
            } else {
                0.0
            };
            result.color = srgb_to_linear(Vec3::from_array(value.color))
                .extend(value.glare.clamp(0.0, 10.0))
                .to_array();
            result.decay = srgb_to_linear(Vec3::from_array(value.decay))
                .extend(value.haze.clamp(0.0, 10.0))
                .to_array();
            result.params = [
                extinction,
                clearance.max(0.0),
                inverse_height,
                value.height_offset,
            ];
        }
    }
    if let Some(value) = world.clouds().filter(|clouds| clouds.enabled) {
        let wind = Vec3::from_array(value.wind_direction);
        let horizontal = Vec3::new(wind.x, 0.0, wind.z);
        let direction = if horizontal.length_squared() > 1e-6 {
            horizontal.normalize()
        } else {
            Vec3::X
        };
        result.cloud_params = [
            value.cover.clamp(0.0, 1.0),
            value.density.clamp(0.0, 1.0),
            value.wind_speed.clamp(0.0, 500.0),
            1.0,
        ];
        result.cloud_color = srgb_to_linear(Vec3::from_array(value.color))
            .extend(0.0)
            .to_array();
        result.cloud_wind = [direction.x, direction.z];
        result.cloud_shape = [value.altitude, value.thickness, value.detail];
        result.cloud_pattern = [
            value.scale.clamp(0.1, 10.0),
            value.variation.clamp(0.0, 1.0),
            value.evolution.clamp(0.0, 10.0),
        ];
        result.cloud_seed = value.seed;
        result.high_cover = value.high_cover.clamp(0.0, 1.0);
    }
    result
}
