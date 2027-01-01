use std::cell::Cell;

use bytemuck::{Pod, Zeroable};
use glam::{Mat4, Vec2};

use crate::render::frame::passes::FrameContext;
use crate::render::gfx::{Gfx, pipeline_cache};
use crate::render::layout::{self, Shape};
use crate::render::multisample::{scene_multisampled, world_resolved};
#[cfg(feature = "render-reflections")]
use crate::render::post::screen_space::SCREEN_REFLECTION_FORMAT;
use crate::render::post::screen_space::SCREEN_SURFACE_FORMAT;
#[cfg(feature = "particles")]
use crate::render::post::sky_motion::SkyMotion;
use crate::render::post::smaa::{self, Smaa};
use crate::render::post::tonemap::HDR_FORMAT;
use crate::render::shaders::Wgsl;
use crate::render::{bind, buffers};
use crate::settings;
use crate::settings::AntiAliasing;

pub(crate) const MOTION_FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::Rgba16Float;
pub(crate) const TRANSLUCENT_DISTANCE_FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::R16Float;
#[cfg(feature = "particles")]
pub(crate) const NO_TRANSLUCENT_DISTANCE: f64 = 65504.0;

const HISTORY_FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::Rg32Uint;
const DILATED_FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::Rgba16Float;
const META_FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::Rg32Uint;
const MISSES_BYTES: u64 = 8;
const CYCLE_BYTES: u64 = 16;
const CYCLE_TARGET_BYTES: u64 = 8;
const STEADY_BYTES: u64 = 16;
const LONGEST_LOCKED_CYCLE: u64 = 127;
const DILATE_TILE: u32 = 16;
const RESOLVE_TILE_X: u32 = 16;
const RESOLVE_TILE_Y: u32 = 8;

const DILATE_SHADER: Wgsl =
    Wgsl::new(|| wgsl_join!(wgsl!("temporal_common"), wgsl!("temporal_dilate")));
const RESOLVE_SHADER: Wgsl =
    Wgsl::new(|| wgsl_join!(wgsl!("temporal_common"), wgsl!("temporal_resolve")));

const DISTANCE_EPOCHS: u32 = 63;

pub(crate) const WORLD_TARGET_FORMATS: &[wgpu::TextureFormat] = &[
    SCREEN_SURFACE_FORMAT,
    MOTION_FORMAT,
    #[cfg(feature = "render-reflections")]
    SCREEN_REFLECTION_FORMAT,
];

pub(crate) fn opaque_color_formats() -> &'static [Option<wgpu::TextureFormat>] {
    if scene_multisampled() {
        &[Some(HDR_FORMAT), None]
    } else {
        &[
            Some(HDR_FORMAT),
            Some(SCREEN_SURFACE_FORMAT),
            Some(MOTION_FORMAT),
            #[cfg(feature = "render-reflections")]
            Some(SCREEN_REFLECTION_FORMAT),
        ]
    }
}

pub(crate) const UPSCALE_SHARPNESS: f32 = 0.8;

const SETTLE_FRAMES: u32 = 48;

const TEMPORAL_MIP_BIAS: f32 = -0.5;

pub(crate) const JITTER: [[f32; 2]; 8] = [
    [0.0546875, -1.0 / 6.0],
    [-0.1953125, 1.0 / 6.0],
    [0.3046875, -7.0 / 18.0],
    [-0.3203125, -1.0 / 18.0],
    [0.1796875, 5.0 / 18.0],
    [-0.0703125, -5.0 / 18.0],
    [0.4296875, 1.0 / 18.0],
    [-0.3828125, 7.0 / 18.0],
];

fn halton(mut index: u64, base: u64) -> f32 {
    let mut fraction = 1.0;
    let mut result = 0.0;
    while index > 0 {
        fraction /= base as f32;
        result += fraction * (index % base) as f32;
        index /= base;
    }
    result
}

fn upscale_jitter(phase: u64, phases: u64) -> Vec2 {
    let point = |index| Vec2::new(halton(index, 2), halton(index, 3));
    let mean = (1..=phases).map(point).sum::<Vec2>() / phases as f32;
    point(phase % phases + 1) - mean
}

/// What the world shader reads about the camera besides `CameraUniforms`:
/// enough to write each fragment's motion. Must stay byte-identical to
/// `TemporalView` in `shaders/camera_uniforms.wgsl`.
#[repr(C)]
#[derive(Copy, Clone, Default, Pod, Zeroable)]
pub(crate) struct TemporalView {
    pub(crate) unjittered_view_proj: [[f32; 4]; 4],
    previous_view_proj: [[f32; 4]; 4],
    pub(crate) motion_scale: [f32; 2],
    pub(crate) texture_gradient_scale: f32,
    parallax_steps: f32,
    pixel: [f32; 4],
}

pub(crate) struct TemporalPause {
    accumulates: bool,
    view_proj: Mat4,
    previous_view_proj: Option<Mat4>,
    frame: u64,
    sequence: u64,
    history_valid: bool,
    screen_history_valid: bool,
}

