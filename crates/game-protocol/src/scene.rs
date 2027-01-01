use serde::{Deserialize, Serialize};

use crate::{CompactTransform, InstanceId, PlayerId, RemoteQos, SharedString, Vec3};

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct LightSnapshot {
    pub id: u64,
    pub parent: u64,
    pub name: String,
    pub kind: u8,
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
    #[serde(default = "default_volumetric_intensity")]
    pub volumetric_intensity: f32,
    #[serde(default)]
    pub contact_shadows: bool,
    #[serde(default)]
    pub texture: String,
    #[serde(default)]
    pub ies_profile: String,
}

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct MaterialChannels {
    pub clearcoat: f32,
    pub clearcoat_roughness: f32,
    pub anisotropy: f32,
    pub anisotropy_direction: f32,
    pub sheen: f32,
    pub sheen_color: [f32; 3],
    pub sheen_roughness: f32,
    pub specular_tint: [f32; 3],
    pub transmission: f32,
    pub thickness: f32,
    pub ior: f32,
    pub subsurface: f32,
    pub subsurface_color: [f32; 3],
    pub emissive_color: [f32; 3],
    pub emissive_strength: f32,
    pub parallax_depth: f32,
    pub tiling_break: f32,
    pub diffuse_roughness: f32,
}

impl Default for MaterialChannels {
    fn default() -> Self {
        Self {
            clearcoat: 0.0,
            clearcoat_roughness: 0.05,
            anisotropy: 0.0,
            anisotropy_direction: 0.0,
            sheen: 0.0,
            sheen_color: [1.0; 3],
            sheen_roughness: 0.5,
            specular_tint: [1.0; 3],
            transmission: 0.0,
            thickness: 0.056,
            ior: 1.5,
            subsurface: 0.0,
            subsurface_color: [1.0, 0.35, 0.25],
            emissive_color: [1.0; 3],
            emissive_strength: 0.0,
            parallax_depth: 0.0,
            tiling_break: 0.0,
            diffuse_roughness: -1.0,
        }
    }
}

impl MaterialChannels {
    pub fn is_off(&self) -> bool {
        *self == Self::default()
    }

