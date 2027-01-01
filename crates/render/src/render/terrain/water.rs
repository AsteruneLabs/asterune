use std::cell::{Cell, RefCell};
use std::collections::HashMap;

use asterune_game_protocol::WaterLook;
use asterune_runtime::world::water::waves::{
    OCEAN_CASCADES, PATCH_SIZES, Sea, WavesOf, swell_seconds,
};
use bytemuck::{Pod, Zeroable};
use wgpu::util::DeviceExt;

use crate::mesh::Vertex;
use crate::render::GpuMesh;
use crate::render::depth::{DEPTH_FORMAT, DEPTH_NEARER};
use crate::render::gfx::pipeline_cache;
use crate::render::layout::{self, Shape};
use crate::render::multisample::{sample_count, scene_multisampled, scene_sampled_shader};
use crate::render::post::temporal::MOTION_FORMAT;
use crate::render::shaders::{WATER_DEPTH_SHADER_SOURCE, WATER_SHADER_SOURCE};
use crate::render::{bind, buffers};

use super::ocean::OceanWaves;
use super::ripples::{Ripples, Stir};
use super::sheets::{Lie, SheetTile, SheetView, Sheets, TILE_SIZES, tile_indices, wave_reach};
use crate::color::srgb_to_linear;
use crate::render::scene::Frustum;

pub(crate) use super::water_look::*;
use super::waterside::Waterside;

/// Must match `WaterFrame` in `shaders/water.wgsl`.
#[repr(C)]
#[derive(Copy, Clone, Pod, Zeroable)]
struct WaterFrame {
    time: [f32; 4],
    screen: [f32; 4],
    depth_params: [f32; 4],
    ocean: [[f32; 4]; OCEAN_CASCADES],
    ripples: [f32; 4],
}

/// Must match `WaterBody` in `shaders/water.wgsl`.
#[repr(C)]
#[derive(Copy, Clone, Pod, Zeroable)]
struct WaterBodyUniform {
    extinction: [f32; 4],
    scatter: [f32; 4],
    surface: [f32; 4],
    look: [f32; 4],
    scatter_color: [f32; 4],
    foam_color: [f32; 4],
    waves: [f32; 4],
    sea: [f32; 4],
    level: [f32; 4],
}

impl WaterBodyUniform {
    fn new(waves: &WavesOf, sea: &Sea, lies: Lie, surf_turn: f32) -> Self {
        let look = &waves.look;
        let density = 1.0 - look.transparency.clamp(0.0, 1.0);
        let linear = |color: [f32; 3]| {
            srgb_to_linear(glam::Vec3::from_array(color).clamp(glam::Vec3::ZERO, glam::Vec3::ONE))
                .to_array()
        };
        let four = |[a, b, c]: [f32; 3], d: f32| [a, b, c, d];
        let (extinction, albedo) = water_optics(linear(look.color), density);
        let [cosine, sine] = waves.turn(&sea.made.look, sea.wind).to_array();
        let refraction = look.refraction.max(0.0);
        let surf = if lies.still {
            (waves.height_sigma() * SURF_HEIGHT).min(SURF_HIGHEST)
        } else {
            0.0
        };
        Self {
            extinction: four(
                extinction,
                caustic_strength(density) * look.caustics.max(0.0),
            ),
            scatter: four(albedo, shore_foam_width(look.wave_size)),
            surface: [
                whitecap_amount(look.wave_size),
                SUBSURFACE_STRENGTH * look.scattering.max(0.0),
                REFRACTION_TRAVEL * refraction,
                WATER_DISPERSION * refraction,
            ],
            look: [
                look.roughness.clamp(0.0, 1.0),
                look.reflectance.clamp(0.0, 1.0),
                look.shore_foam.max(0.0),
                look.foam.max(0.0),
            ],
            scatter_color: four(linear(look.scatter_color), 0.0),
            foam_color: four(linear(look.foam_color), surf_seconds(look).recip()),
            waves: waves.scales(&sea.made),
            sea: [cosine, sine, waves.height_sigma(), lies.level],
            level: [lies.risen, surf, surf_turn, f32::from(lies.still)],
        }
    }
}

struct Waters {
    sheets: Sheets,
    waves: Vec<WavesOf>,
    looks: HashMap<u64, u32>,
    bodies: Vec<(u32, SheetId)>,
    surf: HashMap<SheetId, f32>,
    uniforms: wgpu::Buffer,
    tiles: wgpu::Buffer,
}