pub(crate) struct TemporalState {
    pub(crate) view_proj: Cell<Mat4>,
    pub(crate) previous_view_proj: Cell<Option<Mat4>>,
    pub(crate) frame: Cell<u64>,
    pub(crate) sequence: Cell<u64>,
    pub(crate) upscale: Cell<f32>,
    pub(crate) history_valid: Cell<bool>,
    pub(super) accumulates: Cell<bool>,
    history: [wgpu::TextureView; 2],
    meta: [wgpu::TextureView; 2],
    misses: wgpu::Buffer,
    misses_tiles: wgpu::Buffer,
    misses_tile_words: u32,
    misses_tiles_x: u32,
    pub(crate) held: HeldBuffers,
    dilated: wgpu::TextureView,
    previous_distance: wgpu::Buffer,
    distance_epoch: Cell<u32>,
    distance: [wgpu::Buffer; 2],
    pub(crate) steady_written: Cell<bool>,
    output: wgpu::TextureView,
    pub(crate) motion: wgpu::TextureView,
    pub(crate) motion_texture: wgpu::Texture,
    pub(crate) translucent_distance: wgpu::TextureView,
    pub(crate) translucent_distance_written: Cell<bool>,
    pipelines: TemporalPipelines,
    bind_groups: Option<TemporalBindGroups>,
    #[cfg(feature = "particles")]
    pub(crate) sky_motion: SkyMotion,
    pub(crate) sky_motion_written: Cell<bool>,
    still_frames: Cell<u32>,
    pub(super) camera_still: Cell<bool>,
    world_changed: Cell<u8>,
    last_lighting: Cell<[[f32; 4]; 5]>,
    hold: Cell<bool>,
    pub(crate) holds: Cell<bool>,
    sharpens: Cell<bool>,
    pub(crate) smaa: Smaa,
}

pub(crate) struct TemporalInputs<'a> {
    pub(crate) scene: &'a wgpu::TextureView,
    pub(crate) depth: &'a wgpu::TextureView,
    pub(crate) adapted: [&'a wgpu::TextureView; 2],
}

impl TemporalState {
    pub(crate) fn new(
        device: &wgpu::Device,
        width: u32,
        height: u32,
        inputs: TemporalInputs<'_>,
        accumulates: bool,
    ) -> Self {
        let pipelines = TemporalPipelines::new(device);
        let targets = temporal_targets(device, width, height);
        let held = HeldBuffers::new(device, None);
        let bind_groups = pipelines.bind_groups(device, &inputs, &targets, &held);
        Self {
            view_proj: Cell::new(Mat4::IDENTITY),
            previous_view_proj: Cell::new(None),
            frame: Cell::new(0),
            sequence: Cell::new(0),
            upscale: Cell::new(1.0),
            history_valid: Cell::new(false),
            accumulates: Cell::new(accumulates),
            history: targets.history,
            meta: targets.meta,
            misses: targets.misses,
            misses_tiles: targets.misses_tiles,
            misses_tile_words: targets.misses_tile_words,
            misses_tiles_x: targets.misses_tiles_x,
            held,
            dilated: targets.dilated,
            previous_distance: targets.previous_distance,
            distance_epoch: Cell::new(0),
            distance: targets.distance,
            steady_written: Cell::new(false),
            output: targets.output,
            motion: targets.motion,
            motion_texture: targets.motion_texture,
            translucent_distance: targets.translucent_distance,
            translucent_distance_written: Cell::new(false),
            pipelines,
            bind_groups,
            #[cfg(feature = "particles")]
            sky_motion: SkyMotion::new(device),
            sky_motion_written: Cell::new(false),
            still_frames: Cell::new(0),
            camera_still: Cell::new(false),
            world_changed: Cell::new(0),
            last_lighting: Cell::default(),
            hold: Cell::new(false),
            holds: Cell::new(false),
            sharpens: Cell::new(true),
            smaa: Smaa::default(),
        }
    }

    pub fn resize(
        &mut self,
        device: &wgpu::Device,
        width: u32,
        height: u32,
        inputs: TemporalInputs<'_>,
    ) {
        let targets = temporal_targets(device, width, height);
        self.held = HeldBuffers::new(device, self.holds.get().then_some([width, height]));
        self.bind_groups = self
            .pipelines
            .bind_groups(device, &inputs, &targets, &self.held);
        TemporalTargets {
            history: self.history,
            meta: self.meta,
            misses: self.misses,
            misses_tiles: self.misses_tiles,
            misses_tile_words: self.misses_tile_words,
            misses_tiles_x: self.misses_tiles_x,
            dilated: self.dilated,
            previous_distance: self.previous_distance,
            distance: self.distance,
            output: self.output,
            motion: self.motion,
            motion_texture: self.motion_texture,
            translucent_distance: self.translucent_distance,
        } = targets;
        self.history_valid.set(false);
        self.steady_written.set(false);
        self.translucent_distance_written.set(false);
        self.smaa.release();
    }

    pub(crate) fn make_held(&mut self, device: &wgpu::Device) -> bool {
        if !self.holds.get() || self.held.made {
            return false;
        }
        self.pipelines.dilate =
            TemporalPipelines::dilate(device, &self.pipelines.dilate_layout, true);
        self.pipelines.resolve =
            TemporalPipelines::resolve(device, &self.pipelines.resolve_layout, true);
        true
    }

    #[cfg(feature = "render-atmosphere")]
    pub(crate) fn draws_sequence(&self) -> bool {
        self.accumulates.get()
    }

    pub(crate) fn enabled(&self) -> bool {
        self.accumulates.get()
            && !scene_multisampled()
            && settings::current().anti_aliasing().temporal()
    }

    pub(crate) fn smaa_mode(&self) -> Option<bool> {
        if scene_multisampled() {
            return None;
        }
        let t2x = settings::current().anti_aliasing().smaa()?;
        Some(t2x && self.accumulates.get())
    }

    pub(crate) fn jitters(&self) -> bool {
        self.enabled() || self.smaa_mode() == Some(true)
    }

