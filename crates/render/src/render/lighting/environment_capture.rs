use std::cell::Cell;

use bytemuck::{Pod, Zeroable};
use wgpu::util::DeviceExt;

use crate::render::bind;
use crate::render::gfx::pipeline_cache;
use crate::render::layout::{self, Shape};
use crate::render::lighting::environment_maps::{
    ENVIRONMENT_FORMAT, EnvironmentPrefilter, create_environment_texture,
};
use crate::render::pipelines::{ENVIRONMENT_MIP_LEVELS, ENVIRONMENT_SIZE};
use crate::render::sky::atmosphere::AtmosphereUniforms;
use crate::render::uniforms::SkyUniforms;

enum CaptureStep {
    Faces(std::ops::Range<usize>),
    Prefilter {
        levels: std::ops::Range<u32>,
        faces: std::ops::Range<u32>,
    },
    Publish,
}

const CAPTURE_STEPS: &[CaptureStep] = &[
    CaptureStep::Faces(0..3),
    CaptureStep::Faces(3..6),
    CaptureStep::Prefilter {
        levels: 1..5,
        faces: 0..6,
    },
    CaptureStep::Publish,
];

const ENVIRONMENT_SH_BYTES: u64 = 9 * 16;

const CIRRUS_SECONDS: f32 = 2.0;

#[derive(Clone, Copy)]
pub(crate) struct CapturedSky {
    key: u64,
    drifting: bool,
}

