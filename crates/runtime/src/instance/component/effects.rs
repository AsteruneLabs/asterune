use glam::Vec3;
use serde::{Deserialize, Serialize};

use super::{
    ColorSequenceComponent, NumberRangeComponent, NumberSequenceComponent, constant_color_sequence,
    constant_number_sequence,
};
use crate::instance::InstanceId;

#[derive(Clone, Debug)]
pub struct ExplosionComponent {
    pub position: Vec3,
    pub blast_radius: f32,
    pub blast_pressure: f32,
    pub destroy_joint_radius_percent: f32,
    pub tumble: f32,
    pub max_spin: f32,
    pub fired: bool,
}

impl Default for ExplosionComponent {
    fn default() -> Self {
        Self {
            position: Vec3::ZERO,
            blast_radius: 1.0,
            blast_pressure: 500_000.0,
            destroy_joint_radius_percent: 1.0,
            tumble: 0.75,
            max_spin: 30.0,
            fired: false,
        }
    }
}

fn default_cast_shadow() -> bool {
    true
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct ParticleComponent {
    pub enabled: bool,
    pub texture: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[allow(clippy::box_collection)]
    pub mesh: Option<Box<String>>,
    pub color: [f32; 3],
    pub color_sequence: ColorSequenceComponent,
    pub secondary_color: [f32; 3],
    pub transparency_sequence: NumberSequenceComponent,
    pub size_sequence: NumberSequenceComponent,
    pub rate: f32,
    pub light_emission: f32,
    pub lifetime: f32,
    pub lifetime_range: NumberRangeComponent,
    pub speed: f32,
    pub speed_range: NumberRangeComponent,
    pub velocity_spread: f32,
    pub rotation_range: NumberRangeComponent,
    pub rot_speed_range: NumberRangeComponent,
    pub acceleration: [f32; 3],
    pub z_offset: f32,
    pub velocity_inheritance: f32,
    pub drag: f32,
    pub locked_to_object: bool,
    pub emission_direction: u8,
    pub emit_request: u32,
    #[serde(default)]
    pub clear_request: u32,
    pub size: f32,
    pub heat: f32,
    pub opacity: f32,
    pub rise_velocity: f32,
    pub time_scale: f32,
    pub light_influence: f32,
    pub orientation: u8,
    pub shape: u8,
    pub shape_style: u8,
    pub shape_in_out: u8,
    pub shape_partial: f32,
    pub spread_angle: [f32; 2],
    pub squash: NumberSequenceComponent,
    #[serde(default)]
    pub preset: u8,
    #[serde(default = "default_particle_brightness")]
    pub brightness: f32,
    #[serde(default)]
    pub flipbook_layout: u8,
    #[serde(default)]
    pub flipbook_mode: u8,
    #[serde(default = "default_flipbook_framerate")]
    pub flipbook_framerate: NumberRangeComponent,
    #[serde(default)]
    pub flipbook_start_random: bool,
    #[serde(default)]
    pub collision_mode: u8,
    #[serde(default = "default_particle_bounciness")]
    pub bounciness: f32,
    #[serde(default = "default_particle_collision_friction")]
    pub collision_friction: f32,
    #[serde(default)]
    pub sub_emitter: Option<InstanceId>,
    #[serde(default)]
    pub sub_emitter_trigger: u8,
    #[serde(default = "default_sub_emitter_count")]
    pub sub_emitter_count: u32,
    #[serde(default)]
    pub volumetric_emission: f32,
    #[serde(default)]
    pub seed: u32,
    #[serde(default)]
    pub world_collision: bool,
    #[serde(default = "default_cast_shadow")]
    pub cast_shadow: bool,
    #[serde(default)]
    pub emit_from_surface: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub shader: Option<InstanceId>,
    #[serde(default)]
    pub operator: String,
    #[serde(default)]
    pub operator_params: Vec<[f32; 4]>,
}

impl ParticleComponent {
    pub fn effective_operator<'a>(&'a self, arena: &'a crate::instance::InstanceArena) -> &'a str {
        crate::instance::effective_source(
            arena,
            self.shader,
            crate::instance::ClassId::ParticleOperator,
            &self.operator,
        )
    }

    pub const FIRE_COLOR: [f32; 3] = [236.0 / 255.0, 139.0 / 255.0, 70.0 / 255.0];
    pub const FIRE_SECONDARY: [f32; 3] = [139.0 / 255.0, 80.0 / 255.0, 55.0 / 255.0];
    pub const SPARKLES_COLOR: [f32; 3] = [144.0 / 255.0, 25.0 / 255.0, 1.0];

    pub fn for_class(class: super::super::ClassId) -> Option<Self> {
        use super::super::ClassId::*;
        let mut value = Self {
            enabled: true,
            texture: String::new(),
            mesh: None,
            color: [1.0; 3],
            color_sequence: constant_color_sequence([1.0; 3]),
            secondary_color: Self::FIRE_SECONDARY,
            transparency_sequence: constant_number_sequence(0.0),
            size_sequence: constant_number_sequence(0.25),
            rate: 20.0,
            light_emission: 0.0,
            lifetime: 2.0,
            lifetime_range: NumberRangeComponent::new(5.0, 10.0),
            speed: 1.0,
            speed_range: NumberRangeComponent::new(1.5, 1.5),
            velocity_spread: 0.0,
            rotation_range: NumberRangeComponent::default(),
            rot_speed_range: NumberRangeComponent::default(),
            acceleration: [0.0; 3],
            z_offset: 0.0,
            velocity_inheritance: 0.0,
            drag: 0.0,
            locked_to_object: false,
            emission_direction: 1,
            emit_request: 0,
            clear_request: 0,
            size: 0.25,
            heat: 2.5,
            opacity: 0.5,
            rise_velocity: 0.25,
            time_scale: 1.0,
            light_influence: 1.0,
            orientation: 0,
            shape: 0,
            shape_style: 0,
            shape_in_out: 2,
            shape_partial: 0.0,
            spread_angle: [0.0; 2],
            squash: Vec::new(),
            preset: 0,
            brightness: 1.0,
            flipbook_layout: 0,
            flipbook_mode: 0,
            flipbook_framerate: default_flipbook_framerate(),
            flipbook_start_random: false,
            collision_mode: 0,
            bounciness: default_particle_bounciness(),
            collision_friction: default_particle_collision_friction(),
            sub_emitter: None,
            sub_emitter_trigger: 0,
            sub_emitter_count: default_sub_emitter_count(),
            volumetric_emission: 0.0,
            seed: 0,
            world_collision: false,
            cast_shadow: true,
            emit_from_surface: false,
            shader: None,
            operator: String::new(),
            operator_params: Vec::new(),
        };
        match class {
            ParticleEmitter => {
                value.texture = "astasset://textures/particles/sparkles_main.dds".to_owned();
                value.lifetime = 7.5;
                value.speed = 1.5;
            }
            _ => return None,
        }
        Some(value)
    }

    pub fn set_color(&mut self, color: [f32; 3]) {
        self.color = color;
        self.color_sequence = constant_color_sequence(color);
    }

    pub fn set_size(&mut self, size: f32) {
        self.size = size;
        self.size_sequence = constant_number_sequence(size);
    }

    pub fn set_lifetime(&mut self, lifetime: f32) {
        self.lifetime = lifetime;
        self.lifetime_range = NumberRangeComponent::new(lifetime, lifetime);
    }

    pub fn set_speed(&mut self, speed: f32) {
        self.speed = speed;
        self.speed_range = NumberRangeComponent::new(speed, speed);
    }

    pub fn clamped_fire_size(&self) -> f32 {
        self.size.clamp(0.5, 7.5)
    }
    pub fn clamped_heat(&self) -> f32 {
        self.heat.clamp(-7.0, 7.0)
    }
    pub fn clamped_smoke_size(&self) -> f32 {
        self.size.clamp(0.025, 25.0)
    }
    pub fn clamped_opacity(&self) -> f32 {
        self.opacity.clamp(0.0, 1.0)
    }
    pub fn clamped_rise_velocity(&self) -> f32 {
        self.rise_velocity.clamp(-7.0, 7.0)
    }
}

fn default_particle_brightness() -> f32 {
    1.0
}

fn default_flipbook_framerate() -> NumberRangeComponent {
    NumberRangeComponent::new(1.0, 1.0)
}

fn default_particle_bounciness() -> f32 {
    0.4
}

fn default_particle_collision_friction() -> f32 {
    0.2
}

fn default_sub_emitter_count() -> u32 {
    4
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct BeamComponent {
    pub attachment0: Option<InstanceId>,
    pub attachment1: Option<InstanceId>,
    pub enabled: bool,
    pub color: [f32; 3],
    pub transparency: f32,
    pub width0: f32,
    pub width1: f32,
    pub texture: String,
    pub texture_speed: f32,
    #[serde(default)]
    pub color_sequence: ColorSequenceComponent,
    #[serde(default)]
    pub transparency_sequence: NumberSequenceComponent,
    #[serde(default)]
    pub curve_size0: f32,
    #[serde(default)]
    pub curve_size1: f32,
    #[serde(default = "default_beam_segments")]
    pub segments: u32,
    #[serde(default)]
    pub face_camera: bool,
    #[serde(default = "default_texture_length")]
    pub texture_length: f32,
    #[serde(default)]
    pub texture_mode: u8,
    #[serde(default)]
    pub light_emission: f32,
    #[serde(default)]
    pub light_influence: f32,
    #[serde(default = "default_ribbon_brightness")]
    pub brightness: f32,
    #[serde(default)]
    pub z_offset: f32,
    #[serde(default)]
    pub curve: Option<InstanceId>,
}

impl Default for BeamComponent {
    fn default() -> Self {
        Self {
            attachment0: None,
            attachment1: None,
            enabled: true,
            color: [1.0; 3],
            transparency: 0.0,
            width0: 0.25,
            width1: 0.25,
            texture: String::new(),
            texture_speed: 0.0,
            color_sequence: Vec::new(),
            transparency_sequence: Vec::new(),
            curve_size0: 0.0,
            curve_size1: 0.0,
            segments: default_beam_segments(),
            face_camera: false,
            texture_length: default_texture_length(),
            texture_mode: 0,
            light_emission: 0.0,
            light_influence: 0.0,
            brightness: default_ribbon_brightness(),
            z_offset: 0.0,
            curve: None,
        }
    }
}

fn default_beam_segments() -> u32 {
    10
}

fn default_texture_length() -> f32 {
    1.0
}

fn default_ribbon_brightness() -> f32 {
    1.0
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct TrailComponent {
    pub attachment0: Option<InstanceId>,
    pub attachment1: Option<InstanceId>,
    pub enabled: bool,
    pub lifetime: f32,
    pub color: [f32; 3],
    pub transparency: f32,
    pub min_length: f32,
    #[serde(default)]
    pub color_sequence: ColorSequenceComponent,
    #[serde(default)]
    pub transparency_sequence: NumberSequenceComponent,
    #[serde(default)]
    pub width_scale: NumberSequenceComponent,
    #[serde(default)]
    pub texture: String,
    #[serde(default = "default_texture_length")]
    pub texture_length: f32,
    #[serde(default)]
    pub texture_mode: u8,
    #[serde(default)]
    pub light_emission: f32,
    #[serde(default)]
    pub light_influence: f32,
    #[serde(default = "default_ribbon_brightness")]
    pub brightness: f32,
    #[serde(default)]
    pub face_camera: bool,
    #[serde(default)]
    pub max_length: f32,
}

impl Default for TrailComponent {
    fn default() -> Self {
        Self {
            attachment0: None,
            attachment1: None,
            enabled: true,
            lifetime: 2.0,
            color: [1.0; 3],
            transparency: 0.0,
            min_length: 0.028,
            color_sequence: Vec::new(),
            transparency_sequence: Vec::new(),
            width_scale: Vec::new(),
            texture: String::new(),
            texture_length: default_texture_length(),
            texture_mode: 0,
            light_emission: 0.0,
            light_influence: 0.0,
            brightness: default_ribbon_brightness(),
            face_camera: false,
            max_length: 0.0,
        }
    }
}