    fn settle_frames(&self) -> u32 {
        if self.enabled() {
            SETTLE_FRAMES + 3 * self.jitter_cycle() as u32
        } else {
            smaa::T2X_SETTLE_FRAMES
        }
    }

    pub(crate) fn holding(&self) -> bool {
        self.hold.get()
            && self.history_valid.get()
            && self.still_frames.get() >= self.settle_frames()
    }

    pub(crate) fn still_cycle(&self) -> Option<u64> {
        let cycle = self.jitter_cycle();
        (self.enabled()
            && self.holds.get()
            && self.camera_still.get()
            && cycle <= LONGEST_LOCKED_CYCLE)
            .then(|| self.sequence.get() % cycle)
    }

    fn steady_state(&self) -> f32 {
        if !self.holds.get() {
            return -1.0;
        }
        let follows = self.history_valid.get() && self.steady_written.get();
        if !(follows && self.camera_still.get()) {
            return 0.0;
        }
        if self.sequence.get().is_multiple_of(self.jitter_cycle()) {
            2.0
        } else {
            1.0
        }
    }

    pub(crate) fn keeps_history(&self) -> bool {
        self.accumulates.get() && !self.holding()
    }

    fn jitter(&self) -> Vec2 {
        if !self.jitters() || self.holding() {
            return Vec2::ZERO;
        }
        let sequence = self.sequence.get();
        if !self.enabled() {
            return Vec2::from_array(smaa::T2X_JITTER[(sequence % 2) as usize]);
        }
        let scale = self.upscale.get();
        if scale >= 0.999 {
            return Vec2::from_array(JITTER[(sequence % JITTER.len() as u64) as usize]);
        }
        upscale_jitter(sequence, self.jitter_cycle())
    }

    fn jitter_cycle(&self) -> u64 {
        let scale = self.upscale.get();
        if scale >= 0.999 {
            JITTER.len() as u64
        } else {
            (8.0 / (scale * scale)).ceil() as u64
        }
    }

    pub(crate) fn ndc_jitter(&self, viewport: [f32; 4]) -> Vec2 {
        let [_, _, width, height] = viewport;
        self.jitter() * Vec2::new(2.0 / width, -2.0 / height)
    }

    pub(crate) fn prepare(
        &self,
        view_proj: Mat4,
        viewport: [f32; 4],
        target: [f32; 2],
    ) -> (Mat4, TemporalView) {
        let still = self.previous_view_proj.get() == Some(view_proj);
        self.camera_still.set(still);
        if self.jitters() {
            self.still_frames.set(if still {
                self.still_frames.get() + 1
            } else {
                0
            });
        }
        self.view_proj.set(view_proj);
        let [_, _, width, height] = viewport;
        let jitter = self.ndc_jitter(viewport);
        let jittered = Mat4::from_translation(jitter.extend(0.0)) * view_proj;
        let previous = self.previous_view_proj.get().unwrap_or(view_proj);
        let view = TemporalView {
            unjittered_view_proj: view_proj.to_cols_array_2d(),
            previous_view_proj: previous.to_cols_array_2d(),
            motion_scale: [0.5 * width / target[0], -0.5 * height / target[1]],
            texture_gradient_scale: if self.enabled() {
                (TEMPORAL_MIP_BIAS + self.upscale.get().log2()).exp2()
            } else if self.jitters() {
                smaa::T2X_MIP_BIAS.exp2()
            } else {
                1.0
            },
            parallax_steps: settings::current().profile().parallax_steps as f32,
            pixel: [2.0 / width.max(1.0), 2.0 / height.max(1.0), 0.0, 0.0],
        };
        (jittered, view)
    }

    pub(crate) fn commit(&self, resolved: bool) {
        if !self.holding() {
            self.sequence.set(self.sequence.get() + 1);
        }
        self.previous_view_proj.set(Some(self.view_proj.get()));
        self.history_valid.set(resolved);
        self.frame.set(self.frame.get() + 1);
    }

    pub(crate) fn written_history(&self) -> usize {
        (self.frame.get() % 2) as usize
    }

    pub(crate) fn history_views(&self) -> [&wgpu::TextureView; 2] {
        [&self.history[0], &self.history[1]]
    }

    pub(crate) fn dilated_view(&self) -> &wgpu::TextureView {
        &self.dilated
    }

    pub(crate) fn sharpens(&self) -> bool {
        self.sharpens.get()
    }
}

pub(crate) fn create_temporal_view_buffer(device: &wgpu::Device) -> wgpu::Buffer {
    buffers::uniform(
        device,
        "temporal_view",
        std::mem::size_of::<TemporalView>() as u64,
    )
}

pub(crate) struct HeldBuffers {
    cycles: wgpu::Buffer,
    cycle_targets: wgpu::Buffer,
    pub(crate) steady: wgpu::Buffer,
    made: bool,
}

impl HeldBuffers {
    fn new(device: &wgpu::Device, size: Option<[u32; 2]>) -> Self {
        let pixels = match size {
            Some([width, height]) if !scene_multisampled() => {
                u64::from(width.max(1)) * u64::from(height.max(1))
            }
            _ => 1,
        };
        let buffer = |label, bytes| {
            device.create_buffer(&wgpu::BufferDescriptor {
                label: Some(label),
                size: pixels * bytes,
                usage: wgpu::BufferUsages::STORAGE,
                mapped_at_creation: false,
            })
        };
        Self {
            cycles: buffer("temporal_cycles", CYCLE_BYTES),
            cycle_targets: buffer("temporal_cycle_targets", CYCLE_TARGET_BYTES),
            steady: buffer("temporal_steady_depth", STEADY_BYTES),
            made: size.is_some(),
        }
    }
}

