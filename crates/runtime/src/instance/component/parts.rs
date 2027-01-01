use serde::{Deserialize, Serialize};

use crate::instance;
use crate::instance::{ClassId, InstanceArena};
use crate::materials::MaterialChannels;
use crate::shaders::{MATERIAL_SHADER_PARAMETERS, MAX_SHADER_SOURCE};

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct MaterialVariantComponent {
    pub base_material: u8,
    pub material_asset: String,
    pub metres_per_tile: f32,
    pub roughness: f32,
    pub metalness: f32,
    pub channels: MaterialChannels,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub shader: Option<crate::instance::InstanceId>,
    #[serde(default)]
    pub surface_shader: String,
    #[serde(default)]
    pub shader_params: Vec<[f32; 4]>,
}

impl Default for MaterialVariantComponent {
    fn default() -> Self {
        Self {
            base_material: 0,
            material_asset: String::new(),
            metres_per_tile: 0.0,
            roughness: -1.0,
            metalness: -1.0,
            channels: MaterialChannels::default(),
            shader: None,
            surface_shader: String::new(),
            shader_params: Vec::new(),
        }
    }
}

impl MaterialVariantComponent {
    pub fn effective_shader<'a>(&'a self, arena: &'a InstanceArena) -> &'a str {
        instance::effective_source(
            arena,
            self.shader,
            ClassId::SurfaceShader,
            &self.surface_shader,
        )
    }

    pub fn sanitize_shader(&mut self) {
        self.shader_params.truncate(MATERIAL_SHADER_PARAMETERS);
        for value in self.shader_params.iter_mut().flatten() {
            if !value.is_finite() {
                *value = 0.0;
            }
        }
        if self.surface_shader.len() > MAX_SHADER_SOURCE {
            self.surface_shader.clear();
        }
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct SurfaceAppearanceComponent {
    #[serde(default)]
    pub occlusion_map: String,
    #[serde(default)]
    pub metallic_roughness_map: String,
    #[serde(default)]
    pub alpha_mode: u8,
    #[serde(default = "surface_alpha_cutoff")]
    pub alpha_cutoff: f32,
    #[serde(default)]
    pub double_sided: bool,
    #[serde(default = "surface_one")]
    pub normal_scale: f32,
    #[serde(default = "surface_one")]
    pub occlusion_strength: f32,
    pub color_map: String,
    pub normal_map: String,
    pub metalness_map: String,
    pub roughness_map: String,
    pub emissive_mask: String,
    pub color: [f32; 3],
    pub roughness: f32,
    pub metalness: f32,
    pub channels: MaterialChannels,
}

impl SurfaceAppearanceComponent {
    pub fn wears_pictures(&self) -> bool {
        [
            &self.color_map,
            &self.normal_map,
            &self.metalness_map,
            &self.roughness_map,
            &self.emissive_mask,
            &self.occlusion_map,
            &self.metallic_roughness_map,
        ]
        .iter()
        .any(|map| !map.trim().is_empty())
    }

    pub const MAPS: [&'static str; 7] = [
        "ColorMap",
        "NormalMap",
        "MetalnessMap",
        "RoughnessMap",
        "EmissiveMask",
        "OcclusionMap",
        "MetallicRoughnessMap",
    ];

    pub fn maps(&self) -> [(&'static str, &str); 7] {
        [
            ("ColorMap", &self.color_map),
            ("NormalMap", &self.normal_map),
            ("MetalnessMap", &self.metalness_map),
            ("RoughnessMap", &self.roughness_map),
            ("EmissiveMask", &self.emissive_mask),
            ("OcclusionMap", &self.occlusion_map),
            ("MetallicRoughnessMap", &self.metallic_roughness_map),
        ]
    }

    pub fn map_mut(&mut self, name: &str) -> Option<&mut String> {
        Some(match name {
            "ColorMap" => &mut self.color_map,
            "NormalMap" => &mut self.normal_map,
            "MetalnessMap" => &mut self.metalness_map,
            "RoughnessMap" => &mut self.roughness_map,
            "EmissiveMask" => &mut self.emissive_mask,
            "OcclusionMap" => &mut self.occlusion_map,
            "MetallicRoughnessMap" => &mut self.metallic_roughness_map,
            _ => return None,
        })
    }
}

impl Default for SurfaceAppearanceComponent {
    fn default() -> Self {
        Self {
            occlusion_map: String::new(),
            metallic_roughness_map: String::new(),
            alpha_mode: 0,
            alpha_cutoff: 0.5,
            double_sided: false,
            normal_scale: 1.0,
            occlusion_strength: 1.0,
            color_map: String::new(),
            normal_map: String::new(),
            metalness_map: String::new(),
            roughness_map: String::new(),
            emissive_mask: String::new(),
            color: [1.0; 3],
            roughness: -1.0,
            metalness: -1.0,
            channels: MaterialChannels::default(),
        }
    }
}

fn surface_one() -> f32 {
    1.0
}
fn surface_alpha_cutoff() -> f32 {
    0.5
}