#[derive(Clone, Copy, Debug, Default)]
pub(crate) struct SheetDraws {
    counts: [u32; TILE_SIZES],
    bounds_xz: Option<([f32; 2], [f32; 2])>,
}

impl SheetDraws {
    pub(crate) fn is_empty(&self) -> bool {
        self.counts.iter().all(|count| *count == 0)
    }

    pub(crate) fn intersects_xz(&self, min: [f32; 3], max: [f32; 3]) -> bool {
        let Some((smin, smax)) = self.bounds_xz else {
            return false;
        };
        smax[0] >= min[0] && smin[0] <= max[0] && smax[1] >= min[2] && smin[1] <= max[2]
    }
}

#[derive(Clone)]
pub(crate) struct WaterLayouts {
    mesh: wgpu::PipelineLayout,
    sheet: wgpu::PipelineLayout,
}

#[derive(Clone)]
pub(crate) struct WaterPipelines {
    pub(crate) mesh: wgpu::RenderPipeline,
    pub(crate) sheet: wgpu::RenderPipeline,
}

const WATER_DISPERSION: f32 = 0.02;

const SUBSURFACE_STRENGTH: f32 = 0.5;

const REFRACTION_TRAVEL: f32 = 0.28;

fn shore_foam_width(wave_size: f32) -> f32 {
    0.14 + wave_size.max(0.0) * 3.5
}

const SURF_HEIGHT: f32 = 1.4;
const SURF_HIGHEST: f32 = 0.45;

const DAMP: f32 = 0.1;
const WET_HEIGHT: f32 = 1.2;

fn surf_seconds(look: &WaterLook) -> f32 {
    (swell_seconds(look) * 1.5).clamp(2.0, 1.0e6)
}

const SURF_TURNS: f32 = 4096.0;

fn whitecap_amount(wave_size: f32) -> f32 {
    let t = ((wave_size - 0.056) / (0.252 - 0.056)).clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}

const CLEAR_EXTINCTION: [f32; 3] = [0.482, 0.118, 0.0464];

fn water_optics(color_linear: [f32; 3], density: f32) -> ([f32; 3], [f32; 3]) {
    let albedo = color_linear.map(|channel| channel.max(0.0).sqrt().clamp(0.02, 1.0));
    let peak = albedo[0].max(albedo[1]).max(albedo[2]).max(1.0e-3);
    let turbidity = 0.25 + (3.0 - 0.25) * density.clamp(0.0, 1.0);
    let mut extinction = [0.0_f32; 3];
    for channel in 0..3 {
        let tint = (albedo[channel] / peak).max(0.12);
        extinction[channel] = CLEAR_EXTINCTION[channel] / tint * turbidity;
    }
    (extinction, albedo)
}

pub(crate) struct Water {
    pub(crate) pipelines: WaterPipelines,
    pub(crate) layouts: WaterLayouts,
    depth_pipeline: wgpu::RenderPipeline,
    layout: wgpu::BindGroupLayout,
    depth_layout: wgpu::BindGroupLayout,
    uniforms: wgpu::Buffer,
    waters: RefCell<Waters>,
    tile_indices: wgpu::Buffer,
    tile_ranges: [std::ops::Range<u32>; TILE_SIZES],
    sampler: wgpu::Sampler,
    ocean_sampler: wgpu::Sampler,
    pub(crate) ocean: OceanWaves,
    pub(crate) waterside: Waterside,
    ripples: Ripples,
    pub(crate) scene_texture: wgpu::Texture,
    pub(crate) scene_view: wgpu::TextureView,
    depth_texture: wgpu::Texture,
    depth_view: wgpu::TextureView,
    pub(crate) bind_group: RefCell<wgpu::BindGroup>,
    depth_bind_group: wgpu::BindGroup,
    pub(crate) format: wgpu::TextureFormat,
    pub(crate) flow: Cell<[f32; 2]>,
    pub(crate) sea: RefCell<Sea>,
    pub(crate) elapsed: Cell<f32>,
}