impl CapturedSky {
    pub(crate) fn new(sky: &SkyUniforms, atmosphere: &AtmosphereUniforms) -> Self {
        use std::hash::Hasher;
        let mut hasher = rustc_hash::FxHasher::default();
        let kind = sky.settings[0];
        let volumetric = atmosphere.cloud_shape[1] > 0.5;
        let painted = kind > 0.5 && !volumetric;
        let clouds = sky.cloud_params[3] > 0.5;
        let seconds = sky.settings[3];
        let high_cloud = !clouds || sky.cloud_motion[3] > 0.0;
        if !painted && high_cloud && kind > -0.5 {
            hasher.write_i64((seconds / CIRRUS_SECONDS).floor() as i64);
        }
        if !painted || kind > 1.5 {
            let mut sky = *sky;
            sky.ndc_to_ray = Default::default();
            sky.settings[3] = 0.0;
            hasher.write(bytemuck::bytes_of(&sky));
        } else {
            hasher.write_u32(kind.to_bits());
        }
        if volumetric || (!painted && atmosphere.sun_illuminance[3] > 0.5) {
            let mut atmosphere = *atmosphere;
            atmosphere.settings[3] = 0.0;
            atmosphere.cloud_wind = Default::default();
            atmosphere.cloud_view = Default::default();
            atmosphere.fog = Default::default();
            atmosphere.fog_ray_to_clip = Default::default();
            atmosphere.fog_layer_origin = Default::default();
            hasher.write(bytemuck::bytes_of(&atmosphere));
        }
        Self {
            key: hasher.finish(),
            drifting: !painted && clouds && sky.cloud_params[0] > 0.0,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Due {
    Nothing,
    Everything,
    Step(u32),
}

struct Pacing {
    step: Cell<u32>,
    since_swap: Cell<u32>,
    period: Cell<u32>,
    frame_seconds: Cell<f32>,
    immediate: Cell<bool>,
    dirty: Cell<bool>,
    key: Cell<Option<u64>>,
}

impl Pacing {
    fn new() -> Self {
        Self {
            step: Cell::new(0),
            since_swap: Cell::new(0),
            period: Cell::new(CAPTURE_STEPS.len() as u32),
            frame_seconds: Cell::new(1.0 / 60.0),
            immediate: Cell::new(true),
            dirty: Cell::new(true),
            key: Cell::new(None),
        }
    }

    fn note_sky(&self, sky: CapturedSky) {
        if self.key.replace(Some(sky.key)) != Some(sky.key) || sky.drifting {
            self.dirty.set(true);
        }
    }

    fn set_period(&self, frames: u32, frame_seconds: f32) {
        if frame_seconds > 0.0 && frame_seconds.is_finite() {
            let average = self.frame_seconds.get();
            self.frame_seconds
                .set(average + (frame_seconds - average) * 0.05);
        }
        let seconds = frames as f32 / 60.0;
        let wanted = ((seconds / self.frame_seconds.get().max(1e-4)).round() as u32)
            .max(CAPTURE_STEPS.len() as u32);
        let current = self.period.get();
        if wanted.abs_diff(current) > (current / 8).max(1) {
            self.period.set(wanted);
        }
    }

    fn blend(&self) -> f32 {
        if self.immediate.get() {
            return 1.0;
        }
        if self.step.get() == CAPTURE_STEPS.len() as u32 - 1 {
            return 0.0;
        }
        let span = (self.period.get() - 1) as f32;
        ((self.since_swap.get() + 1) as f32 / span).min(1.0)
    }

    fn advance(&self) -> Due {
        if self.immediate.replace(false) {
            self.step.set(0);
            self.since_swap.set(self.period.get());
            self.dirty.set(false);
            return Due::Everything;
        }
        self.since_swap.set(self.since_swap.get().saturating_add(1));
        let step = self.step.get();
        if step == 0 && !self.dirty.replace(false) {
            return Due::Nothing;
        }
        if step == CAPTURE_STEPS.len() as u32 - 1 {
            self.since_swap.set(0);
        }
        let next = step + 1;
        self.step
            .set(if next >= self.period.get() { 0 } else { next });
        Due::Step(step)
    }
}

#[repr(C)]
#[derive(Clone, Copy, Pod, Zeroable)]
struct CaptureFaceUniform {
    face: [u32; 4],
}

pub(crate) struct EnvironmentCapture {
    work: wgpu::Texture,
    face_targets: Vec<wgpu::TextureView>,
    pipeline: wgpu::RenderPipeline,
    face_bind_groups: Vec<wgpu::BindGroup>,
    prefilter: EnvironmentPrefilter,
    sh_pipeline: wgpu::ComputePipeline,
    sh_bind_group: wgpu::BindGroup,
    sh_work: wgpu::Buffer,
    sh_stash: wgpu::Buffer,
    pub(crate) sh_uniform: wgpu::Buffer,
    pacing: Pacing,
}

impl EnvironmentCapture {
    pub(crate) fn new(
        device: &wgpu::Device,
        sky_bgl: &wgpu::BindGroupLayout,
        sky_shader: &wgpu::ShaderModule,
        sampler: &wgpu::Sampler,
    ) -> Self {
        let work = create_environment_texture(device, "environment_capture_work");
        let face_targets = (0..6)
            .map(|face| {
                work.create_view(&wgpu::TextureViewDescriptor {
                    label: Some("environment_capture_face"),
                    dimension: Some(wgpu::TextureViewDimension::D2),
                    base_mip_level: 0,
                    mip_level_count: Some(1),
                    base_array_layer: face,
                    array_layer_count: Some(1),
                    ..Default::default()
                })
            })
            .collect();
        let face_bgl = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("environment_capture_face_bgl"),
            entries: &[layout::uniform(0, wgpu::ShaderStages::FRAGMENT)],
        });
        let face_bind_groups = (0..6_u32)
            .map(|face| {
                let buffer = device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
                    label: Some("environment_capture_face_uniform"),
                    contents: bytemuck::bytes_of(&CaptureFaceUniform {
                        face: [face, 0, 0, 0],
                    }),
                    usage: wgpu::BufferUsages::UNIFORM,
                });
                device.create_bind_group(&wgpu::BindGroupDescriptor {
                    label: Some("environment_capture_face_bg"),
                    layout: &face_bgl,
                    entries: &[bind::buffer(0, &buffer)],
                })
            })
            .collect();
        let layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("environment_capture_layout"),
            bind_group_layouts: &[Some(sky_bgl), Some(&face_bgl)],
            immediate_size: 0,
        });
        let pipeline = device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label: Some("environment_capture_pipeline"),
            layout: Some(&layout),
            vertex: wgpu::VertexState {
                module: sky_shader,
                entry_point: Some("vs_capture"),
                compilation_options: Default::default(),
                buffers: &[],
            },
            fragment: Some(wgpu::FragmentState {
                module: sky_shader,
                entry_point: Some("fs_capture"),
                compilation_options: Default::default(),
                targets: &[Some(ENVIRONMENT_FORMAT.into())],
            }),
            primitive: Default::default(),
            depth_stencil: None,
            multisample: Default::default(),
            multiview_mask: None,
            cache: pipeline_cache::current().as_ref(),
        });
        let prefilter = EnvironmentPrefilter::new(device, &work, sampler);

        let sh_shader = crate::render::builtin_shaders::module(
            device,
            "environment_sh_shader",
            wgsl!("environment_sh"),
        );
        let sh_bgl = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("environment_sh_bgl"),
            entries: &[
                layout::texture(0, wgpu::ShaderStages::COMPUTE).array(),
                layout::storage_mut(1, wgpu::ShaderStages::COMPUTE),
            ],
        });
        let sh_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("environment_sh_layout"),
            bind_group_layouts: &[Some(&sh_bgl)],
            immediate_size: 0,
        });
        let sh_pipeline = device.create_compute_pipeline(&wgpu::ComputePipelineDescriptor {
            label: Some("environment_sh_pipeline"),
            layout: Some(&sh_layout),
            module: &sh_shader,
            entry_point: Some("project"),
            compilation_options: Default::default(),
            cache: pipeline_cache::current().as_ref(),
        });
        let sh_work = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("environment_sh_work"),
            size: ENVIRONMENT_SH_BYTES,
            usage: wgpu::BufferUsages::STORAGE | wgpu::BufferUsages::COPY_SRC,
            mapped_at_creation: false,
        });
        let sh_stash = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("environment_sh_stash"),
            size: ENVIRONMENT_SH_BYTES,
            usage: wgpu::BufferUsages::COPY_SRC | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        let sh_uniform = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("environment_sh"),
            size: ENVIRONMENT_SH_BYTES * 2,
            usage: wgpu::BufferUsages::UNIFORM
                | wgpu::BufferUsages::COPY_DST
                | wgpu::BufferUsages::COPY_SRC,
            mapped_at_creation: false,
        });
        let work_array = work.create_view(&wgpu::TextureViewDescriptor {
            label: Some("environment_capture_work_array"),
            dimension: Some(wgpu::TextureViewDimension::D2Array),
            ..Default::default()
        });
        let sh_bind_group = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("environment_sh_bg"),
            layout: &sh_bgl,
            entries: &[bind::view(0, &work_array), bind::buffer(1, &sh_work)],
        });
        Self {
            work,
            face_targets,
            pipeline,
            face_bind_groups,
            prefilter,
            sh_pipeline,
            sh_bind_group,
            sh_work,
            sh_stash,
            sh_uniform,
            pacing: Pacing::new(),
        }
    }

    pub(crate) fn restart(&self) {
        self.pacing.immediate.set(true);
    }

    pub(crate) fn note_sky(&self, sky: CapturedSky) {
        self.pacing.note_sky(sky);
    }

    pub(crate) fn set_period(&self, frames: u32, frame_seconds: f32) {
        self.pacing.set_period(frames, frame_seconds);
    }

    pub(crate) fn blend(&self) -> f32 {
        self.pacing.blend()
    }

    pub(crate) fn run(
        &self,
        encoder: &mut wgpu::CommandEncoder,
        sky_bg: &wgpu::BindGroup,
        live: &wgpu::Texture,
        previous: &wgpu::Texture,
    ) {
        let step = match self.pacing.advance() {
            Due::Nothing => return,
            Due::Everything => {
                self.draw_faces(encoder, sky_bg, 0..6);
                self.prefilter.run(encoder, 1..ENVIRONMENT_MIP_LEVELS);
                self.project(encoder);
                self.swap(encoder, live, previous);
                copy_cube(encoder, live, previous);
                encoder.copy_buffer_to_buffer(
                    &self.sh_work,
                    0,
                    &self.sh_uniform,
                    ENVIRONMENT_SH_BYTES,
                    ENVIRONMENT_SH_BYTES,
                );
                return;
            }
            Due::Step(step) => step,
        };
        match CAPTURE_STEPS.get(step as usize) {
            Some(CaptureStep::Faces(faces)) => self.draw_faces(encoder, sky_bg, faces.clone()),
            Some(CaptureStep::Prefilter { levels, faces }) => {
                self.prefilter
                    .run_faces(encoder, levels.clone(), faces.clone());
            }
            Some(CaptureStep::Publish) => {
                self.prefilter.run(encoder, 5..ENVIRONMENT_MIP_LEVELS);
                self.project(encoder);
                self.swap(encoder, live, previous);
            }
            None => {}
        }
    }

    fn draw_faces(
        &self,
        encoder: &mut wgpu::CommandEncoder,
        sky_bg: &wgpu::BindGroup,
        faces: std::ops::Range<usize>,
    ) {
        for face in faces {
            let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("environment_capture_face"),
                color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                    depth_slice: None,
                    view: &self.face_targets[face],
                    resolve_target: None,
                    ops: wgpu::Operations {
                        load: wgpu::LoadOp::Clear(wgpu::Color::BLACK),
                        store: wgpu::StoreOp::Store,
                    },
                })],
                timestamp_writes: crate::render::gpu_scopes::render("environment_capture_face"),
                ..Default::default()
            });
            pass.set_pipeline(&self.pipeline);
            pass.set_bind_group(0, sky_bg, &[]);
            pass.set_bind_group(1, &self.face_bind_groups[face], &[]);
            pass.draw(0..3, 0..1);
        }
    }

    fn project(&self, encoder: &mut wgpu::CommandEncoder) {
        let mut pass = encoder.begin_compute_pass(&wgpu::ComputePassDescriptor {
            label: Some("environment_sh_projection"),
            timestamp_writes: crate::render::gpu_scopes::compute("environment_sh_projection"),
        });
        pass.set_pipeline(&self.sh_pipeline);
        pass.set_bind_group(0, &self.sh_bind_group, &[]);
        pass.dispatch_workgroups(1, 1, 1);
    }

    fn swap(
        &self,
        encoder: &mut wgpu::CommandEncoder,
        live: &wgpu::Texture,
        previous: &wgpu::Texture,
    ) {
        copy_cube(encoder, live, previous);
        copy_cube(encoder, &self.work, live);
        encoder.copy_buffer_to_buffer(&self.sh_uniform, 0, &self.sh_stash, 0, ENVIRONMENT_SH_BYTES);
        encoder.copy_buffer_to_buffer(
            &self.sh_stash,
            0,
            &self.sh_uniform,
            ENVIRONMENT_SH_BYTES,
            ENVIRONMENT_SH_BYTES,
        );
        encoder.copy_buffer_to_buffer(&self.sh_work, 0, &self.sh_uniform, 0, ENVIRONMENT_SH_BYTES);
    }
}

