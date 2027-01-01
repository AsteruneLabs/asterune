#![allow(dead_code, clippy::unused_self)]

use glam::{Mat4, Vec3};

use crate::render::geometry::mesh::{Geometry, GpuMesh};
use crate::render::gfx::Gfx;
use crate::render::world_variants::DrawNeeds;

use super::overlays::{TerrainBrushOverlay, TerrainRegionOverlay};

pub enum TerrainScene {}

#[repr(C)]
#[derive(Clone, Copy, PartialEq, bytemuck::Pod, bytemuck::Zeroable)]
pub(crate) struct TerrainMaterials {
    words: [[u32; 4]; 64],
    colors: [[f32; 4]; 256],
}

impl TerrainScene {
    pub(crate) fn revision(&self) -> u64 {
        match *self {}
    }

    #[cfg(feature = "render-shadows")]
    pub(crate) fn cast_key(&self, _half: f32, _texel: f32) -> u64 {
        match *self {}
    }

    pub(crate) fn traced_chunks(&self) -> std::iter::Empty<&std::rc::Rc<Geometry>> {
        match *self {}
    }

    pub(crate) fn materials(&self) -> &TerrainMaterials {
        match *self {}
    }

    pub fn meshing(&self) -> bool {
        match *self {}
    }

    pub fn brush(&self) -> Option<TerrainBrushOverlay> {
        match *self {}
    }

    pub fn set_brush(&mut self, _brush: Option<TerrainBrushOverlay>) {
        match *self {}
    }

    pub fn region(&self) -> Option<TerrainRegionOverlay> {
        match *self {}
    }

    pub fn set_region(&mut self, _region: Option<TerrainRegionOverlay>) {
        match *self {}
    }

    pub fn is_empty(&self) -> bool {
        match *self {}
    }

    pub fn triangle_count(&self) -> usize {
        match *self {}
    }

    pub fn chunk_count(&self) -> usize {
        match *self {}
    }

    pub fn bytes(&self) -> u64 {
        match *self {}
    }

    pub(crate) fn draw_needs(&self) -> DrawNeeds {
        match *self {}
    }
}

impl Gfx {
    pub(crate) fn upload_terrain_look(&self, scene: &TerrainScene) {
        match *scene {}
    }

    #[allow(clippy::too_many_arguments)]
    pub(crate) fn draw_terrain_prepass<'a>(
        &'a self,
        _pass: &mut wgpu::RenderPass<'a>,
        scene: &'a TerrainScene,
        _environment: usize,
        _view_projection: Mat4,
        _eye: Vec3,
        _draw_distance: f32,
    ) {
        match *scene {}
    }

    #[allow(clippy::too_many_arguments)]
    pub(crate) fn draw_terrain_opaque<'a>(
        &'a self,
        _pass: &mut wgpu::RenderPass<'a>,
        scene: &'a TerrainScene,
        _variant: Option<&[wgpu::RenderPipeline; 2]>,
        _no_lights: Option<(&[wgpu::RenderPipeline; 2], ([f32; 3], [f32; 3]))>,
        _after_prepass: bool,
        _environment: usize,
        _view_projection: Mat4,
        _eye: Vec3,
        _draw_distance: f32,
    ) {
        match *scene {}
    }

    #[allow(clippy::too_many_arguments)]
    pub(crate) fn draw_terrain_with<'a>(
        &'a self,
        _pass: &mut wgpu::RenderPass<'a>,
        scene: &'a TerrainScene,
        _pipeline: &'a wgpu::RenderPipeline,
        _camera: &'a wgpu::BindGroup,
        _view_projection: Mat4,
        _eye: Vec3,
        _draw_distance: f32,
    ) {
        match *scene {}
    }

    #[cfg(feature = "render-shadows")]
    pub(crate) fn draw_terrain_shadow_with<'a>(
        &'a self,
        _pass: &mut wgpu::RenderPass<'a>,
        scene: &'a TerrainScene,
        _camera: &'a wgpu::BindGroup,
        _matrix: Mat4,
    ) {
        match *scene {}
    }

    #[cfg(feature = "render-shadows")]
    pub(crate) fn draw_terrain_shadow<'a>(
        &'a self,
        _pass: &mut wgpu::RenderPass<'a>,
        scene: &'a TerrainScene,
        _cascade: usize,
        _matrix: Mat4,
    ) {
        match *scene {}
    }
}