impl Water {
    pub(crate) fn new(
        device: &wgpu::Device,
        camera_layout: &wgpu::BindGroupLayout,
        model_layout: &wgpu::BindGroupLayout,
        format: wgpu::TextureFormat,
        depth: &wgpu::TextureView,
        width: u32,
        height: u32,
    ) -> Self {
        let layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("water_bgl"),
            entries: &[
                layout::uniform(0, wgpu::ShaderStages::VERTEX_FRAGMENT),
                layout::texture(1, wgpu::ShaderStages::FRAGMENT),
                layout::sampler(2, wgpu::ShaderStages::VERTEX_FRAGMENT),
                layout::texture(3, wgpu::ShaderStages::FRAGMENT).unfilterable(),
                layout::texture(4, wgpu::ShaderStages::VERTEX_FRAGMENT).array(),
                layout::sampler(5, wgpu::ShaderStages::VERTEX_FRAGMENT),
                layout::storage(6, wgpu::ShaderStages::VERTEX_FRAGMENT),
                layout::texture(7, wgpu::ShaderStages::VERTEX).unfilterable(),
                layout::texture(8, wgpu::ShaderStages::VERTEX_FRAGMENT),
                layout::texture(9, wgpu::ShaderStages::VERTEX_FRAGMENT),
            ],
        });
        let depth_layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("water_depth_bgl"),
            entries: &[layout::depth_texture(0, wgpu::ShaderStages::FRAGMENT)
                .multisampled(scene_multisampled())],
        });
        let shader =
            crate::render::builtin_shaders::module(device, "water_shader", WATER_SHADER_SOURCE);
        let layout_of = |model| {
            device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
                label: Some("water_pipeline_layout"),
                bind_group_layouts: &[Some(camera_layout), model, Some(&layout)],
                immediate_size: 0,
            })
        };
        let layouts = WaterLayouts {
            mesh: layout_of(Some(model_layout)),
            sheet: layout_of(None),
        };
        let pipelines = create_water_pipelines(device, &layouts, &shader, format);
        let depth_shader = crate::render::builtin_shaders::module(
            device,
            "water_depth_shader",
            scene_sampled_shader(WATER_DEPTH_SHADER_SOURCE.get()),
        );
        let depth_pipeline_layout =
            device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
                label: Some("water_depth_pipeline_layout"),
                bind_group_layouts: &[Some(&depth_layout)],
                immediate_size: 0,
            });
        let depth_pipeline = device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label: Some("water_depth_pipeline"),
            layout: Some(&depth_pipeline_layout),
            vertex: wgpu::VertexState {
                module: &depth_shader,
                entry_point: Some("vs_main"),
                compilation_options: Default::default(),
                buffers: &[],
            },
            fragment: Some(wgpu::FragmentState {
                module: &depth_shader,
                entry_point: Some("fs_main"),
                compilation_options: Default::default(),
                targets: &[Some(wgpu::ColorTargetState {
                    format: wgpu::TextureFormat::R32Float,
                    blend: None,
                    write_mask: wgpu::ColorWrites::RED,
                })],
            }),
            primitive: Default::default(),
            depth_stencil: None,
            multisample: Default::default(),
            multiview_mask: None,
            cache: pipeline_cache::current().as_ref(),
        });
        let uniforms = buffers::uniform(
            device,
            "water_uniforms",
            std::mem::size_of::<WaterFrame>() as u64,
        );
        let sampler = device.create_sampler(&wgpu::SamplerDescriptor {
            label: Some("water_scene_sampler"),
            address_mode_u: wgpu::AddressMode::ClampToEdge,
            address_mode_v: wgpu::AddressMode::ClampToEdge,
            mag_filter: wgpu::FilterMode::Linear,
            min_filter: wgpu::FilterMode::Linear,
            ..Default::default()
        });
        let ocean_sampler = device.create_sampler(&wgpu::SamplerDescriptor {
            label: Some("ocean_sampler"),
            address_mode_u: wgpu::AddressMode::Repeat,
            address_mode_v: wgpu::AddressMode::Repeat,
            mag_filter: wgpu::FilterMode::Linear,
            min_filter: wgpu::FilterMode::Linear,
            mipmap_filter: wgpu::MipmapFilterMode::Linear,
            anisotropy_clamp: 4,
            ..Default::default()
        });
        let ocean = OceanWaves::new(device);
        let (scene_texture, scene_view) = water_scene_target(device, format, width, height);
        let (depth_texture, depth_view) = water_depth_target(device, width, height);
        let waters = Waters {
            sheets: Sheets::new(device),
            waves: vec![WavesOf::new(WaterLook::default())],
            looks: HashMap::new(),
            bodies: Vec::new(),
            surf: HashMap::new(),
            uniforms: looks_buffer(device, 8),
            tiles: tiles_buffer(device, 256),
        };
        let waterside = Waterside::new(device);
        let ripples = Ripples::new(device, &waterside);
        let (indices, tile_ranges) = tile_indices();
        let tile_indices = device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
            label: Some("water_tile_indices"),
            contents: bytemuck::cast_slice(&indices),
            usage: wgpu::BufferUsages::INDEX,
        });
        let bind_group = water_bind_group(
            device,
            &layout,
            &uniforms,
            &scene_view,
            &sampler,
            &depth_view,
            &ocean,
            &ocean_sampler,
            &waters,
            &ripples,
        );
        let depth_bind_group = water_depth_bind_group(device, &depth_layout, depth);
        Self {
            pipelines,
            layouts,
            depth_pipeline,
            layout,
            depth_layout,
            uniforms,
            waters: RefCell::new(waters),
            tile_indices,
            tile_ranges,
            sampler,
            ocean_sampler,
            ocean,
            waterside,
            ripples,
            scene_texture,
            scene_view,
            depth_texture,
            depth_view,
            bind_group: RefCell::new(bind_group),
            depth_bind_group,
            format,
            flow: Cell::new([0.0; 2]),
            sea: RefCell::default(),
            elapsed: Cell::new(0.0),
        }
    }

    pub fn resize(
        &mut self,
        device: &wgpu::Device,
        depth: &wgpu::TextureView,
        width: u32,
        height: u32,
    ) {
        (self.scene_texture, self.scene_view) =
            water_scene_target(device, self.format, width, height);
        (self.depth_texture, self.depth_view) = water_depth_target(device, width, height);
        self.rebind(device);
        self.depth_bind_group = water_depth_bind_group(device, &self.depth_layout, depth);
    }

    fn rebind(&self, device: &wgpu::Device) {
        *self.bind_group.borrow_mut() = water_bind_group(
            device,
            &self.layout,
            &self.uniforms,
            &self.scene_view,
            &self.sampler,
            &self.depth_view,
            &self.ocean,
            &self.ocean_sampler,
            &self.waters.borrow(),
            &self.ripples,
        );
    }

    pub(crate) fn sync<'a>(
        &self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        sheets: impl Iterator<Item = WaterSheet<'a>>,
        pools: impl Iterator<Item = (u64, WaterLook)>,
    ) {
        let mut waters = self.waters.borrow_mut();
        let waters = &mut *waters;
        let known = std::mem::take(&mut waters.waves);
        waters.looks.clear();
        waters.bodies.clear();
        let mut waves = vec![WavesOf::new(WaterLook::default())];
        let mut look_of = |look: WaterLook| {
            let index = waves.len() as u32;
            let same = known.get(waves.len()).filter(|known| known.look == look);
            waves.push(same.copied().unwrap_or_else(|| WavesOf::new(look)));
            index
        };
        for (id, look) in pools {
            waters.looks.insert(id, look_of(look));
        }
        let bodies = &mut waters.bodies;
        let sheets = sheets.map(|sheet| {
            let index = look_of(sheet.look);
            bodies.push((index, sheet.id));
            (sheet, index)
        });
        let grown = waters.sheets.sync(device, queue, sheets);
        waters.waves = waves;
        let room = waters.uniforms.size() as usize / std::mem::size_of::<WaterBodyUniform>();
        let short = waters.waves.len() > room;
        if short {
            waters.uniforms = looks_buffer(device, waters.waves.len().next_power_of_two());
        }
        if grown || short {
            *self.bind_group.borrow_mut() = water_bind_group(
                device,
                &self.layout,
                &self.uniforms,
                &self.scene_view,
                &self.sampler,
                &self.depth_view,
                &self.ocean,
                &self.ocean_sampler,
                waters,
                &self.ripples,
            );
        }
    }

    pub(crate) fn update(
        &self,
        queue: &wgpu::Queue,
        elapsed: f32,
        sequence: Option<u64>,
        eye: glam::Vec3,
        depth_terms: [f32; 2],
        width: u32,
        height: u32,
    ) {
        let mut waters = self.waters.borrow_mut();
        let sea = self.sea.borrow();
        self.ocean.update(queue, &sea);
        let passed = (elapsed - self.elapsed.replace(elapsed)).clamp(0.0, 1.0);
        const PATTERNS: u64 = 64;
        let pattern = sequence.unwrap_or((elapsed.max(0.0) * 60.0) as u64) % PATTERNS;
        let frame = WaterFrame {
            time: [
                elapsed,
                f32::from(waters.sheets.hold(eye)),
                passed,
                pattern as f32,
            ],
            screen: [
                width as f32,
                height as f32,
                1.0 / width.max(1) as f32,
                1.0 / height.max(1) as f32,
            ],
            depth_params: [
                depth_terms[0],
                depth_terms[1],
                crate::settings::current().profile().water_detail as f32,
                0.0,
            ],
            ocean: std::array::from_fn(|cascade| {
                [
                    1.0 / PATCH_SIZES[cascade],
                    sea.made.variances[cascade],
                    0.0,
                    0.0,
                ]
            }),
            ripples: self.ripples.place(),
        };
        self.waterside.ask(eye, waters.sheets.version(), |window| {
            waters.sheets.beside(window, &|look| {
                let waves = &waters.waves[look as usize];
                DAMP + waves.height_sigma().min(0.4) * WET_HEIGHT
            })
        });
        queue.write_buffer(&self.uniforms, 0, bytemuck::bytes_of(&frame));
        let mut lies = vec![(Lie::default(), 0.0); waters.waves.len()];
        let Waters {
            sheets,
            waves,
            bodies,
            surf,
            uniforms,
            ..
        } = &mut *waters;
        for (look, id) in bodies.iter() {
            let look = *look as usize;
            let turn = surf.entry(*id).or_default();
            *turn = (*turn + passed / surf_seconds(&waves[look].look)) % SURF_TURNS;
            lies[look] = (sheets.lies(*id), *turn);
        }
        if surf.len() > bodies.len() {
            surf.retain(|id, _| bodies.iter().any(|(_, body)| body == id));
        }
        let bodies: Vec<WaterBodyUniform> = waves
            .iter()
            .zip(lies)
            .map(|(waves, (lies, turn))| WaterBodyUniform::new(waves, &sea, lies, turn))
            .collect();
        queue.write_buffer(uniforms, 0, bytemuck::cast_slice(&bodies));
    }

    pub(crate) fn run(
        &self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        encoder: &mut wgpu::CommandEncoder,
    ) {
        self.ocean.run(encoder);
        let views = || self.waters.borrow().sheets.views();
        self.waterside.run(device, queue, encoder, views);
        self.ripples.run(encoder);
    }

    pub(crate) fn stir(&self, queue: &wgpu::Queue, eye: glam::Vec3, seconds: f32, stirs: &[Stir]) {
        let detail = crate::settings::current().profile().water_detail;
        let stirs = if detail > 1 { stirs } else { &[] };
        self.ripples.stir(queue, eye, seconds, stirs);
    }

    pub(crate) fn wets_the_ground(&self) -> bool {
        !self.waters.borrow().sheets.is_empty()
    }

    pub(crate) fn see(
        &self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        eye: glam::Vec3,
        frustum: &Frustum,
    ) -> SheetDraws {
        let mut waters = self.waters.borrow_mut();
        if waters.sheets.is_empty() {
            return SheetDraws::default();
        }
        let waters = &mut *waters;
        let tiles = waters.sheets.tiles(&SheetView {
            eye,
            frustum,
            wave_reach: &|look| wave_reach(waters.waves[look as usize].height_sigma()),
        });
        let counts = tiles.each_ref().map(|tiles| tiles.len() as u32);
        let count = counts.iter().sum::<u32>() as usize;
        let bytes = std::mem::size_of::<SheetTile>() * count;
        if bytes as u64 > waters.tiles.size() {
            waters.tiles = tiles_buffer(device, count.next_power_of_two());
        }
        let mut min_xz = [f32::INFINITY; 2];
        let mut max_xz = [f32::NEG_INFINITY; 2];
        if let Some(bytes) = wgpu::BufferSize::new(bytes as u64)
            && let Some(mut room) = queue.write_buffer_with(&waters.tiles, 0, bytes)
        {
            let mut from = 0;
            for tiles in tiles {
                for tile in tiles {
                    let (lo, hi) = tile.xz_bounds();
                    min_xz[0] = min_xz[0].min(lo[0]);
                    min_xz[1] = min_xz[1].min(lo[1]);
                    max_xz[0] = max_xz[0].max(hi[0]);
                    max_xz[1] = max_xz[1].max(hi[1]);
                }
                let tiles: &[u8] = bytemuck::cast_slice(tiles);
                room.slice(from..from + tiles.len()).copy_from_slice(tiles);
                from += tiles.len();
            }
        }
        let bounds_xz = (min_xz[0] <= max_xz[0]).then_some((min_xz, max_xz));
        SheetDraws { counts, bounds_xz }
    }

    pub(crate) fn draw(
        &self,
        pass: &mut wgpu::RenderPass<'_>,
        pipelines: &WaterPipelines,
        meshes: &[&GpuMesh],
        sheets: SheetDraws,
    ) {
        let waters = self.waters.borrow();
        pass.set_bind_group(2, &*self.bind_group.borrow(), &[]);
        if !sheets.is_empty() {
            pass.set_pipeline(&pipelines.sheet);
            pass.set_vertex_buffer(0, Some(waters.tiles.slice(..)));
            pass.set_index_buffer(self.tile_indices.slice(..), wgpu::IndexFormat::Uint16);
            let mut first = 0;
            for (range, count) in self.tile_ranges.iter().zip(sheets.counts) {
                if count > 0 {
                    pass.draw_indexed(range.clone(), 0, first..first + count);
                }
                first += count;
            }
        }
        if !meshes.is_empty() {
            pass.set_pipeline(&pipelines.mesh);
        }
        for mesh in meshes {
            let look = waters.looks.get(&mesh.id).copied().unwrap_or(0);
            pass.set_bind_group(1, mesh.bind_group(), &[]);
            pass.set_vertex_buffer(0, Some(mesh.geometry.vbuf.slice(..)));
            pass.set_index_buffer(mesh.geometry.ibuf.slice(..), wgpu::IndexFormat::Uint32);
            pass.draw_indexed(0..mesh.geometry.index_count, 0, look..look + 1);
        }
    }

    pub(crate) fn resolve_depth(&self, encoder: &mut wgpu::CommandEncoder) {
        let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
            label: Some("water_depth_resolve_pass"),
            color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                depth_slice: None,
                view: &self.depth_view,
                resolve_target: None,
                ops: wgpu::Operations {
                    load: wgpu::LoadOp::Clear(wgpu::Color::WHITE),
                    store: wgpu::StoreOp::Store,
                },
            })],
            timestamp_writes: crate::render::gpu_scopes::render("water_depth_resolve_pass"),
            ..Default::default()
        });
        pass.set_pipeline(&self.depth_pipeline);
        pass.set_bind_group(0, &self.depth_bind_group, &[]);
        pass.draw(0..3, 0..1);
    }
}

