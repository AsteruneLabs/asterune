use std::cell::{Cell, RefCell};
use std::ops::Range;

use asterune_terrain::surface::SurfaceVertex;
use glam::Mat4;
use wgpu::util::{DeviceExt, DrawIndexedIndirectArgs};

use crate::render::{bind, layout};

pub(crate) const RELIEF_REACH: f32 = 24.0;
pub(crate) const DEEPEST: f32 = 0.12;

/// The patches there is room for with their sides halved once, twice and so
/// on. Must match `ROOM` in `shaders/terrain_relief.wgsl`.
const ROOM: [u32; 4] = [65_536, 32_768, 16_384, 8_192];
const UNCUT_STEP: u32 = 65_536;
const PATCH_BYTES: u64 = 80;
const JOB_TRIANGLES: u32 = 64;

/// Must match `TerrainPatchIn` in `shaders/terrain_surface.wgsl` and `Patch`
/// in `shaders/terrain_relief.wgsl`.
const PATCH_ATTRIBUTES: [wgpu::VertexAttribute; 7] = wgpu::vertex_attr_array![
    1 => Float32x3,
    2 => Float32x3,
    3 => Float32x3,
    4 => Uint32x3,
    5 => Uint32x3,
    6 => Uint32x3,
    7 => Uint32x2,
];
const GRID_ATTRIBUTES: [wgpu::VertexAttribute; 1] = wgpu::vertex_attr_array![0 => Uint8x4];

pub(crate) fn patch_layouts() -> [Option<wgpu::VertexBufferLayout<'static>>; 2] {
    [
        Some(wgpu::VertexBufferLayout {
            array_stride: 4,
            step_mode: wgpu::VertexStepMode::Vertex,
            attributes: &GRID_ATTRIBUTES,
        }),
        Some(wgpu::VertexBufferLayout {
            array_stride: PATCH_BYTES,
            step_mode: wgpu::VertexStepMode::Instance,
            attributes: &PATCH_ATTRIBUTES,
        }),
    ]
}

/// Must match `Job` in `shaders/terrain_relief.wgsl`.
#[repr(C)]
#[derive(Clone, Copy, bytemuck::Pod, bytemuck::Zeroable)]
struct Job {
    origin: [f32; 3],
    cell: f32,
    morph: [f32; 2],
    first: u32,
    base: u32,
    triangles: u32,
    pad: [u32; 3],
}

pub(crate) struct NearChunk {
    pub(crate) origin: [f32; 3],
    pub(crate) cell: f32,
    pub(crate) morph: [f32; 2],
    pub(crate) indices: Range<u32>,
    pub(crate) base: u32,
}

fn grids() -> (Vec<[u8; 4]>, Vec<u16>, [Range<u32>; 5]) {
    let mut vertices = Vec::new();
    let mut indices = Vec::new();
    let parts = std::array::from_fn(|halvings| {
        let steps = 1u8 << halvings;
        let first = indices.len() as u32;
        let mut rows = Vec::new();
        for z in 0..=steps {
            rows.push(vertices.len() as u16);
            vertices.extend((0..=steps - z).map(|y| [y, z, steps, 0]));
        }
        for z in 0..usize::from(steps) {
            let (row, next) = (rows[z], rows[z + 1]);
            let wide = u16::from(steps) - z as u16;
            for y in 0..wide {
                indices.extend([row + y, row + y + 1, next + y]);
                if y + 1 < wide {
                    indices.extend([row + y + 1, next + y + 1, next + y]);
                }
            }
        }
        first..indices.len() as u32
    });
    (vertices, indices, parts)
}

pub(crate) struct ReliefPass {
    layout: wgpu::BindGroupLayout,
    pipeline: wgpu::ComputePipeline,
    uniforms: wgpu::Buffer,
    lists: RefCell<Option<Lists>>,
    listed: Cell<bool>,
}

type ReliefGroupKey = (wgpu::Buffer, wgpu::Buffer, usize, usize);

struct Lists {
    jobs: wgpu::Buffer,
    draws: wgpu::Buffer,
    patches: wgpu::Buffer,
    grid_vertices: wgpu::Buffer,
    grid_indices: wgpu::Buffer,
    draws_init: Vec<u8>,
    jobs_scratch: Vec<u8>,
    runs_scratch: Vec<Range<usize>>,
    groups: Vec<(ReliefGroupKey, wgpu::BindGroup)>,
}

fn patches_size(device: &wgpu::Device, triangles: u32) -> u64 {
    let uncut = triangles.max(1).next_multiple_of(UNCUT_STEP);
    let patches = ROOM.iter().sum::<u32>() + uncut;
    let most = device.limits().max_storage_buffer_binding_size / PATCH_BYTES;
    u64::from(patches).min(most) * PATCH_BYTES
}

fn patches_buffer(device: &wgpu::Device, size: u64) -> wgpu::Buffer {
    device.create_buffer(&wgpu::BufferDescriptor {
        label: Some("terrain_relief_patches"),
        size,
        usage: wgpu::BufferUsages::STORAGE | wgpu::BufferUsages::VERTEX,
        mapped_at_creation: false,
    })
}

