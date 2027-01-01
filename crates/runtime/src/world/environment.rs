use crate::enums::{LIGHTING_STYLE_CLASSIC, LIGHTING_STYLE_REALISTIC};
use crate::instance::ClassId;
use crate::world::model::World;

pub const DEFAULT_GRAVITY: f32 = crate::units::STANDARD_GRAVITY;
pub const CHARACTER_GRAVITY_SCALE: f32 = 5.0;
pub const DEFAULT_WALK_SPEED: f32 = 4.5;
pub const DEFAULT_JUMP_POWER: f32 = 14.0;
pub const DEFAULT_JUMP_HEIGHT: f32 = 2.0;

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Lighting {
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
    pub shadow_color: [f32; 3],
    pub style: u8,
    pub shadow_softness: f32,
    pub environment_diffuse_scale: f32,
    pub environment_specular_scale: f32,
    pub prioritize_lighting_quality: bool,
    pub exposure_mode: u8,
    pub min_exposure: f32,
    pub max_exposure: f32,
    pub adaptation_speed: f32,
    pub tonemapper: u8,
    pub ambient_brightness: f32,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ClientGraphics {
    pub quality: u8,
    pub anti_aliasing: u8,
}

impl World {
    pub fn client_graphics(&self) -> ClientGraphics {
        self.graphics
    }

    pub fn set_client_graphics(&mut self, graphics: ClientGraphics) {
        let previous = std::mem::replace(&mut self.graphics, graphics);
        let Some(service) = self.data_model.get_service(ClassId::Graphics) else {
            return;
        };
        let instances = self.instances_mut();
        if previous.quality != graphics.quality {
            instances.notify_changed(service, "QualityLevel");
        }
        if previous.anti_aliasing != graphics.anti_aliasing {
            instances.notify_changed(service, "AntiAliasing");
        }
    }
}

impl Default for ClientGraphics {
    fn default() -> Self {
        Self {
            quality: 3,
            anti_aliasing: 3,
        }
    }
}

impl Default for Lighting {
    fn default() -> Self {
        Self {
            brightness: 1.0,
            ambient: [0.4; 3],
            outdoor_ambient: [0.5; 3],
            fog_color: [0.75; 3],
            fog_start: 0.0,
            fog_end: 28_000.0,
            clock_time: 14.0,
            geographic_latitude: 41.7333,
            global_shadows: false,
            outlines: true,
            color_shift_top: [0.0; 3],
            color_shift_bottom: [0.0; 3],
            exposure_compensation: 0.0,
            shadow_color: [0.7, 0.7, 0.72],
            style: LIGHTING_STYLE_CLASSIC,
            shadow_softness: 0.5,
            environment_diffuse_scale: 1.0,
            environment_specular_scale: 1.0,
            prioritize_lighting_quality: false,
            exposure_mode: 0,
            min_exposure: -2.0,
            max_exposure: 2.0,
            adaptation_speed: 1.5,
            tonemapper: 0,
            ambient_brightness: 1.0,
        }
    }
}

pub fn sun_direction(clock_time: f32, latitude_degrees: f32) -> glam::Vec3 {
    let hour_angle = (clock_time.rem_euclid(24.0) - 12.0) * std::f32::consts::TAU / 24.0;
    let latitude = latitude_degrees
        .to_radians()
        .clamp(-std::f32::consts::FRAC_PI_2, std::f32::consts::FRAC_PI_2);
    glam::Vec3::new(
        hour_angle.sin(),
        hour_angle.cos() * latitude.cos(),
        hour_angle.cos() * latitude.sin(),
    )
    .normalize_or_zero()
}

pub fn moon_direction(sun: glam::Vec3, latitude_degrees: f32, moon_phase: f32) -> glam::Vec3 {
    let sun = sun.normalize_or(glam::Vec3::Y);
    let latitude = latitude_degrees.to_radians();
    let pole = glam::Vec3::new(0.0, -latitude.sin(), latitude.cos());
    let elongation = moon_phase.rem_euclid(1.0) * std::f32::consts::TAU;
    glam::Quat::from_axis_angle(pole, elongation) * sun
}

impl Lighting {
    pub fn sun_direction(&self) -> glam::Vec3 {
        sun_direction(self.clock_time, self.geographic_latitude)
    }

    pub fn is_realistic(self) -> bool {
        self.style == LIGHTING_STYLE_REALISTIC
    }
}