fn looks_buffer(device: &wgpu::Device, looks: usize) -> wgpu::Buffer {
    buffers::storage(
        device,
        "water_bodies",
        (looks * std::mem::size_of::<WaterBodyUniform>()) as u64,
    )
}

fn tiles_buffer(device: &wgpu::Device, tiles: usize) -> wgpu::Buffer {
    device.create_buffer(&wgpu::BufferDescriptor {
        label: Some("water_tiles"),
        size: (tiles * std::mem::size_of::<SheetTile>()) as u64,
        usage: wgpu::BufferUsages::VERTEX | wgpu::BufferUsages::COPY_DST,
        mapped_at_creation: false,
    })
}

pub(crate) fn create_water_pipelines(
    device: &wgpu::Device,
    layouts: &WaterLayouts,
    shader: &wgpu::ShaderModule,
    format: wgpu::TextureFormat,
) -> WaterPipelines {
    let targets = [
        Some(wgpu::ColorTargetState {
            format,
            blend: Some(wgpu::BlendState::REPLACE),
            write_mask: wgpu::ColorWrites::ALL,
        }),
        None,
        Some(wgpu::ColorTargetState {
            format: MOTION_FORMAT,
            blend: None,
            write_mask: wgpu::ColorWrites::ALL,
        }),
    ];
    let pipeline = |label, layout, entry, buffer| {
        device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label: Some(label),
            layout: Some(layout),
            vertex: wgpu::VertexState {
                module: shader,
                entry_point: Some(entry),
                compilation_options: Default::default(),
                buffers: &[Some(buffer)],
            },
            fragment: Some(wgpu::FragmentState {
                module: shader,
                entry_point: Some("fs_main"),
                compilation_options: Default::default(),
                targets: if scene_multisampled() {
                    &targets[..2]
                } else {
                    &targets
                },
            }),
            primitive: wgpu::PrimitiveState {
                cull_mode: None,
                ..Default::default()
            },
            depth_stencil: Some(wgpu::DepthStencilState {
                format: DEPTH_FORMAT,
                depth_write_enabled: Some(true),
                depth_compare: Some(DEPTH_NEARER),
                stencil: Default::default(),
                bias: Default::default(),
            }),
            multisample: wgpu::MultisampleState {
                count: sample_count(),
                ..Default::default()
            },
            multiview_mask: None,
            cache: pipeline_cache::current().as_ref(),
        })
    };
    WaterPipelines {
        mesh: pipeline(
            "water_pipeline",
            &layouts.mesh,
            "vs_main",
            wgpu::VertexBufferLayout {
                array_stride: std::mem::size_of::<Vertex>() as u64,
                step_mode: wgpu::VertexStepMode::Vertex,
                attributes: &Vertex::ATTRIBUTES,
            },
        ),
        sheet: pipeline(
            "water_sheet_pipeline",
            &layouts.sheet,
            "vs_sheet",
            wgpu::VertexBufferLayout {
                array_stride: std::mem::size_of::<SheetTile>() as u64,
                step_mode: wgpu::VertexStepMode::Instance,
                attributes: &SheetTile::ATTRIBUTES,
            },
        ),
    }
}

