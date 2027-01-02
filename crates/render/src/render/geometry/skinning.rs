use std::rc::Rc;

use asterune_runtime::instance::RenderVertex;
use asterune_runtime::instance::geometry::deform::SkinBinding;
use glam::{Mat4, Vec3};
use wgpu::util::DeviceExt;

use crate::mesh::Vertex;
use crate::render::geometry::mesh::{Geometry, PREVIOUS_POSITIONS_FORMAT};
use crate::render::gfx::{Gfx, pipeline_cache};
use crate::render::shaders::Wgsl;
use crate::render::{bind, buffers, layout};

const SKINNING_SHADER: Wgsl = Wgsl::new(|| wgsl!("skinning"));
const WORKGROUP: u32 = 64;
const POSE_HEADER: usize = 2;

type Job = (wgpu::BindGroup, u32);

#[derive(Default)]
pub(crate) struct PendingSkinning(
    std::cell::RefCell<
        Option<(
            wgpu::ComputePipeline,
            std::collections::HashMap<u64, Job>,
            std::collections::HashMap<u64, Job>,
        )>,
    >,
);

impl PendingSkinning {
    pub(crate) fn encode(&self, encoder: &mut wgpu::CommandEncoder) {
        let mut pending = self.0.borrow_mut();
        let Some((pipeline, jobs, last)) = pending
            .as_mut()
            .filter(|(_, jobs, last)| !jobs.is_empty() || !last.is_empty())
        else {
            return;
        };
        let mut pass = encoder.begin_compute_pass(&wgpu::ComputePassDescriptor {
            label: Some("skinning"),
            timestamp_writes: crate::render::gpu_scopes::compute("skinning"),
        });
        pass.set_pipeline(pipeline);
        let settling = last.iter().filter(|(id, _)| !jobs.contains_key(id));
        for (_, (bind_group, groups)) in jobs.iter().chain(settling) {
            pass.set_bind_group(0, bind_group, &[]);
            pass.dispatch_workgroups(*groups, 1, 1);
        }
        drop(pass);
        *last = std::mem::take(jobs);
    }
}

pub struct GpuSkinning {
    layout: wgpu::BindGroupLayout,
    pipeline: wgpu::ComputePipeline,
}

pub struct SkinnedMesh {
    pub geometry: Rc<Geometry>,
    pose: wgpu::Buffer,
    bind_group: wgpu::BindGroup,
    bones: usize,
    pub bake: u64,
    pub binding: u64,
    pub revision: u64,
    fresh: std::cell::Cell<bool>,
}

check_on_demand!(|gfx| drop(GpuSkinning::new(&gfx.device)));

impl GpuSkinning {
    pub fn supported(device: &wgpu::Device) -> bool {
        if asterune_env::GPU_SKINNING.toggle() == Some(false) {
            return false;
        }
        let limits = device.limits();
        limits.max_storage_buffers_per_shader_stage >= 3
            && limits.max_compute_invocations_per_workgroup >= WORKGROUP
            && limits.max_compute_workgroups_per_dimension > 0
    }