struct TemporalTargets {
    history: [wgpu::TextureView; 2],
    meta: [wgpu::TextureView; 2],
    misses: wgpu::Buffer,
    misses_tiles: wgpu::Buffer,
    misses_tile_words: u32,
    misses_tiles_x: u32,
    dilated: wgpu::TextureView,
    previous_distance: wgpu::Buffer,
    distance: [wgpu::Buffer; 2],
    output: wgpu::TextureView,
    motion: wgpu::TextureView,
    motion_texture: wgpu::Texture,
    translucent_distance: wgpu::TextureView,
}

fn temporal_targets(device: &wgpu::Device, width: u32, height: u32) -> TemporalTargets {
    let distance_size = (width, height);
    let (width, height) = if scene_multisampled() {
        (1, 1)
    } else {
        (width.max(1), height.max(1))
    };
    let texture = |label: &str, format, (width, height): (u32, u32), usage| {
        device.create_texture(&wgpu::TextureDescriptor {
            label: Some(label),
            size: wgpu::Extent3d {
                width: width.max(1),
                height: height.max(1),
                depth_or_array_layers: 1,
            },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format,
            usage: usage | wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_SRC,
            view_formats: &[],
            texture_binding_view_dimension: None,
        })
    };
    let attachment = wgpu::TextureUsages::RENDER_ATTACHMENT;
    let storage = wgpu::TextureUsages::STORAGE_BINDING;
    let resolved = |label, format| texture(label, format, (width, height), storage);
    let view = |texture: wgpu::Texture| texture.create_view(&Default::default());
    let motion = texture("motion_vectors", MOTION_FORMAT, (width, height), attachment);
    let misses_tiles_x = width.div_ceil(RESOLVE_TILE_X);
    let misses_tiles_y = height.div_ceil(RESOLVE_TILE_Y);
    let misses_tile_words = (misses_tiles_x * misses_tiles_y).div_ceil(32).max(1);
    TemporalTargets {
        history: [
            view(resolved("temporal_history_a", HISTORY_FORMAT)),
            view(resolved("temporal_history_b", HISTORY_FORMAT)),
        ],
        meta: [
            view(resolved("temporal_meta_a", META_FORMAT)),
            view(resolved("temporal_meta_b", META_FORMAT)),
        ],
        misses: device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("temporal_misses"),
            size: u64::from(width) * u64::from(height) * MISSES_BYTES,
            usage: wgpu::BufferUsages::STORAGE,
            mapped_at_creation: false,
        }),
        misses_tiles: device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("temporal_misses_tiles"),
            size: u64::from(misses_tile_words) * 2 * 4,
            usage: wgpu::BufferUsages::STORAGE | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        }),
        misses_tile_words,
        misses_tiles_x,
        dilated: view(resolved("temporal_dilated", DILATED_FORMAT)),
        previous_distance: device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("temporal_previous_distance"),
            size: u64::from(width) * u64::from(height) * 4,
            usage: wgpu::BufferUsages::STORAGE | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        }),
        distance: std::array::from_fn(|_| {
            device.create_buffer(&wgpu::BufferDescriptor {
                label: Some("temporal_distance"),
                size: u64::from(width) * u64::from(height) * 4,
                usage: wgpu::BufferUsages::STORAGE,
                mapped_at_creation: false,
            })
        }),
        output: view(resolved("temporal_output", HDR_FORMAT)),
        motion: view(motion.clone()),
        motion_texture: motion,
        translucent_distance: view(texture(
            "translucent_distance",
            TRANSLUCENT_DISTANCE_FORMAT,
            distance_size,
            attachment,
        )),
    }
}

/// Must stay byte-identical to `TemporalUniforms` in
/// `shaders/temporal_common.wgsl`.
#[repr(C)]
#[derive(Copy, Clone, Pod, Zeroable)]
struct TemporalUniforms {
    reprojection: [[f32; 4]; 4],
    display: [f32; 4],
    render: [f32; 4],
    jitter: [f32; 4],
    state: [f32; 4],
    exposure: [f32; 4],
    cycle: [f32; 4],
    epoch: [u32; 4],
}

struct TemporalPipelines {
    dilate: wgpu::ComputePipeline,
    resolve: wgpu::ComputePipeline,
    resolve_direct: Option<wgpu::ComputePipeline>,
    dilate_layout: wgpu::BindGroupLayout,
    resolve_layout: wgpu::BindGroupLayout,
    uniform: wgpu::Buffer,
}

struct TemporalBindGroups {
    dilate: [wgpu::BindGroup; 2],
    resolve: [wgpu::BindGroup; 2],
}