fn water_scene_target(
    device: &wgpu::Device,
    format: wgpu::TextureFormat,
    width: u32,
    height: u32,
) -> (wgpu::Texture, wgpu::TextureView) {
    let texture = device.create_texture(&wgpu::TextureDescriptor {
        label: Some("water_scene_color"),
        size: wgpu::Extent3d {
            width: width.max(1),
            height: height.max(1),
            depth_or_array_layers: 1,
        },
        mip_level_count: 1,
        sample_count: 1,
        dimension: wgpu::TextureDimension::D2,
        format,
        usage: wgpu::TextureUsages::RENDER_ATTACHMENT
            | wgpu::TextureUsages::TEXTURE_BINDING
            | wgpu::TextureUsages::COPY_DST,
        view_formats: &[],
        texture_binding_view_dimension: None,
    });
    let view = texture.create_view(&Default::default());
    (texture, view)
}

fn water_depth_target(
    device: &wgpu::Device,
    width: u32,
    height: u32,
) -> (wgpu::Texture, wgpu::TextureView) {
    let texture = device.create_texture(&wgpu::TextureDescriptor {
        label: Some("water_scene_depth"),
        size: wgpu::Extent3d {
            width: width.max(1),
            height: height.max(1),
            depth_or_array_layers: 1,
        },
        mip_level_count: 1,
        sample_count: 1,
        dimension: wgpu::TextureDimension::D2,
        format: wgpu::TextureFormat::R32Float,
        usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::TEXTURE_BINDING,
        view_formats: &[],
        texture_binding_view_dimension: None,
    });
    let view = texture.create_view(&Default::default());
    (texture, view)
}