impl Lists {
    fn new(device: &wgpu::Device) -> Self {
        let (vertices, indices, parts) = grids();
        let draws_init: Vec<u8> = parts
            .iter()
            .flat_map(|part| {
                DrawIndexedIndirectArgs {
                    index_count: part.len() as u32,
                    instance_count: 0,
                    first_index: part.start,
                    base_vertex: 0,
                    first_instance: 0,
                }
                .as_bytes()
                .to_vec()
            })
            .collect();
        Self {
            jobs: jobs_buffer(device, 64 * 1024),
            draws: device.create_buffer(&wgpu::BufferDescriptor {
                label: Some("terrain_relief_draws"),
                size: (parts.len() * size_of::<DrawIndexedIndirectArgs>()) as u64,
                usage: wgpu::BufferUsages::STORAGE
                    | wgpu::BufferUsages::INDIRECT
                    | wgpu::BufferUsages::COPY_DST
                    | wgpu::BufferUsages::COPY_SRC,
                mapped_at_creation: false,
            }),
            patches: patches_buffer(device, patches_size(device, 0)),
            grid_vertices: device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
                label: Some("terrain_relief_grid"),
                contents: bytemuck::cast_slice(&vertices),
                usage: wgpu::BufferUsages::VERTEX,
            }),
            grid_indices: device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
                label: Some("terrain_relief_grid_indices"),
                contents: bytemuck::cast_slice(&indices),
                usage: wgpu::BufferUsages::INDEX,
            }),
            draws_init,
            jobs_scratch: Vec::new(),
            runs_scratch: Vec::new(),
            groups: Vec::new(),
        }
    }
}

fn jobs_buffer(device: &wgpu::Device, size: u64) -> wgpu::Buffer {
    device.create_buffer(&wgpu::BufferDescriptor {
        label: Some("terrain_relief_jobs"),
        size,
        usage: wgpu::BufferUsages::STORAGE | wgpu::BufferUsages::COPY_DST,
        mapped_at_creation: false,
    })
}