impl TemporalPipelines {
    fn new(device: &wgpu::Device) -> Self {
        let compute = wgpu::ShaderStages::COMPUTE;
        let dilate_layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("temporal_dilate_bgl"),
            entries: &[
                layout::uniform(0, compute),
                layout::depth_texture(1, compute),
                layout::texture(2, compute).unfilterable(),
                layout::storage_texture(3, compute, DILATED_FORMAT),
                layout::storage_mut(4, compute),
                layout::storage_mut(5, compute),
                layout::storage_mut(6, compute),
            ],
        });
        let resolve_layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("temporal_resolve_bgl"),
            entries: &[
                layout::uniform(0, compute),
                layout::texture(1, compute).unfilterable(),
                layout::texture(2, compute).unfilterable(),
                layout::storage(3, compute),
                layout::texture(4, compute).uint(),
                layout::texture(5, compute).uint(),
                layout::texture(7, compute),
                layout::texture(8, compute),
                layout::storage_texture(9, compute, HDR_FORMAT),
                layout::storage_texture(10, compute, HISTORY_FORMAT),
                layout::storage_texture(11, compute, META_FORMAT),
                layout::depth_texture(13, compute),
                layout::storage_mut(16, compute),
                layout::storage_mut(17, compute),
                layout::storage_mut(18, compute),
                layout::storage(19, compute),
                layout::storage(20, compute),
                layout::storage_mut(21, compute),
            ],
        });
        let dilate = Self::dilate(device, &dilate_layout, false);
        let resolve = Self::resolve(device, &resolve_layout, false);
        let resolve_direct = Self::resolve_direct(device, &resolve_layout);
        let uniform = buffers::uniform(
            device,
            "temporal_uniforms",
            std::mem::size_of::<TemporalUniforms>() as u64,
        );
        Self {
            dilate,
            resolve,
            resolve_direct,
            dilate_layout,
            resolve_layout,
            uniform,
        }
    }

    fn pipeline(
        device: &wgpu::Device,
        label: &str,
        source: &str,
        layout: &wgpu::BindGroupLayout,
        entry: &str,
        constants: &[(&str, f64)],
    ) -> wgpu::ComputePipeline {
        let shader = crate::render::builtin_shaders::module(device, label, source);
        let pipeline_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some(label),
            bind_group_layouts: &[Some(layout)],
            immediate_size: 0,
        });
        device.create_compute_pipeline(&wgpu::ComputePipelineDescriptor {
            label: Some(label),
            layout: Some(&pipeline_layout),
            module: &shader,
            entry_point: Some(entry),
            compilation_options: wgpu::PipelineCompilationOptions {
                constants,
                ..crate::render::builtin_shaders::writes_before_reading()
            },
            cache: pipeline_cache::current().as_ref(),
        })
    }

    fn dilate(
        device: &wgpu::Device,
        layout: &wgpu::BindGroupLayout,
        holds: bool,
    ) -> wgpu::ComputePipeline {
        let whole = holds || crate::render::builtin_shaders::overridden();
        let constants: &[(&str, f64)] = if whole { &[] } else { &[("HOLDS", 0.0)] };
        Self::pipeline(
            device,
            "temporal_dilate",
            DILATE_SHADER.get(),
            layout,
            "cs_dilate",
            constants,
        )
    }

    fn resolve(
        device: &wgpu::Device,
        layout: &wgpu::BindGroupLayout,
        holds: bool,
    ) -> wgpu::ComputePipeline {
        let whole = holds || crate::render::builtin_shaders::overridden();
        let constants: &[(&str, f64)] = if whole { &[] } else { &[("HOLDS", 0.0)] };
        Self::pipeline(
            device,
            "temporal_resolve",
            RESOLVE_SHADER.get(),
            layout,
            "cs_resolve",
            constants,
        )
    }

    fn resolve_direct(
        device: &wgpu::Device,
        layout: &wgpu::BindGroupLayout,
    ) -> Option<wgpu::ComputePipeline> {
        if crate::render::builtin_shaders::overridden() {
            return None;
        }
        Some(Self::pipeline(
            device,
            "temporal_resolve_direct",
            RESOLVE_SHADER.get(),
            layout,
            "cs_resolve",
            &[("HOLDS", 0.0), ("DIRECT_TONEMAP", 1.0)],
        ))
    }

    fn bind_groups(
        &self,
        device: &wgpu::Device,
        inputs: &TemporalInputs<'_>,
        targets: &TemporalTargets,
        held: &HeldBuffers,
    ) -> Option<TemporalBindGroups> {
        if scene_multisampled() {
            return None;
        }
        let dilate = std::array::from_fn(|written| {
            device.create_bind_group(&wgpu::BindGroupDescriptor {
                label: Some("temporal_dilate_bg"),
                layout: &self.dilate_layout,
                entries: &[
                    bind::buffer(0, &self.uniform),
                    bind::view(1, inputs.depth),
                    bind::view(2, &targets.motion),
                    bind::view(3, &targets.dilated),
                    bind::buffer(4, &targets.previous_distance),
                    bind::buffer(5, &targets.distance[written]),
                    bind::buffer(6, &held.steady),
                ],
            })
        });
        let resolve = std::array::from_fn(|written| {
            device.create_bind_group(&wgpu::BindGroupDescriptor {
                label: Some("temporal_resolve_bg"),
                layout: &self.resolve_layout,
                entries: &[
                    bind::buffer(0, &self.uniform),
                    bind::view(1, inputs.scene),
                    bind::view(2, &targets.dilated),
                    bind::buffer(3, &targets.previous_distance),
                    bind::view(4, &targets.history[1 - written]),
                    bind::view(5, &targets.meta[1 - written]),
                    bind::view(7, inputs.adapted[0]),
                    bind::view(8, inputs.adapted[1]),
                    bind::view(9, &targets.output),
                    bind::view(10, &targets.history[written]),
                    bind::view(11, &targets.meta[written]),
                    bind::view(13, inputs.depth),
                    bind::buffer(16, &targets.misses),
                    bind::buffer(17, &targets.misses_tiles),
                    bind::buffer(18, &held.cycles),
                    bind::buffer(19, &targets.distance[1 - written]),
                    bind::buffer(20, &targets.distance[written]),
                    bind::buffer(21, &held.cycle_targets),
                ],
            })
        });
        Some(TemporalBindGroups { dilate, resolve })
    }
}

