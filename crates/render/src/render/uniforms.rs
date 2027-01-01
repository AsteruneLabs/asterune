use bytemuck::{Pod, Zeroable};
use glam::Mat4;

use crate::render::constants::SHADOW_CASCADES;
use crate::render::effects;

#[repr(C)]
#[derive(Copy, Clone, Pod, Zeroable)]
pub struct CameraUniforms {
    pub view_proj: [[f32; 4]; 4],
    pub cascade_view_proj: [[[f32; 4]; 4]; SHADOW_CASCADES],
    pub cascade_blend: [[f32; 4]; SHADOW_CASCADES],
    pub camera_pos: [f32; 4],
    pub sun_dir: [f32; 4],
    pub ambient: [f32; 4],
    pub indoor_ambient: [f32; 4],
    pub fog_color: [f32; 4],
    pub fog_params: [f32; 4],
    pub local_shadow_matrices: [[[f32; 4]; 4]; effects::MAX_PROJECTED_SHADOW_LAYERS],
    pub local_meta: [f32; 4],
    pub key_color: [f32; 4],
    pub fill_color: [f32; 4],
    pub lighting_params: [f32; 4],
    pub light_grid_origin: [f32; 4],
    pub light_grid_size: [f32; 4],
    pub light_grid_border: [f32; 4],
    pub submerged_water: [f32; 4],
    pub atmosphere_color: [f32; 4],
    pub atmosphere_decay: [f32; 4],
    pub atmosphere_params: [f32; 4],
    pub auto_exposure: [f32; 4],
    pub projection: [f32; 4],
    pub viewport: [f32; 4],
    pub screen_space: [f32; 4],
    pub distance: [f32; 4],
    pub weather: [f32; 4],
    pub effects: [f32; 4],
    pub clip_plane: [f32; 4],
}

impl CameraUniforms {
    pub fn single_shadow_map(matrix: Mat4) -> [[[f32; 4]; 4]; SHADOW_CASCADES] {
        let mut maps = [matrix.to_cols_array_2d(); SHADOW_CASCADES];
        maps[SHADOW_CASCADES - 1] = far_cascade_off().to_cols_array_2d();
        maps
    }
}

pub fn sky_ray_matrix(sky_view_proj: Mat4) -> [[f32; 4]; 4] {
    sky_view_proj.inverse().to_cols_array_2d()
}

#[repr(C)]
#[derive(Copy, Clone, Default, Pod, Zeroable)]
pub struct SkyUniforms {
    pub ndc_to_ray: [[f32; 4]; 4],
    pub sun_dir: [f32; 4],
    pub settings: [f32; 4],
    pub cloud_params: [f32; 4],
    pub cloud_color: [f32; 4],
    pub cloud_wind: [f32; 4],
    pub cloud_pattern: [f32; 4],
    pub cloud_motion: [f32; 4],
    pub atmosphere_color: [f32; 4],
    pub atmosphere_decay: [f32; 4],
    pub atmosphere_params: [f32; 4],
}

#[repr(C)]
#[derive(Copy, Clone, PartialEq, Pod, Zeroable)]
pub(crate) struct ModelUniforms {
    pub(super) model: [[f32; 4]; 4],
    pub(super) previous_model: [[f32; 4]; 4],
    pub(super) base_color: [f32; 4],
    pub(super) uv_scale: [f32; 2],
    pub(super) use_texture: u32,
    pub(super) surface_style: u32,
    pub(super) material: u32,
    pub(super) surface_types: u32,
    pub(super) reflectance: f32,
    pub(super) render_layer: u32,
    pub(super) lod_fade: f32,
    pub(super) previous_positions: u32,
    pub(super) extent: f32,
    pub(super) lod_shadow_offset: f32,
}

pub fn far_cascade_off() -> glam::Mat4 {
    glam::Mat4::from_translation(glam::Vec3::new(0.0, 0.0, 2.0))
        * glam::Mat4::from_scale(glam::Vec3::ZERO)
}