fn copy_cube(encoder: &mut wgpu::CommandEncoder, from: &wgpu::Texture, to: &wgpu::Texture) {
    for level in 0..ENVIRONMENT_MIP_LEVELS {
        let size = (ENVIRONMENT_SIZE >> level).max(1);
        encoder.copy_texture_to_texture(
            wgpu::TexelCopyTextureInfo {
                texture: from,
                mip_level: level,
                origin: wgpu::Origin3d::ZERO,
                aspect: wgpu::TextureAspect::All,
            },
            wgpu::TexelCopyTextureInfo {
                texture: to,
                mip_level: level,
                origin: wgpu::Origin3d::ZERO,
                aspect: wgpu::TextureAspect::All,
            },
            wgpu::Extent3d {
                width: size,
                height: size,
                depth_or_array_layers: 6,
            },
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const STILL: CapturedSky = CapturedSky {
        key: 1,
        drifting: false,
    };
    const PUBLISH: Due = Due::Step(CAPTURE_STEPS.len() as u32 - 1);

    fn frame(pacing: &Pacing, sky: CapturedSky) -> (f32, Due) {
        let blend = pacing.blend();
        pacing.note_sky(sky);
        (blend, pacing.advance())
    }

    fn settled() -> Pacing {
        let pacing = Pacing::new();
        assert_eq!(frame(&pacing, STILL).1, Due::Everything);
        assert_eq!(frame(&pacing, STILL).1, Due::Nothing);
        pacing
    }

    #[test]
    fn sky_change_during_capture_triggers_recapture() {
        let pacing = settled();
        let evening = CapturedSky { key: 2, ..STILL };
        let night = CapturedSky { key: 3, ..STILL };
        assert_eq!(frame(&pacing, evening).1, Due::Step(0));
        assert_eq!(frame(&pacing, night).1, Due::Step(1));
        let later: Vec<Due> = (0..12).map(|_| frame(&pacing, night).1).collect();
        assert_eq!(later.iter().filter(|&&due| due == PUBLISH).count(), 2);
        assert_eq!(later.last(), Some(&Due::Nothing));
    }

    #[test]
    fn capture_fades_in_after_sky_settles() {
        let pacing = settled();
        let evening = CapturedSky { key: 2, ..STILL };
        while frame(&pacing, evening).1 != PUBLISH {}
        let blends: Vec<f32> = (0..5).map(|_| frame(&pacing, evening).0).collect();
        assert_eq!(blends, [1.0 / 3.0, 2.0 / 3.0, 1.0, 1.0, 1.0]);
    }

    fn physical() -> AtmosphereUniforms {
        AtmosphereUniforms {
            sun_illuminance: [1.0; 4],
            ..Default::default()
        }
    }

    #[test]
    fn static_sky_key_ignores_view_and_clock() {
        let sky = |seconds: f32, turn: f32| SkyUniforms {
            ndc_to_ray: [[turn; 4]; 4],
            settings: [0.0, 100.0, 1.0, seconds],
            ..Default::default()
        };
        let air = |seconds: f32, eye: f32| AtmosphereUniforms {
            settings: [1.0, 1.0, 0.0, seconds],
            fog_layer_origin: [eye; 4],
            ..physical()
        };
        let first = CapturedSky::new(&sky(0.0, 0.0), &air(0.0, 0.0));
        let next = CapturedSky::new(&sky(0.1, 1.0), &air(0.1, 5.0));
        assert_eq!(first.key, next.key);
        assert!(!first.drifting && !next.drifting);
        let later = CapturedSky::new(&sky(60.0, 0.0), &air(60.0, 0.0));
        assert_ne!(first.key, later.key);
    }

    #[test]
    fn drifting_high_clouds_trigger_recapture() {
        let key = |kind: f32, high_cover: f32, seconds: f32| {
            let sky = SkyUniforms {
                settings: [kind, 100.0, 1.0, seconds],
                cloud_params: [0.0, 0.5, 1.0, 1.0],
                cloud_motion: [1.0, 0.0, 0.0, high_cover],
                ..Default::default()
            };
            CapturedSky::new(&sky, &physical()).key
        };
        assert_ne!(key(0.0, 0.5, 0.0), key(0.0, 0.5, 60.0));
        assert_eq!(key(0.0, 0.0, 0.0), key(0.0, 0.0, 60.0), "no high cloud");
        assert_eq!(key(-1.0, 0.5, 0.0), key(-1.0, 0.5, 60.0), "a picture");
    }

    #[test]
    fn captured_sky_matches_active_sky_mode() {
        let sky = |kind: f32, sun: f32, stars: f32, cover: f32| SkyUniforms {
            sun_dir: [0.0, sun, 0.0, 1.0],
            settings: [kind, stars, 1.0, 0.0],
            cloud_params: [cover, 0.5, 1.0, f32::from(u8::from(cover > 0.0))],
            ..Default::default()
        };
        let key = |sky: SkyUniforms| CapturedSky::new(&sky, &physical()).key;
        let physical_sky = key(sky(0.0, 1.0, 100.0, 0.0));
        assert_ne!(physical_sky, key(sky(0.0, 1.0, 200.0, 0.0)), "stars");
        assert_ne!(physical_sky, key(sky(0.0, 0.5, 100.0, 0.0)), "sun");
        assert_ne!(
            key(sky(2.0, 1.0, 100.0, 0.0)),
            key(sky(2.0, 0.0, 100.0, 0.0)),
            "an environment map dims as the sun sets"
        );
        assert_eq!(
            key(sky(1.0, 1.0, 100.0, 0.0)),
            key(sky(1.0, 0.0, 100.0, 0.0)),
            "painted faces do not"
        );
        assert!(CapturedSky::new(&sky(0.0, 1.0, 100.0, 0.5), &physical()).drifting);
        assert!(!CapturedSky::new(&sky(2.0, 1.0, 100.0, 0.5), &physical()).drifting);
        let clouded = AtmosphereUniforms {
            cloud_shape: [1.0; 4],
            ..Default::default()
        };
        for skybox in [1.0, 2.0] {
            let captured = CapturedSky::new(&sky(skybox, 1.0, 100.0, 0.5), &clouded);
            assert!(captured.drifting, "volumetric clouds over skybox {skybox}");
        }
    }

    #[test]
    #[ignore = "manual GPU timing; run without another GPU workload"]
    fn profile_capture_stages() {
        let Ok(gfx) = crate::render::Gfx::new_offscreen(64, 64) else {
            return;
        };
        let device = &gfx.device;
        if !device
            .features()
            .contains(wgpu::Features::TIMESTAMP_QUERY_INSIDE_ENCODERS)
        {
            return;
        }
        let capture = &gfx.environment_capture;
        let transmission =
            crate::render::translucency::transmission::Transmission::new(device, 2416, 2688);
        let query = device.create_query_set(&wgpu::QuerySetDescriptor {
            label: Some("environment_stage_profile"),
            ty: wgpu::QueryType::Timestamp,
            count: 24,
        });
        let resolve = device.create_buffer(&wgpu::BufferDescriptor {
            label: None,
            size: 192,
            usage: wgpu::BufferUsages::QUERY_RESOLVE | wgpu::BufferUsages::COPY_SRC,
            mapped_at_creation: false,
        });
        let readback = device.create_buffer(&wgpu::BufferDescriptor {
            label: None,
            size: 192,
            usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
            mapped_at_creation: false,
        });
        for _ in 0..5 {
            let mut encoder = device.create_command_encoder(&Default::default());
            encoder.write_timestamp(&query, 0);
            capture.draw_faces(&mut encoder, &gfx.skybox.bind_group, 0..3);
            encoder.write_timestamp(&query, 1);
            for level in 1..ENVIRONMENT_MIP_LEVELS {
                encoder.write_timestamp(&query, 2 * level);
                capture.prefilter.run(&mut encoder, level..level + 1);
                encoder.write_timestamp(&query, 2 * level + 1);
            }
            encoder.write_timestamp(&query, 18);
            capture.project(&mut encoder);
            encoder.write_timestamp(&query, 19);
            encoder.write_timestamp(&query, 20);
            capture.swap(
                &mut encoder,
                &gfx.environment_textures[0],
                &gfx.environment_textures[1],
            );
            encoder.write_timestamp(&query, 21);
            encoder.write_timestamp(&query, 22);
            transmission.build_mips(&mut encoder);
            encoder.write_timestamp(&query, 23);
            encoder.resolve_query_set(&query, 0..24, &resolve, 0);
            encoder.copy_buffer_to_buffer(&resolve, 0, &readback, 0, 192);
            gfx.queue.submit([encoder.finish()]);
            readback.slice(..).map_async(wgpu::MapMode::Read, |_| {});
            let _ = device.poll(wgpu::PollType::wait_indefinitely());
            let data = readback
                .slice(..)
                .get_mapped_range()
                .expect("buffer readback must be mapped");
            let ticks: &[u64] = bytemuck::cast_slice(&data);
            let ms: Vec<_> = ticks
                .as_chunks::<2>()
                .0
                .iter()
                .map(|pair| (pair[1] - pair[0]) as f32 * gfx.queue.get_timestamp_period() / 1e6)
                .collect();
            eprintln!("capture ms [3 faces, mips 1..8, SH, publish, transmission]: {ms:?}");
            drop(data);
            readback.unmap();
        }
    }

    #[test]
    fn capture_schedules_finish_dependencies_before_publishing() {
        for steps in [CAPTURE_STEPS] {
            let mut writes = [[0; 6]; ENVIRONMENT_MIP_LEVELS as usize];
            for (index, step) in steps.iter().enumerate() {
                let (levels, faces) = match step {
                    CaptureStep::Faces(faces) => (0..1, faces.clone()),
                    CaptureStep::Prefilter { levels, faces } => {
                        (levels.clone(), faces.start as usize..faces.end as usize)
                    }
                    CaptureStep::Publish => {
                        assert_eq!(index, steps.len() - 1);
                        (5..ENVIRONMENT_MIP_LEVELS, 0..6)
                    }
                };
                for level in levels {
                    assert!(writes[..level as usize].iter().flatten().all(|&n| n == 1));
                    for face in faces.clone() {
                        writes[level as usize][face] += 1;
                    }
                }
            }
            assert!(writes.iter().flatten().all(|&n| n == 1));
        }
    }
}