fn water_depth_bind_group(
    device: &wgpu::Device,
    layout: &wgpu::BindGroupLayout,
    depth: &wgpu::TextureView,
) -> wgpu::BindGroup {
    device.create_bind_group(&wgpu::BindGroupDescriptor {
        label: Some("water_depth_bg"),
        layout,
        entries: &[bind::view(0, depth)],
    })
}

fn water_bind_group(
    device: &wgpu::Device,
    layout: &wgpu::BindGroupLayout,
    uniforms: &wgpu::Buffer,
    scene: &wgpu::TextureView,
    scene_sampler: &wgpu::Sampler,
    depth: &wgpu::TextureView,
    ocean: &OceanWaves,
    ocean_sampler: &wgpu::Sampler,
    waters: &Waters,
    ripples: &Ripples,
) -> wgpu::BindGroup {
    let [heights, flow] = waters.sheets.views();
    device.create_bind_group(&wgpu::BindGroupDescriptor {
        label: Some("water_bg"),
        layout,
        entries: &[
            bind::buffer(0, uniforms),
            bind::view(1, scene),
            bind::sampler(2, scene_sampler),
            bind::view(3, depth),
            bind::view(4, &ocean.view),
            bind::sampler(5, ocean_sampler),
            bind::buffer(6, &waters.uniforms),
            bind::view(7, &heights),
            bind::view(8, &flow),
            bind::view(9, &ripples.view),
        ],
    })
}

#[cfg(test)]
mod tests;