    pub fn clamped(mut self) -> Self {
        let unit = |value: f32| {
            if value.is_finite() {
                value.clamp(0.0, 1.0)
            } else {
                0.0
            }
        };
        let colour = |value: [f32; 3]| {
            value.map(|channel| {
                if channel.is_finite() {
                    channel.clamp(0.0, 1.0)
                } else {
                    1.0
                }
            })
        };
        self.clearcoat = unit(self.clearcoat);
        self.clearcoat_roughness = unit(self.clearcoat_roughness);
        self.anisotropy = unit(self.anisotropy);
        self.anisotropy_direction = if self.anisotropy_direction.is_finite() {
            self.anisotropy_direction.rem_euclid(360.0)
        } else {
            0.0
        };
        self.sheen = unit(self.sheen);
        self.sheen_color = colour(self.sheen_color);
        self.sheen_roughness = unit(self.sheen_roughness);
        self.specular_tint = colour(self.specular_tint);
        self.transmission = unit(self.transmission);
        self.thickness = if self.thickness.is_finite() {
            self.thickness.clamp(0.0, 100.0)
        } else {
            0.0
        };
        self.ior = if self.ior.is_finite() {
            self.ior.clamp(1.0, 3.0)
        } else {
            1.5
        };
        self.subsurface = unit(self.subsurface);
        self.subsurface_color = colour(self.subsurface_color);
        self.emissive_color = colour(self.emissive_color);
        self.emissive_strength = if self.emissive_strength.is_finite() {
            self.emissive_strength.clamp(0.0, 1_000_000.0)
        } else {
            0.0
        };
        self.parallax_depth = if self.parallax_depth.is_finite() {
            self.parallax_depth.clamp(0.0, 4.0)
        } else {
            0.0
        };
        self.tiling_break = unit(self.tiling_break);
        self.diffuse_roughness = if self.diffuse_roughness >= 0.0 {
            self.diffuse_roughness.min(1.0)
        } else {
            -1.0
        };
        self
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct MaterialVariantSnapshot {
    pub id: u64,
    pub parent: u64,
    pub name: String,
    pub base_material: u8,
    pub material_asset: String,
    pub metres_per_tile: f32,
    pub roughness: f32,
    pub metalness: f32,
    pub channels: MaterialChannels,
    pub shader: Option<u64>,
    pub surface_shader: String,
    pub shader_params: Vec<[f32; 4]>,
}

fn default_temperature() -> f32 {
    6500.0
}

fn default_volumetric_intensity() -> f32 {
    1.0
}

fn default_source_radius() -> f32 {
    0.07
}

fn default_area_extent() -> f32 {
    1.12
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct SceneSnapshot {
    #[serde(default)]
    pub current: String,
    pub lights: Vec<LightSnapshot>,
    #[serde(default)]
    pub material_variants: Vec<MaterialVariantSnapshot>,
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq)]
pub struct PhysicalPropertiesSnapshot {
    pub density: f32,
    pub friction: f32,
    pub elasticity: f32,
    pub friction_weight: f32,
    pub elasticity_weight: f32,
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq)]
#[serde(default)]
pub struct WaterLook {
    pub color: [f32; 3],
    pub transparency: f32,
    pub wave_size: f32,
    pub wave_speed: f32,
    pub reflectance: f32,
    pub wave_direction: [f32; 3],
    pub wave_length: f32,
    pub wave_spread: f32,
    pub choppiness: f32,
    pub ripples: f32,
    pub roughness: f32,
    pub foam: f32,
    pub shore_foam: f32,
    pub foam_color: [f32; 3],
    pub scattering: f32,
    pub scatter_color: [f32; 3],
    pub refraction: f32,
    pub caustics: f32,
}

impl WaterLook {
    pub const DEFAULT_SCATTER_COLOR: [f32; 3] = [0.1, 0.72, 0.62];
}

impl Default for WaterLook {
    fn default() -> Self {
        Self {
            color: [0.05, 0.33, 0.36],
            transparency: 0.3,
            wave_size: 0.042,
            wave_speed: 2.8,
            reflectance: 1.0,
            wave_direction: [0.0; 3],
            wave_length: 0.0,
            wave_spread: 0.5,
            choppiness: 1.0,
            ripples: 1.0,
            roughness: 0.0,
            foam: 1.0,
            shore_foam: 1.0,
            foam_color: [1.0; 3],
            scattering: 1.0,
            scatter_color: Self::DEFAULT_SCATTER_COLOR,
            refraction: 1.0,
            caustics: 1.0,
        }
    }
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq)]
pub struct BodyMotion {
    pub body: InstanceId,
    pub topology: u32,
    pub epoch: u32,
    pub network_owner: Option<PlayerId>,
    pub transform: CompactTransform,
    pub velocity: Vec3,
    pub rot_velocity: Vec3,
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq)]
pub struct BodyImpulse {
    pub body: InstanceId,
    pub epoch: u32,
    pub delta_velocity: Vec3,
    pub delta_rot_velocity: Vec3,
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq)]
pub struct CameraImpulse {
    pub source: InstanceId,
    pub force: f32,
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq)]
pub struct BreakNotice {
    pub object: InstanceId,
    pub pieces: u32,
    pub position: Vec3,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct RemoteEndpointSnapshot {
    pub id: InstanceId,
    pub class: u8,
    pub name: SharedString,
    pub parent: Option<InstanceId>,
    #[serde(default)]
    pub qos: RemoteQos,
    pub ancestors: Vec<RemoteAncestor>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct RemoteAncestor {
    pub id: InstanceId,
    pub name: SharedString,
    pub parent: InstanceId,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct PlaceDescriptorSnapshot {
    pub key: String,
    pub id: i64,
    pub name: String,
    pub summary: String,
    pub tags: Vec<String>,
    pub meta: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct SkySnapshot {
    pub id: InstanceId,
    pub name: String,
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
    #[serde(default)]
    pub high_clouds: String,
}