impl Gfx {
    pub fn anti_aliasing_in_force(&self) -> AntiAliasing {
        let chosen = settings::current().anti_aliasing();
        if scene_multisampled() {
            AntiAliasing::Multisample
        } else if world_resolved() && chosen.temporal() {
            AntiAliasing::TemporalMultisample
        } else if chosen == AntiAliasing::TemporalMultisample {
            AntiAliasing::Temporal
        } else {
            chosen
        }
    }

    /// Whether temporal anti-aliasing is still settling on what a camera
    /// that stopped sees. A view drawn only when something changes (Studio's)
    /// keeps drawing until it has: drawn a frame at a time, seconds apart,
    /// each frame would step the picture visibly on.
    pub fn temporal_settling(&self) -> bool {
        let temporal = &self.temporal;
        temporal.jitters() && temporal.still_frames.get() < temporal.settle_frames()
    }

    pub fn restart_temporal_settling(&self) {
        self.temporal.still_frames.set(0);
    }

    pub fn note_world_change(&self, changed: bool) {
        let before = self.temporal.world_changed.get();
        self.temporal
            .world_changed
            .set((before << 1 | u8::from(changed)) & 3);
        if changed {
            self.held_world.note_world_change();
            self.restart_temporal_settling();
        }
    }

    pub fn set_temporal_hold(&self, hold: bool) {
        self.temporal.hold.set(hold);
        self.temporal.holds.set(true);
    }

    pub(crate) fn temporal_accumulates(&self) -> bool {
        self.temporal.accumulates.get()
    }

    pub fn set_temporal_accumulation(&self, enabled: bool) {
        if self.temporal.accumulates.replace(enabled) != enabled {
            self.reset_temporal_history();
        }
    }

    #[cfg_attr(not(test), allow(dead_code))]
    pub(crate) fn set_temporal_sharpening(&self, enabled: bool) {
        self.temporal.sharpens.set(enabled);
    }

    pub(crate) fn pause_temporal(&self) -> TemporalPause {
        let temporal = &self.temporal;
        let pause = TemporalPause {
            accumulates: temporal.accumulates.replace(false),
            view_proj: temporal.view_proj.get(),
            previous_view_proj: temporal.previous_view_proj.get(),
            frame: temporal.frame.get(),
            sequence: temporal.sequence.get(),
            history_valid: temporal.history_valid.get(),
            screen_history_valid: self.screen_space.history_valid.replace(false),
        };
        temporal.history_valid.set(false);
        pause
    }

    pub(crate) fn resume_temporal(&self, pause: TemporalPause) {
        let temporal = &self.temporal;
        temporal.accumulates.set(pause.accumulates);
        temporal.view_proj.set(pause.view_proj);
        temporal.previous_view_proj.set(pause.previous_view_proj);
        temporal.frame.set(pause.frame);
        temporal.sequence.set(pause.sequence);
        temporal.history_valid.set(pause.history_valid);
        self.screen_space
            .history_valid
            .set(pause.screen_history_valid);
    }

    pub fn reset_temporal_history(&self) {
        if let Ok(mut graph) = self.graph.try_borrow_mut() {
            graph.reset_history();
        }
        self.temporal.history_valid.set(false);
        self.temporal.previous_view_proj.set(None);
        self.temporal.smaa.forget_history();
        self.screen_space.history_valid.set(false);
        self.screen_space.light_history_valid.set(false);
        #[cfg(feature = "render-reflections")]
        self.screen_space.reflections.history_valid.set(false);
    }

    pub(crate) fn display_rect(&self) -> [f32; 4] {
        self.world_viewport.get().unwrap_or([
            0.0,
            0.0,
            self.config.width as f32,
            self.config.height as f32,
        ])
    }

    pub(crate) fn world_rect(&self) -> [f32; 4] {
        let [x, y, width, height] = self.display_rect();
        let scale = self.render_scale.get();
        if scale >= 0.999 {
            return [x, y, width, height];
        }
        [
            x,
            y,
            (width * scale).round().max(1.0),
            (height * scale).round().max(1.0),
        ]
    }

    pub(crate) fn world_texels(&self) -> [f32; 4] {
        let (render, display) = (self.world_rect(), self.display_rect());
        let jitter = self.temporal.jitter();
        let scale = [render[2] / display[2], render[3] / display[3]];
        [
            scale[0],
            scale[1],
            render[0] - display[0] * scale[0] + jitter.x,
            render[1] - display[1] * scale[1] + jitter.y,
        ]
    }

    pub(crate) fn rect_uv(&self, [x, y, width, height]: [f32; 4]) -> [f32; 4] {
        let target = [self.config.width as f32, self.config.height as f32];
        [
            x / target[0],
            y / target[1],
            width / target[0],
            height / target[1],
        ]
    }

