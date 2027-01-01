use std::cell::Cell;

use bytemuck::{Pod, Zeroable};

use crate::render::gfx::pipeline_cache;
use crate::render::shaders::Wgsl;
use crate::render::{bind, buffers, layout};

const LIGHT_CLUSTER_SHADER: Wgsl = Wgsl::new(|| wgsl!("light_clusters"));

const LIGHT_CLUSTER_COUNT: u64 = 16 * 9 * 24;
const LIGHT_CLUSTER_CAPACITY: u64 = 128;
const LIGHT_CLUSTER_ASSIGNED: u64 = LIGHT_CLUSTER_COUNT;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum LightCulling {
    Tree,
    Clustered,
}

impl LightCulling {
    pub(crate) fn current() -> Self {
        static CHOSEN: std::sync::OnceLock<LightCulling> = std::sync::OnceLock::new();
        *CHOSEN.get_or_init(|| {
            match asterune_env::LIGHT_CULLING
                .string()
                .as_deref()
                .map(str::trim)
            {
                Some("tree") | Some("bvh") => Self::Tree,
                Some("clustered") => Self::Clustered,
                _ => DEFAULT_LIGHT_CULLING,
            }
        })
    }
}

const DEFAULT_LIGHT_CULLING: LightCulling = LightCulling::Clustered;

#[repr(C)]
#[derive(Clone, Copy, PartialEq, Pod, Zeroable)]
struct ClusterFrameUniform {
    inverse_view_proj: [[f32; 4]; 4],
    projection: [f32; 4],
    eye: [f32; 4],
    depth_row: [f32; 4],
}

pub(crate) struct LightClusters {
    pub(crate) buffer: wgpu::Buffer,
    uniform: wgpu::Buffer,
    pipeline: wgpu::ComputePipeline,
    bind_group: wgpu::BindGroup,
    frame: Cell<Option<ClusterFrameUniform>>,
    dirty: Cell<bool>,
}

