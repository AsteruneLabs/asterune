use bytemuck::{Pod, Zeroable};

use crate::render::layout;
#[cfg(feature = "render-reflections")]
use crate::render::layout::Shape;
use crate::render::{bind, buffers};

pub(crate) const MAX_CASCADES: usize = 8;

pub(crate) const TILES_PER_ROW: u32 = 256;

pub(crate) const TILE: u32 = 8;

pub(crate) const VIS_TILE: u32 = 10;

pub(crate) const ATLAS_FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::Rgba16Float;

#[cfg(any(feature = "render-gi", feature = "render-reflections"))]
pub(crate) const SDF_FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::Rgba8Unorm;

#[repr(C)]
#[derive(Clone, Copy, Debug, Default, Pod, Zeroable)]
pub(crate) struct GiCascadeGpu {
    pub(crate) origin: [f32; 4],
    pub(crate) probe_base: [i32; 4],
    pub(crate) focus: [f32; 4],
}

#[repr(C)]
#[derive(Clone, Copy, Debug, Default, Pod, Zeroable)]
pub(crate) struct GiUniforms {
    pub(crate) cascades: [GiCascadeGpu; MAX_CASCADES],
    pub(crate) shape: [u32; 4],
    pub(crate) probes: [u32; 4],
    pub(crate) frame: [u32; 4],
    pub(crate) params: [f32; 4],
    pub(crate) periods: [[u32; 4]; 2],
    pub(crate) tune: [f32; 4],
}

pub(crate) fn atlas(
    device: &wgpu::Device,
    label: &str,
    probes: u32,
    tile: u32,
) -> wgpu::TextureView {
    let (width, height) = if probes > 0 {
        (TILES_PER_ROW * tile, probes.div_ceil(TILES_PER_ROW) * tile)
    } else {
        (1, 1)
    };
    device
        .create_texture(&wgpu::TextureDescriptor {
            label: Some(label),
            size: wgpu::Extent3d {
                width,
                height,
                depth_or_array_layers: 1,
            },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: ATLAS_FORMAT,
            usage: wgpu::TextureUsages::STORAGE_BINDING | wgpu::TextureUsages::TEXTURE_BINDING,
            view_formats: &[],
            texture_binding_view_dimension: None,
        })
        .create_view(&Default::default())
}

#[derive(Clone)]
pub(crate) struct GiBindings {
    pub(crate) uniform: wgpu::Buffer,
    pub(crate) irradiance: wgpu::TextureView,
    pub(crate) visibility: wgpu::TextureView,
    pub(crate) states: wgpu::Buffer,
}

impl GiBindings {
    pub(crate) fn new(device: &wgpu::Device, probes: u32, columns: u32) -> Self {
        Self {
            uniform: buffers::uniform(device, "gi_uniforms", size_of::<GiUniforms>() as u64),
            irradiance: atlas(device, "gi_irradiance", probes, TILE),
            visibility: atlas(device, "gi_visibility", probes, VIS_TILE),
            states: buffers::storage(
                device,
                "gi_probe_states",
                u64::from((probes * 2 + columns).max(1)) * 16,
            ),
        }
    }

    pub(crate) fn entries(&self) -> [wgpu::BindGroupEntry<'_>; 4] {
        [
            bind::buffer(66, &self.uniform),
            bind::view(67, &self.irradiance),
            bind::view(68, &self.visibility),
            bind::buffer(69, &self.states),
        ]
    }
}

pub(crate) fn gi_layout_entries(visibility: wgpu::ShaderStages) -> [wgpu::BindGroupLayoutEntry; 4] {
    [
        layout::uniform(66, visibility),
        layout::texture(67, visibility),
        layout::texture(68, visibility),
        layout::storage(69, visibility),
    ]
}

#[cfg(feature = "render-reflections")]
pub(crate) fn gi_reflection_layout(device: &wgpu::Device) -> wgpu::BindGroupLayout {
    let compute = wgpu::ShaderStages::COMPUTE;
    device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
        label: Some("gi_reflection_bgl"),
        entries: &[
            layout::texture(0, compute).d3(),
            layout::sampler(1, compute),
            layout::storage(2, compute),
            layout::storage(3, compute),
        ],
    })
}

#[cfg(feature = "render-reflections")]
pub(crate) fn gi_reflection_source() -> String {
    let traced = [
        wgsl!("gi_trace"),
        "@group(1) @binding(3) var<storage, read> gi_slots: array<u32>;\n",
        wgsl!("gi_hit"),
    ]
    .concat()
    .replace("@group(1) @binding(", "@group(2) @binding(");
    [wgsl!("gi_common"), traced.as_str()].concat()
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct PlaceGi {
    pub(crate) enabled: Option<bool>,
    pub(crate) intensity: f32,
}

impl Default for PlaceGi {
    fn default() -> Self {
        Self {
            enabled: None,
            intensity: 1.0,
        }
    }
}

#[cfg(feature = "render-reflections")]
pub(crate) fn stand_in_reflection_group(
    device: &wgpu::Device,
    layout: &wgpu::BindGroupLayout,
) -> wgpu::BindGroup {
    let field = device
        .create_texture(&wgpu::TextureDescriptor {
            label: Some("gi_reflection_stand_in"),
            size: wgpu::Extent3d {
                width: 1,
                height: 1,
                depth_or_array_layers: 1,
            },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D3,
            format: SDF_FORMAT,
            usage: wgpu::TextureUsages::TEXTURE_BINDING,
            view_formats: &[],
            texture_binding_view_dimension: None,
        })
        .create_view(&Default::default());
    let sampler = device.create_sampler(&Default::default());
    let words = buffers::storage(device, "gi_reflection_stand_in", 16);
    device.create_bind_group(&wgpu::BindGroupDescriptor {
        label: Some("gi_reflection_bg"),
        layout,
        entries: &[
            bind::view(0, &field),
            bind::sampler(1, &sampler),
            bind::buffer(2, &words),
            bind::buffer(3, &words),
        ],
    })
}