    /// Temporal anti-aliasing, and upscaling with it: `temporal_dilate.wgsl`
    /// over the world's pixels, then `temporal_resolve.wgsl` over the
    /// picture's.
    pub(crate) fn temporal_resolve_pass(&self, frame: &mut FrameContext<'_>) {
        let temporal = &self.temporal;
        if !frame.temporal {
            if !self.secondary_view.get() && !self.interface_only.get() {
                temporal.steady_written.set(false);
            }
            if let Some(t2x) = frame.smaa {
                self.smaa_pass(frame, t2x);
            } else {
                self.spatial_upscale_pass(frame);
            }
            return;
        }
        let Some(bind_groups) = temporal.bind_groups.as_ref() else {
            return;
        };
        let written = temporal.written_history();
        let render = self.world_rect();
        let jitter = temporal.jitter();
        let current = temporal.view_proj.get();
        let previous = temporal.previous_view_proj.get().unwrap_or(current);
        let holding = temporal.holding();
        let flag = |on: bool| if on { 1.0 } else { 0.0 };
        let automatic = self.auto_exposure_settings.get().0 && self.auto_exposure.is_primed();
        if !holding {
            let epoch = temporal.distance_epoch.get() % DISTANCE_EPOCHS + 1;
            temporal.distance_epoch.set(epoch);
            if epoch == 1 {
                frame
                    .encoder
                    .clear_buffer(&temporal.previous_distance, 0, None);
            }
        }
        let half_bytes = u64::from(temporal.misses_tile_words) * 4;
        let next_offset = if written == 0 { 0 } else { half_bytes };
        frame
            .encoder
            .clear_buffer(&temporal.misses_tiles, next_offset, Some(half_bytes));
        let camera_still = temporal.camera_still.get();
        let direct_tonemap = self.tonemap.supports_history()
            && !temporal.holds.get()
            && !holding
            && self.world_clear.get()[3] >= 0.999
            && !self.wants_lens_output(frame)
            && !self.local_exposure_settings.get().with_env().active()
            && self.graph.borrow().is_builtin();
        let load_history_tile =
            !direct_tonemap && temporal.history_valid.get() && (camera_still || holding);
        let camera = self.frame_camera.get();
        let lighting = [
            camera.ambient,
            camera.indoor_ambient,
            camera.sun_dir,
            camera.key_color,
            camera.fill_color,
        ];
        let relit = !holding && temporal.last_lighting.replace(lighting) != lighting;
        let flags = u32::from(camera_still)
            | (u32::from(load_history_tile) << 1)
            | ((written as u32) << 2)
            | (u32::from(relit) << 3)
            | (u32::from(direct_tonemap) << 4);
        self.queue.write_buffer(
            &temporal.pipelines.uniform,
            0,
            bytemuck::bytes_of(&TemporalUniforms {
                // In doubles: a near surface far from the origin must come out
                // to a fraction of a pixel.
                reprojection: (previous.as_dmat4() * current.as_dmat4().inverse())
                    .as_mat4()
                    .to_cols_array_2d(),
                display: self.rect_uv(self.display_rect()),
                render: self.rect_uv(render),
                jitter: [
                    jitter.x,
                    jitter.y,
                    (temporal.sequence.get() % JITTER.len() as u64) as f32,
                    flag(jitter != Vec2::ZERO && temporal.upscale.get() >= 0.999),
                ],
                state: [
                    flag(!temporal.history_valid.get()),
                    flag(temporal.sky_motion_written.replace(false)),
                    flag(holding),
                    flag(world_resolved()),
                ],
                exposure: [
                    self.exposure.get(),
                    flag(automatic),
                    self.auto_exposure.adapted_index() as f32,
                    flag(temporal.sharpens.get()),
                ],
                cycle: [
                    flag(
                        temporal.history_valid.get()
                            && temporal.holds.get()
                            && temporal.jitter_cycle() <= LONGEST_LOCKED_CYCLE,
                    ),
                    temporal.jitter_cycle() as f32,
                    flag(temporal.world_changed.get() != 0),
                    temporal.steady_state(),
                ],
                epoch: [
                    temporal.distance_epoch.get(),
                    flags,
                    temporal.misses_tile_words,
                    temporal.misses_tiles_x,
                ],
            }),
        );
        let mut pass = frame
            .encoder
            .begin_compute_pass(&wgpu::ComputePassDescriptor {
                label: Some("temporal_resolve_pass"),
                timestamp_writes: crate::render::gpu_scopes::compute("temporal_resolve_pass"),
            });
        if !holding {
            temporal.steady_written.set(temporal.holds.get());
            pass.set_pipeline(&temporal.pipelines.dilate);
            pass.set_bind_group(0, &bind_groups.dilate[written], &[]);
            pass.dispatch_workgroups(
                (render[2] as u32).div_ceil(DILATE_TILE),
                (render[3] as u32).div_ceil(DILATE_TILE),
                1,
            );
        }
        drop(pass);
        let mut pass = frame
            .encoder
            .begin_compute_pass(&wgpu::ComputePassDescriptor {
                label: Some("temporal_resolve_main"),
                timestamp_writes: crate::render::gpu_scopes::compute("temporal_resolve_main"),
            });
        let display = self.display_rect();
        let use_direct_pipeline = direct_tonemap
            && !temporal.holds.get()
            && temporal.upscale.get() >= 0.999
            && render == display;
        let resolve_pipeline = if use_direct_pipeline {
            temporal
                .pipelines
                .resolve_direct
                .as_ref()
                .unwrap_or(&temporal.pipelines.resolve)
        } else {
            &temporal.pipelines.resolve
        };
        pass.set_pipeline(resolve_pipeline);
        pass.set_bind_group(0, &bind_groups.resolve[written], &[]);
        pass.dispatch_workgroups(
            self.config.width.div_ceil(RESOLVE_TILE_X),
            self.config.height.div_ceil(RESOLVE_TILE_Y),
            1,
        );
        drop(pass);
        frame.lens_output = temporal.output.clone();
        frame.direct_tonemap = direct_tonemap;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn parse(source: &str) -> naga::Module {
        let module = naga::front::wgsl::parse_str(source)
            .unwrap_or_else(|error| panic!("{}", error.emit_to_string(source)));
        naga::valid::Validator::new(
            naga::valid::ValidationFlags::all(),
            naga::valid::Capabilities::all(),
        )
        .validate(&module)
        .unwrap_or_else(|error| panic!("{error:?}"));
        module
    }

    #[test]
    fn temporal_shaders_validate() {
        parse(DILATE_SHADER.get());
        parse(RESOLVE_SHADER.get());
    }

    #[test]
    fn temporal_uniforms_match_shaders() {
        for source in [DILATE_SHADER, RESOLVE_SHADER] {
            let module = parse(source.get());
            let (_, uniforms) = module
                .global_variables
                .iter()
                .find(|(_, global)| global.name.as_deref() == Some("taa"))
                .expect("the temporal uniforms are bound");
            let mut layouter = naga::proc::Layouter::default();
            layouter
                .update(module.to_ctx())
                .expect("the module lays out");
            assert_eq!(
                layouter[uniforms.ty].size as usize,
                std::mem::size_of::<TemporalUniforms>()
            );
        }
    }

    #[test]
    fn packed_statistics_follow_and_edges_fade() {
        const FROM: [f32; 4] = [0.2, 0.02, 0.01, 0.02];
        const TO: [f32; 4] = [0.203, 0.023, 0.012, 0.023];
        let Ok(gfx) = Gfx::new_offscreen(8, 8) else {
            eprintln!("skipping: no compatible GPU adapter");
            return;
        };
        let vector = |[x, y, z, w]: [f32; 4]| format!("vec4<f32>({x}, {y}, {z}, {w})");
        let source = format!(
            "{}
            @group(0) @binding(40) var<storage, read_write> kept_out: array<vec4<f32>, 2>;
            @compute @workgroup_size(1)
            fn cs_keep() {{
                for (var index = 0; index < 256; index += 1) {{
                    let pixel = vec2<i32>(index % 16, index / 16);
                    var kept = PixelMeta({from}, vec4<f32>(1.0, 0.0, 0.0, 0.0));
                    for (var frame = 1u; frame <= 96u; frame += 1u) {{
                        kept.stats = mix(kept.stats, {to}, STATS_RATE);
                        kept.edges.x = max(kept.edges.x - EDGE_FADE, 0.0);
                        let noise = meta_noise(pixel, frame % 63u + 1u);
                        kept = decode_meta(encode_meta(kept.stats, kept.edges, noise));
                        if frame == 12u {{ kept_out[1].x = kept.edges.x; }}
                        if frame == 24u {{ kept_out[1].y = kept.edges.x; }}
                    }}
                    kept_out[0] += kept.stats / 256.0;
                }}
            }}",
            RESOLVE_SHADER.get(),
            from = vector(FROM),
            to = vector(TO),
        );
        let shader = crate::render::builtin_shaders::module(&gfx.device, "keep", source);
        let pipeline = gfx
            .device
            .create_compute_pipeline(&wgpu::ComputePipelineDescriptor {
                label: Some("keep"),
                layout: None,
                module: &shader,
                entry_point: Some("cs_keep"),
                compilation_options: Default::default(),
                cache: None,
            });
        let kept = gfx.device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("kept"),
            size: 32,
            usage: wgpu::BufferUsages::STORAGE | wgpu::BufferUsages::COPY_SRC,
            mapped_at_creation: false,
        });
        let read = buffers::readback(&gfx.device, "kept_read", 32);
        let group = gfx.device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("keep"),
            layout: &pipeline.get_bind_group_layout(0),
            entries: &[bind::buffer(40, &kept)],
        });
        let mut encoder = gfx.device.create_command_encoder(&Default::default());
        {
            let mut pass = encoder.begin_compute_pass(&Default::default());
            pass.set_pipeline(&pipeline);
            pass.set_bind_group(0, &group, &[]);
            pass.dispatch_workgroups(1, 1, 1);
        }
        encoder.copy_buffer_to_buffer(&kept, 0, &read, 0, 32);
        gfx.queue.submit([encoder.finish()]);
        read.slice(..)
            .map_async(wgpu::MapMode::Read, |mapped| mapped.expect("mapped"));
        gfx.device
            .poll(wgpu::PollType::wait_indefinitely())
            .expect("the statistics are kept");
        let mapped = read.slice(..).get_mapped_range().expect("mapped");
        let values: [f32; 8] = bytemuck::pod_read_unaligned(&mapped);
        for ((name, kept), to) in ["mean", "deviation", "drift", "spread"]
            .iter()
            .zip(&values)
            .zip(TO)
        {
            assert!((kept - to).abs() < 5e-4, "{name} is {kept}, not {to}");
        }
        let (half, gone) = (values[4], values[5]);
        assert!(
            (half - 0.5).abs() < 0.01,
            "an edge is {half} after 12 frames"
        );
        assert!(gone < 0.01, "an edge is still {gone} after 24 frames");
    }

    #[test]
    fn upscaled_jitter_is_centred_and_covers_pixel() {
        for phases in [8u64, 13, 32, 50] {
            let points: Vec<Vec2> = (0..phases)
                .map(|phase| upscale_jitter(phase, phases))
                .collect();
            let mean = points.iter().sum::<Vec2>() / phases as f32;
            assert!(mean.length() < 1e-5, "{phases} phases: mean {mean}");
            for point in &points {
                assert!(point.abs().max_element() < 0.55, "{phases} phases: {point}");
            }
            for quadrant in 0..4 {
                let side = Vec2::new(
                    if quadrant & 1 == 0 { -1.0 } else { 1.0 },
                    if quadrant & 2 == 0 { -1.0 } else { 1.0 },
                );
                assert!(
                    points
                        .iter()
                        .any(|point| (*point * side).min_element() > 0.0)
                );
            }
        }
    }
}