impl LightClusters {
    pub(crate) fn new(device: &wgpu::Device, lights: &wgpu::Buffer, tree: &wgpu::Buffer) -> Self {
        let buffer = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("light_clusters"),
            size: (LIGHT_CLUSTER_COUNT * (1 + LIGHT_CLUSTER_CAPACITY)) * 4,
            usage: wgpu::BufferUsages::STORAGE
                | if cfg!(test) {
                    wgpu::BufferUsages::COPY_SRC
                } else {
                    wgpu::BufferUsages::empty()
                },
            mapped_at_creation: false,
        });
        let uniform = buffers::uniform(
            device,
            "light_cluster_frame",
            std::mem::size_of::<ClusterFrameUniform>() as u64,
        );
        let compute = wgpu::ShaderStages::COMPUTE;

        let layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("light_clusters_bgl"),
            entries: &[
                layout::uniform(0, compute),
                layout::storage(1, compute),
                layout::storage_mut(2, compute),
                layout::storage(3, compute),
            ],
        });
        let shader =
            crate::render::builtin_shaders::module(device, "light_clusters", LIGHT_CLUSTER_SHADER);
        let pipeline_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("light_clusters"),
            bind_group_layouts: &[Some(&layout)],
            immediate_size: 0,
        });
        let pipeline = device.create_compute_pipeline(&wgpu::ComputePipelineDescriptor {
            label: Some("light_clusters"),
            layout: Some(&pipeline_layout),
            module: &shader,
            entry_point: Some("assign"),
            compilation_options: Default::default(),
            cache: pipeline_cache::current().as_ref(),
        });
        let bind_group = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("light_clusters"),
            layout: &layout,
            entries: &[
                bind::buffer(0, &uniform),
                bind::buffer(1, lights),
                bind::buffer(2, &buffer),
                bind::buffer(3, tree),
            ],
        });
        Self {
            buffer,
            uniform,
            pipeline,
            bind_group,
            frame: Cell::new(None),
            dirty: Cell::new(true),
        }
    }

    pub(crate) fn prepare(
        &self,
        queue: &wgpu::Queue,
        view_proj: glam::Mat4,
        projection: [f32; 4],
        lights: u32,
    ) -> bool {
        let clustered =
            LightCulling::current() == LightCulling::Clustered && lights > 0 && projection[2] > 0.5;

        if clustered {
            let inverse = view_proj.inverse();
            let eye = inverse * glam::Vec4::new(0.0, 0.0, 1.0, 0.0);
            let eye = eye.truncate() / eye.w;
            let row = view_proj.row(3);
            let scale = row.truncate().length().max(1e-6);
            let uniform = ClusterFrameUniform {
                inverse_view_proj: inverse.to_cols_array_2d(),
                projection: [projection[0], projection[1], lights as f32, 0.0],
                eye: eye.extend(1.0).to_array(),
                depth_row: (row / scale).to_array(),
            };
            if self.frame.get() != Some(uniform) {
                self.frame.set(Some(uniform));
                self.invalidate();
                queue.write_buffer(&self.uniform, 0, bytemuck::bytes_of(&uniform));
            }
        } else {
            self.frame.set(None);
        }
        clustered
    }

    pub(crate) fn invalidate(&self) {
        self.dirty.set(true);
    }

    pub(crate) fn run(&self, encoder: &mut wgpu::CommandEncoder) {
        if self.frame.get().is_none() || !self.dirty.replace(false) {
            return;
        }
        let mut pass = encoder.begin_compute_pass(&wgpu::ComputePassDescriptor {
            label: Some("light_clusters"),
            timestamp_writes: crate::render::gpu_scopes::compute("light_clusters"),
        });
        pass.set_pipeline(&self.pipeline);
        pass.set_bind_group(0, &self.bind_group, &[]);
        pass.dispatch_workgroups((LIGHT_CLUSTER_ASSIGNED as u32).div_ceil(64), 1, 1);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::render::depth::perspective_reverse_z;
    use crate::render::gfx::Gfx;

    #[test]
    fn light_cluster_assignment_validates() {
        let Ok(gfx) = Gfx::new_offscreen(32, 32) else {
            return;
        };
        let mut light = crate::render::lighting::light_tree::GpuLocalLight::default();
        light.data[0] = [0.0, 0.0, -5.0, 0.0];
        light.data[3][0] = 10.0;
        gfx.write_local_lights(&[light]);
        let mut encoder = gfx.device.create_command_encoder(&Default::default());
        let projection = [0.0, 0.1, 1.0, 0.0];
        let view_proj = perspective_reverse_z(1.0, 1.0, 0.1, 1000.0);
        gfx.light_clusters
            .prepare(&gfx.queue, view_proj, projection, 1);
        gfx.light_clusters.run(&mut encoder);
        gfx.queue.submit([encoder.finish()]);
        let _ = gfx.device.poll(wgpu::PollType::wait_indefinitely());
        assert_eq!(gfx.gpu_error_count(), 0);
    }

    #[test]
    fn near_cluster_tracks_lamp_and_camera_motion() {
        let Ok(gfx) = Gfx::new_offscreen(32, 32) else {
            return;
        };
        if LightCulling::current() == LightCulling::Tree {
            return;
        }
        let clusters = &gfx.light_clusters;
        let count = |eye_x: f32| {
            let view_proj = crate::render::depth::perspective_infinite_reverse_z(1.0, 1.0, 0.028)
                * glam::Mat4::from_translation(-glam::Vec3::X * eye_x);
            clusters.prepare(&gfx.queue, view_proj, [0.0, 0.028, 1.0, 0.0], 1);
            let mut encoder = gfx.device.create_command_encoder(&Default::default());
            clusters.run(&mut encoder);
            let readback = buffers::readback(&gfx.device, "centre_cluster", 4);
            encoder.copy_buffer_to_buffer(&clusters.buffer, (4 * 16 + 8) * 4, &readback, 0, 4);
            gfx.queue.submit([encoder.finish()]);
            readback.slice(..).map_async(wgpu::MapMode::Read, |_| {});
            gfx.device
                .poll(wgpu::PollType::wait_indefinitely())
                .unwrap();
            let bytes = readback.slice(..).get_mapped_range().unwrap();
            u32::from_ne_bytes(bytes[..].try_into().unwrap())
        };
        let mut lamp = crate::render::lighting::light_tree::GpuLocalLight::default();
        lamp.data[0] = [0.0, 0.0, -0.06, 0.0];
        lamp.data[3][0] = 0.02;
        gfx.write_local_lights(&[lamp]);
        assert_eq!(count(0.0), 1);
        assert_eq!(count(0.0), 1);
        lamp.data[0][0] = 2.0;
        gfx.write_local_lights(&[lamp]);
        assert_eq!(count(0.0), 0);
        assert_eq!(count(2.0), 1);
    }

    #[test]
    fn spot_light_behind_cone_is_culled_from_cluster() {
        let Ok(gfx) = Gfx::new_offscreen(32, 32) else {
            return;
        };
        if LightCulling::current() == LightCulling::Tree {
            return;
        }
        let clusters = &gfx.light_clusters;
        let view_proj = crate::render::depth::perspective_infinite_reverse_z(1.0, 1.0, 0.028);
        let centre_cluster_count = |light: crate::render::lighting::light_tree::GpuLocalLight| {
            gfx.write_local_lights(&[light]);
            clusters.prepare(&gfx.queue, view_proj, [0.0, 0.028, 1.0, 0.0], 1);
            let mut encoder = gfx.device.create_command_encoder(&Default::default());
            clusters.run(&mut encoder);
            let readback = buffers::readback(&gfx.device, "spot_cluster", 4);
            let cluster = 6 * 16 * 9 + 4 * 16 + 8;
            encoder.copy_buffer_to_buffer(&clusters.buffer, cluster * 4, &readback, 0, 4);
            gfx.queue.submit([encoder.finish()]);
            readback.slice(..).map_async(wgpu::MapMode::Read, |_| {});
            gfx.device
                .poll(wgpu::PollType::wait_indefinitely())
                .unwrap();
            let bytes = readback.slice(..).get_mapped_range().unwrap();
            u32::from_ne_bytes(bytes[..].try_into().unwrap())
        };
        let mut spot = crate::render::lighting::light_tree::GpuLocalLight::default();
        spot.data[0] = [0.0, 0.0, -3.0, 1.0];
        spot.data[2] = [0.0, 0.0, -1.0, 30.0_f32.to_radians().cos()];
        spot.data[3][0] = 5.0;
        assert_eq!(centre_cluster_count(spot), 0);
        spot.data[2][2] = 1.0;
        assert_eq!(centre_cluster_count(spot), 1);
    }

    #[test]
    fn light_cluster_slices_cover_reach() {
        let slice_start = |slice: f64| 0.14 * (560.0_f64 / 0.14).powf(slice / 24.0);
        let slices = LIGHT_CLUSTER_ASSIGNED / (16 * 9);
        assert!(
            slice_start(slices as f64) >= 560.0 - 1e-6,
            "the last assigned slice ends at the reach"
        );
        assert!(
            slice_start((slices - 1) as f64) < 560.0,
            "and no further than it needs to"
        );
    }

    #[test]
    fn light_cluster_counts_match_shaders() {
        let shader = wgsl!("light_clusters");
        assert!(shader.contains(&format!(
            "const CLUSTER_COUNT: u32 = {LIGHT_CLUSTER_COUNT}u;"
        )));
        assert!(shader.contains(&format!(
            "const LIGHT_CLUSTER_CAPACITY: u32 = {LIGHT_CLUSTER_CAPACITY}u;"
        )));
        let lighting = wgsl!("lighting");
        assert!(lighting.contains(&format!(
            "const LIGHT_CLUSTER_COUNT: u32 = {LIGHT_CLUSTER_COUNT}u;"
        )));
        assert!(lighting.contains(&format!(
            "const LIGHT_CLUSTER_LIST: u32 = {LIGHT_CLUSTER_CAPACITY}u;"
        )));
    }
}