impl ReliefPass {
    pub(crate) fn new(device: &wgpu::Device, look: &wgpu::BindGroupLayout) -> Self {
        let compute = wgpu::ShaderStages::COMPUTE;
        let layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("terrain_relief"),
            entries: &[
                layout::uniform(0, compute),
                layout::storage(1, compute),
                layout::storage(2, compute),
                layout::storage(3, compute),
                layout::storage_mut(4, compute),
                layout::storage_mut(5, compute),
            ],
        });
        let shader = crate::render::builtin_shaders::module(
            device,
            "terrain_relief",
            crate::render::shaders::TERRAIN_RELIEF_SHADER_SOURCE,
        );
        let pipeline_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("terrain_relief"),
            bind_group_layouts: &[Some(&layout), None, Some(look)],
            immediate_size: 0,
        });
        let pipeline = device.create_compute_pipeline(&wgpu::ComputePipelineDescriptor {
            label: Some("terrain_relief"),
            layout: Some(&pipeline_layout),
            module: &shader,
            entry_point: Some("cs_relief"),
            compilation_options: Default::default(),
            cache: crate::render::gfx::pipeline_cache::current().as_ref(),
        });
        Self {
            layout,
            pipeline,
            uniforms: device.create_buffer(&wgpu::BufferDescriptor {
                label: Some("terrain_relief"),
                size: size_of::<[f32; 16]>() as u64,
                usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
                mapped_at_creation: false,
            }),
            lists: RefCell::default(),
            listed: Cell::new(false),
        }
    }

    pub(crate) fn listed(&self) -> bool {
        self.listed.get()
    }

    pub(crate) fn forget(&self) {
        self.listed.set(false);
        if let Some(lists) = &mut *self.lists.borrow_mut() {
            lists.groups.clear();
        }
    }

    pub(crate) fn list(
        &self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        encoder: &mut wgpu::CommandEncoder,
        look: &wgpu::BindGroup,
        view_projection: Mat4,
        pages: &[(&wgpu::Buffer, &wgpu::Buffer, Vec<NearChunk>)],
    ) {
        let mut lists = self.lists.borrow_mut();
        let lists = lists.get_or_insert_with(|| Lists::new(device));
        let align = device.limits().min_storage_buffer_offset_alignment as usize;
        lists.jobs_scratch.clear();
        lists.runs_scratch.clear();
        let mut looked_at = 0;
        for (_, _, chunks) in pages {
            let aligned = lists.jobs_scratch.len().next_multiple_of(align);
            lists.jobs_scratch.resize(aligned, 0);
            let start = lists.jobs_scratch.len();
            for chunk in chunks {
                let triangles = chunk.indices.len() as u32 / 3;
                looked_at += triangles;
                for from in (0..triangles).step_by(JOB_TRIANGLES as usize) {
                    lists
                        .jobs_scratch
                        .extend_from_slice(bytemuck::bytes_of(&Job {
                            origin: chunk.origin,
                            cell: chunk.cell,
                            morph: chunk.morph,
                            first: chunk.indices.start + from * 3,
                            base: chunk.base,
                            triangles: (triangles - from).min(JOB_TRIANGLES),
                            pad: [0; 3],
                        }));
                }
            }
            lists.runs_scratch.push(start..lists.jobs_scratch.len());
        }
        if lists.jobs_scratch.is_empty() {
            lists.groups.clear();
            return;
        }
        if lists.jobs.size() < lists.jobs_scratch.len() as u64 {
            lists.jobs = jobs_buffer(
                device,
                (lists.jobs_scratch.len() as u64).next_power_of_two(),
            );
            lists.groups.clear();
        }
        let room = patches_size(device, looked_at);
        if lists.patches.size() < room {
            lists.patches = patches_buffer(device, room);
            lists.groups.clear();
        }
        queue.write_buffer(&lists.jobs, 0, &lists.jobs_scratch);
        queue.write_buffer(
            &self.uniforms,
            0,
            bytemuck::cast_slice(&view_projection.to_cols_array()),
        );
        queue.write_buffer(&lists.draws, 0, &lists.draws_init);

        let mut pass = encoder.begin_compute_pass(&wgpu::ComputePassDescriptor {
            label: Some("terrain_relief"),
            timestamp_writes: crate::render::gpu_scopes::compute("terrain_relief"),
        });
        pass.set_pipeline(&self.pipeline);
        pass.set_bind_group(2, look, &[]);
        let mut at = 0;
        for ((vertices, indices, _), run) in pages.iter().zip(lists.runs_scratch.iter()) {
            if run.is_empty() {
                continue;
            }
            let key = (
                (*vertices).clone(),
                (*indices).clone(),
                run.start,
                run.len(),
            );
            if lists.groups.get(at).is_none_or(|(held, _)| *held != key) {
                let group = device.create_bind_group(&wgpu::BindGroupDescriptor {
                    label: Some("terrain_relief"),
                    layout: &self.layout,
                    entries: &[
                        bind::buffer(0, &self.uniforms),
                        bind::buffer(1, vertices),
                        bind::buffer(2, indices),
                        wgpu::BindGroupEntry {
                            binding: 3,
                            resource: wgpu::BindingResource::Buffer(wgpu::BufferBinding {
                                buffer: &lists.jobs,
                                offset: run.start as u64,
                                size: wgpu::BufferSize::new(run.len() as u64),
                            }),
                        },
                        bind::buffer(4, &lists.draws),
                        bind::buffer(5, &lists.patches),
                    ],
                });
                lists.groups.truncate(at);
                lists.groups.push((key, group));
            }
            pass.set_bind_group(0, &lists.groups[at].1, &[]);
            at += 1;
            pass.dispatch_workgroups((run.len() / size_of::<Job>()) as u32, 1, 1);
        }
        drop(pass);
        lists.groups.truncate(at);
        self.listed.set(true);
    }

    pub(crate) fn draw(&self, pass: &mut wgpu::RenderPass<'_>) {
        let lists = self.lists.borrow();
        let Some(lists) = lists.as_ref().filter(|_| self.listed()) else {
            return;
        };
        pass.set_vertex_buffer(0, Some(lists.grid_vertices.slice(..)));
        pass.set_index_buffer(lists.grid_indices.slice(..), wgpu::IndexFormat::Uint16);
        let uncut = lists.patches.size() / PATCH_BYTES - u64::from(ROOM.iter().sum::<u32>());
        let mut start = 0;
        for (at, room) in std::iter::once(uncut)
            .chain(ROOM.map(u64::from))
            .enumerate()
        {
            let end = start + room * PATCH_BYTES;
            pass.set_vertex_buffer(1, Some(lists.patches.slice(start..end)));
            pass.draw_indexed_indirect(
                &lists.draws,
                (at * size_of::<DrawIndexedIndirectArgs>()) as u64,
            );
            start = end;
        }
    }
}

const _: () = assert!(size_of::<SurfaceVertex>() == 32);
const _: () = assert!(size_of::<Job>() == 48);

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn grid_preserves_triangle_coverage_and_winding() {
        let (vertices, indices, parts) = grids();
        for (halvings, part) in parts.into_iter().enumerate() {
            let steps = 1i32 << halvings;
            let indices = &indices[part.start as usize..part.end as usize];
            assert_eq!(indices.len() as i32, steps * steps * 3);
            for triangle in indices.chunks(3) {
                let [a, b, c] = [0, 1, 2].map(|at| {
                    let [y, z, of, _] = vertices[usize::from(triangle[at])].map(i32::from);
                    assert_eq!(of, steps);
                    (y, z)
                });
                let area = (b.0 - a.0) * (c.1 - a.1) - (b.1 - a.1) * (c.0 - a.0);
                assert_eq!(area, 1, "{triangle:?} of {steps}");
            }
        }
    }
}