    pub fn new(device: &wgpu::Device) -> Self {
        let layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("skinning_bgl"),
            entries: &[
                layout::storage(0, wgpu::ShaderStages::COMPUTE),
                layout::storage(1, wgpu::ShaderStages::COMPUTE),
                layout::storage_mut(2, wgpu::ShaderStages::COMPUTE),
                layout::storage_texture(3, wgpu::ShaderStages::COMPUTE, PREVIOUS_POSITIONS_FORMAT),
            ],
        });
        let module = crate::render::builtin_shaders::module(device, "skinning", SKINNING_SHADER);
        let pipeline_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("skinning_layout"),
            bind_group_layouts: &[Some(&layout)],
            immediate_size: 0,
        });
        let pipeline = device.create_compute_pipeline(&wgpu::ComputePipelineDescriptor {
            label: Some("skinning"),
            layout: Some(&pipeline_layout),
            module: &module,
            entry_point: Some("main"),
            compilation_options: Default::default(),
            cache: pipeline_cache::current().as_ref(),
        });
        Self { layout, pipeline }
    }

    pub fn source(
        &self,
        gfx: &Gfx,
        vertices: &[RenderVertex],
        binding: &SkinBinding,
    ) -> Rc<wgpu::Buffer> {
        let mut words: Vec<[f32; 4]> = Vec::with_capacity(vertices.len().max(1) * 4);
        for (index, vertex) in vertices.iter().enumerate() {
            let [px, py, pz] = vertex.position;
            let [nx, ny, nz] = vertex.normal;
            let [u, v] = vertex.uv;
            words.push([px, py, pz, nx]);
            words.push([ny, nz, u, v]);
            words.push(binding.weights.get(index).copied().unwrap_or([0.0; 4]));
            let bones = binding.bones.get(index).copied().unwrap_or(u32::MAX);
            let [rg, ba]: [u32; 2] = bytemuck::cast(Vertex::linear_color(vertex.color));
            words.push(bytemuck::cast([bones, rg, ba, 0u32]));
        }
        if words.is_empty() {
            words.push([0.0; 4]);
        }
        Rc::new(
            gfx.device
                .create_buffer_init(&wgpu::util::BufferInitDescriptor {
                    label: Some("skin_source"),
                    contents: bytemuck::cast_slice(&words),
                    usage: wgpu::BufferUsages::STORAGE,
                }),
        )
    }

    pub fn mesh(
        &self,
        gfx: &Gfx,
        source: &wgpu::Buffer,
        vertex_count: usize,
        indices: &[u32],
        bones: usize,
        bake: u64,
        binding: u64,
    ) -> SkinnedMesh {
        let geometry = Geometry::skinned(gfx, vertex_count, indices, (Vec3::ZERO, 0.0));
        let pose = buffers::storage(
            &gfx.device,
            "skin_pose",
            ((POSE_HEADER + bones * 4) * 16) as u64,
        );
        let bind_group = gfx.device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("skinning_bg"),
            layout: &self.layout,
            entries: &[
                bind::buffer(0, source),
                bind::buffer(1, &pose),
                bind::buffer(2, &geometry.vbuf),
                bind::view(
                    3,
                    &geometry
                        .previous
                        .as_ref()
                        .expect("skinned geometry keeps its previous positions")
                        .view,
                ),
            ],
        });
        SkinnedMesh {
            geometry,
            pose,
            bind_group,
            bones,
            bake,
            binding,
            revision: u64::MAX,
            fresh: std::cell::Cell::new(true),
        }
    }

    pub fn write_pose(&self, gfx: &Gfx, mesh: &SkinnedMesh, skin: &[Mat4], scale: Vec3) {
        let poses = &mesh.geometry.poses;
        poses.set(poses.get().wrapping_add(1));
        let mut words: Vec<[f32; 4]> = Vec::with_capacity(POSE_HEADER + mesh.bones * 4);
        words.push([
            scale.x,
            scale.y,
            scale.z,
            f32::from_bits(mesh.geometry.vertex_count),
        ]);
        let row = mesh.geometry.previous.as_ref().map_or(1, |p| p.row);
        words.push([
            f32::from_bits(u32::from(mesh.fresh.replace(false))),
            f32::from_bits(row),
            0.0,
            0.0,
        ]);
        for bone in 0..mesh.bones {
            let matrix = skin.get(bone).copied().unwrap_or(Mat4::IDENTITY);
            words.extend(matrix.to_cols_array_2d());
        }
        gfx.queue
            .write_buffer(&mesh.pose, 0, bytemuck::cast_slice(&words));
    }

    pub fn queue<'a>(&self, gfx: &Gfx, meshes: impl Iterator<Item = (u64, &'a SkinnedMesh)>) {
        let mut pending = gfx.pending_skinning.0.borrow_mut();
        let (_, jobs, _) = pending.get_or_insert_with(|| {
            (
                self.pipeline.clone(),
                Default::default(),
                Default::default(),
            )
        });
        for (id, mesh) in meshes {
            let groups = mesh.geometry.vertex_count.div_ceil(WORKGROUP);
            jobs.insert(id, (mesh.bind_group.clone(), groups));
        }
    }
}
