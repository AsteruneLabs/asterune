use std::collections::HashMap;
use std::sync::Arc;

use asterune_text::{FaceSpec, GuiFontFace, TextLayout, TextStyle};
use bytemuck::Pod;
use wgpu::util::DeviceExt;

use crate::render::gfx::pipeline_cache;
use crate::render::glyph::{GlyphAtlas, WHITE_UV_RECT};
use crate::render::gui::backdrop::{self, GuiBackdrop};
use crate::render::gui::damage::{Area, Drawing, Item, Region, cut, mix, mix_bytes};
use crate::render::gui::effects::{self, EFFECT_ROWS, EffectPipeline, EffectPipelines};
use crate::render::gui::expand::{
    EffectPlan, GuiInstanceData, LayerPlan, TextQuadCache, expand_render_data_cached,
    prepare_instances_into, try_patch_text_runs,
};
use crate::render::gui::ramps::GradientRamps;
use crate::render::gui::types::{
    GUI_SHADER_SOURCE, GuiClipEntry, GuiEffectDraw, GuiGradient, GuiInstance, GuiPaintEntry,
    GuiQuad, GuiRenderData, GuiVertex, GuiViewportUniform, INITIAL_INSTANCE_CAPACITY,
    INITIAL_TABLE_ROWS, MODE_GLYPH, MODE_INNER_SHADOW, MODE_PATH, MODE_PATH_FILL, MODE_SCENE,
    MODE_SHAPE, inside_rounded,
};
use crate::render::gui_images::GuiImageSlot;
use crate::render::layout::{self, Shape};
use crate::render::{bind, buffers};

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(super) struct ScissorRect {
    pub(super) x: u32,
    pub(super) y: u32,
    pub(super) w: u32,
    pub(super) h: u32,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(super) struct GuiBatch {
    pub(super) first_instance: u32,
    pub(super) instance_count: u32,
    pub(super) scissor: ScissorRect,
    pub(super) backdrop: u16,
    pub(super) pipeline: u16,
    pub(super) layer: u16,
}

impl GuiBatch {
    pub(super) fn plain(first_instance: u32, scissor: ScissorRect) -> Self {
        Self {
            first_instance,
            instance_count: 1,
            scissor,
            backdrop: 0,
            pipeline: 0,
            layer: 0,
        }
    }
}

#[derive(Clone, Debug, Eq, Hash, PartialEq)]
pub(super) struct TextLayoutKey {
    pub(super) text: String,
    pub(super) style: TextStyle,
    pub(super) max_width_bits: Option<u32>,
    pub(super) faces: Vec<(u32, GuiFontFace)>,
    pub(super) spec: Option<FaceSpec>,
    pub(super) runs: Vec<u32>,
    pub(super) images: Vec<u32>,
}

pub(super) const LAYER_BLENDING: wgpu::BlendState = wgpu::BlendState {
    color: wgpu::BlendComponent {
        src_factor: wgpu::BlendFactor::SrcAlpha,
        dst_factor: wgpu::BlendFactor::OneMinusSrcAlpha,
        operation: wgpu::BlendOperation::Add,
    },
    alpha: wgpu::BlendComponent {
        src_factor: wgpu::BlendFactor::One,
        dst_factor: wgpu::BlendFactor::OneMinusSrcAlpha,
        operation: wgpu::BlendOperation::Add,
    },
};

const MAX_LAYERS: usize = 256;
const VIEWPORT_STRIDE: u64 = 256;

struct LayerTarget {
    element: u64,
    /// What the texture holds, if anything.
    drawn: Option<Drawn>,
    size: (u32, u32),
    view: wgpu::TextureView,
    bind_group: wgpu::BindGroup,
    capture_binding: wgpu::BindGroup,
    share: wgpu::Buffer,
}

#[derive(Default)]
struct Drawn {
    drawing: Drawing,
    area: Area,
    epoch: u64,
}

impl Drawn {
    fn changes(&self, next: &Drawn) -> Region {
        if self.area != next.area || self.epoch != next.epoch {
            return Region::whole(next.area);
        }
        next.drawing.changes_from(&self.drawing)
    }
}

/// A list of batches about to be drawn.
#[derive(Default)]
struct ListPlan {
    next: Drawn,
    region: Region,
    /// Where each batch's items start.
    starts: Vec<usize>,
    captures: usize,
}

/// A window's picture, kept so that a frame draws only what changed.
struct Canvas {
    texture: wgpu::Texture,
    view: wgpu::TextureView,
}

#[derive(Clone, Copy)]
enum Begin {
    Keep,
    Clear([f32; 4]),
    Erase([f32; 4]),
}

impl Begin {
    fn over(region: &Region, area: Area, color: [f32; 4]) -> Self {
        if region.pixels() == area.pixels() {
            Self::Clear(color)
        } else {
            Self::Erase(color)
        }
    }
}

/// Above this share of the window, keeping a copy of it costs more than it saves.
const MOST_KEPT: f32 = 0.85;

const LEAST_SPLIT: i64 = 64 * 64;

#[derive(Clone, Copy, Debug)]
struct Timeline {
    start: f32,
    duration: f32,
    reads: effects::Reads,
}

impl Timeline {
    /// Whether the effect is part way through its own time.
    fn moves_at(&self, now: f32) -> bool {
        let running = effects::since(now, self.start) < self.duration;
        (self.reads.elapsed && (running || self.duration <= 0.0))
            || (self.reads.progress && running)
    }
}

pub(super) fn gui_render_pipeline(
    device: &wgpu::Device,
    layout: &wgpu::PipelineLayout,
    module: &wgpu::ShaderModule,
    (vertex, fragment): (&str, &str),
    format: wgpu::TextureFormat,
    blend: Option<wgpu::BlendState>,
    label: &str,
) -> wgpu::RenderPipeline {
    device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
        label: Some(label),
        layout: Some(layout),
        vertex: wgpu::VertexState {
            module,
            entry_point: Some(vertex),
            compilation_options: Default::default(),
            buffers: &[
                Some(wgpu::VertexBufferLayout {
                    array_stride: std::mem::size_of::<GuiVertex>() as u64,
                    step_mode: wgpu::VertexStepMode::Vertex,
                    attributes: &wgpu::vertex_attr_array![0 => Float32x2, 1 => Float32x2],
                }),
                Some(wgpu::VertexBufferLayout {
                    array_stride: std::mem::size_of::<GuiInstance>() as u64,
                    step_mode: wgpu::VertexStepMode::Instance,
                    attributes: &wgpu::vertex_attr_array![
                        2 => Float32x4, 3 => Float32x4, 4 => Float32x4, 5 => Float32x4,
                        6 => Float32x4, 7 => Float32x4, 8 => Float32x4, 9 => Float32x4,
                        10 => Float32x4, 11 => Float32x4, 12 => Float32x4, 13 => Float32x4,
                        14 => Float32x4,
                    ],
                }),
            ],
        },
        fragment: Some(wgpu::FragmentState {
            module,
            entry_point: Some(fragment),
            compilation_options: Default::default(),
            targets: &[Some(wgpu::ColorTargetState {
                format,
                blend,
                write_mask: wgpu::ColorWrites::ALL,
            })],
        }),
        primitive: wgpu::PrimitiveState {
            topology: wgpu::PrimitiveTopology::TriangleList,
            cull_mode: None,
            ..Default::default()
        },
        depth_stencil: None,
        multisample: wgpu::MultisampleState::default(),
        multiview_mask: None,
        cache: pipeline_cache::current().as_ref(),
    })
}

pub(crate) struct GuiPipeline {
    format: wgpu::TextureFormat,
    pipeline: wgpu::RenderPipeline,
    layer_pipeline: wgpu::RenderPipeline,
    opaque_pipeline: wgpu::RenderPipeline,
    flat_pipeline: wgpu::RenderPipeline,
    flat_layer_pipeline: wgpu::RenderPipeline,
    erase_pipeline: wgpu::RenderPipeline,
    glyph_atlas: GlyphAtlas,
    ramps: GradientRamps,
    texture_layout: wgpu::BindGroupLayout,
    scene_sampler: wgpu::Sampler,
    pixel_sampler: wgpu::Sampler,
    scene_uvs: Vec<[f32; 4]>,
    scene_view: wgpu::TextureView,
    image_view: wgpu::TextureView,
    backdrop: GuiBackdrop,
    backdrop_placeholder: wgpu::TextureView,
    image_slots: Vec<Option<GuiImageSlot>>,
    texture_bind_group: wgpu::BindGroup,
    viewport_bind_group: wgpu::BindGroup,
    viewport_buffer: wgpu::Buffer,
    uploaded_viewports: Vec<GuiViewportUniform>,
    table_layout: wgpu::BindGroupLayout,
    table_bind_group: wgpu::BindGroup,
    paint_buffer: wgpu::Buffer,
    clip_buffer: wgpu::Buffer,
    point_buffer: wgpu::Buffer,
    effect_buffer: wgpu::Buffer,
    paint_rows: usize,
    clip_rows: usize,
    point_rows: usize,
    effect_rows: usize,
    effect_table: Vec<[f32; 4]>,
    uploaded_effect_table: Vec<[f32; 4]>,
    pub(super) effect_pipelines: EffectPipelines,
    frame_pipelines: Vec<Arc<EffectPipeline>>,
    frame_shaders: Vec<u64>,
    layer_layout: wgpu::BindGroupLayout,
    no_layer: wgpu::BindGroup,
    layer_targets: Vec<LayerTarget>,
    effect_starts: HashMap<(u64, i32, u64), f32>,
    timelines: Vec<Timeline>,
    pointer: Option<[f32; 2]>,
    vertex_buffer: wgpu::Buffer,
    instance_buffer: wgpu::Buffer,
    instance_capacity: usize,
    expanded_quads: Vec<GuiQuad>,
    run_starts: Vec<usize>,
    pub(super) prepared: GuiInstanceData,
    previous: GuiInstanceData,
    text_layout_cache: rustc_hash::FxHashMap<TextLayoutKey, TextLayout>,
    pub(super) text_quads: TextQuadCache,
    prepared_frame: Option<((u32, u32), GuiRenderData)>,
    /// Goes up when pixels change under items that do not.
    epoch: u64,
    atlas_generation: u64,
    image_rewrites: u64,
    gradient_keys: Vec<u64>,
    instance_keys: Vec<u64>,
    screen: ListPlan,
    layer_plans: Vec<ListPlan>,
    /// An effect was still running when the last frame was drawn.
    unfinished: bool,
    shown: Option<(Drawn, [f32; 4])>,
    canvas: Option<Canvas>,
    canvas_current: bool,
    #[cfg(any(test, feature = "test-support"))]
    pub(super) preparations: usize,
    #[cfg(any(test, feature = "test-support"))]
    pub(super) conservative_clipping: bool,
    software: bool,
}

fn placeholder(
    device: &wgpu::Device,
    label: &str,
    dimension: Option<wgpu::TextureViewDimension>,
) -> wgpu::TextureView {
    device
        .create_texture(&wgpu::TextureDescriptor {
            label: Some(label),
            size: wgpu::Extent3d {
                width: 1,
                height: 1,
                depth_or_array_layers: 1,
            },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: wgpu::TextureFormat::Rgba8Unorm,
            usage: wgpu::TextureUsages::TEXTURE_BINDING,
            view_formats: &[],
            texture_binding_view_dimension: None,
        })
        .create_view(&wgpu::TextureViewDescriptor {
            dimension,
            ..Default::default()
        })
}

impl GuiPipeline {
    pub(crate) fn new(
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        format: wgpu::TextureFormat,
    ) -> anyhow::Result<Self> {
        let texture_layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("gui_texture_layout"),
            entries: &[
                layout::texture(0, wgpu::ShaderStages::FRAGMENT),
                layout::sampler(1, wgpu::ShaderStages::FRAGMENT),
                layout::texture(2, wgpu::ShaderStages::FRAGMENT),
                layout::sampler(3, wgpu::ShaderStages::FRAGMENT),
                layout::texture(4, wgpu::ShaderStages::FRAGMENT),
                layout::sampler(5, wgpu::ShaderStages::FRAGMENT),
                layout::texture(6, wgpu::ShaderStages::FRAGMENT).array(),
                layout::sampler(7, wgpu::ShaderStages::FRAGMENT),
                layout::sampler(8, wgpu::ShaderStages::FRAGMENT).non_filtering(),
                layout::texture(9, wgpu::ShaderStages::FRAGMENT),
                layout::texture(10, wgpu::ShaderStages::FRAGMENT),
            ],
        });
        let viewport_layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("gui_viewport_layout"),
            entries: &[layout::uniform(
                0,
                wgpu::ShaderStages::VERTEX | wgpu::ShaderStages::FRAGMENT,
            )
            .dynamic_offset()],
        });
        let table_layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("gui_table_layout"),
            entries: &[
                layout::storage(0, wgpu::ShaderStages::FRAGMENT),
                layout::storage(1, wgpu::ShaderStages::FRAGMENT),
                layout::storage(2, wgpu::ShaderStages::FRAGMENT),
                layout::storage(3, wgpu::ShaderStages::FRAGMENT),
            ],
        });
        let layer_layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("gui_layer_layout"),
            entries: &[layout::texture(0, wgpu::ShaderStages::FRAGMENT)],
        });
        let shader =
            crate::render::builtin_shaders::module(device, "gui_shader", GUI_SHADER_SOURCE);
        let pipeline_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("gui_pipeline_layout"),
            bind_group_layouts: &[
                Some(&texture_layout),
                Some(&viewport_layout),
                Some(&table_layout),
            ],
            immediate_size: 0,
        });
        let effect_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("gui_effect_pipeline_layout"),
            bind_group_layouts: &[
                Some(&texture_layout),
                Some(&viewport_layout),
                Some(&table_layout),
                Some(&layer_layout),
            ],
            immediate_size: 0,
        });
        let pipeline = gui_render_pipeline(
            device,
            &pipeline_layout,
            &shader,
            ("vs_main", "fs_main"),
            format,
            Some(wgpu::BlendState::ALPHA_BLENDING),
            "gui_pipeline",
        );
        let layer_pipeline = gui_render_pipeline(
            device,
            &pipeline_layout,
            &shader,
            ("vs_main", "fs_main"),
            format,
            Some(LAYER_BLENDING),
            "gui_layer_pipeline",
        );
        let flat = |blend, label| {
            gui_render_pipeline(
                device,
                &pipeline_layout,
                &shader,
                ("vs_flat", "fs_flat"),
                format,
                blend,
                label,
            )
        };
        let opaque_pipeline = flat(None, "gui_opaque_pipeline");
        let flat_pipeline = flat(Some(wgpu::BlendState::ALPHA_BLENDING), "gui_flat_pipeline");
        let flat_layer_pipeline = flat(Some(LAYER_BLENDING), "gui_flat_layer_pipeline");
        let erase = wgpu::BlendComponent {
            src_factor: wgpu::BlendFactor::Constant,
            dst_factor: wgpu::BlendFactor::Zero,
            operation: wgpu::BlendOperation::Add,
        };
        let erase_pipeline = gui_render_pipeline(
            device,
            &pipeline_layout,
            &shader,
            ("vs_erase", "fs_erase"),
            format,
            Some(wgpu::BlendState {
                color: erase,
                alpha: erase,
            }),
            "gui_erase_pipeline",
        );

        let glyph_atlas = GlyphAtlas::new(device, queue)?;
        let ramps = GradientRamps::new(device);
        let scene_sampler = device.create_sampler(&wgpu::SamplerDescriptor {
            label: Some("gui_scene_sampler"),
            address_mode_u: wgpu::AddressMode::ClampToEdge,
            address_mode_v: wgpu::AddressMode::ClampToEdge,
            mag_filter: wgpu::FilterMode::Linear,
            min_filter: wgpu::FilterMode::Linear,
            ..Default::default()
        });
        let pixel_sampler = device.create_sampler(&wgpu::SamplerDescriptor {
            label: Some("gui_pixel_sampler"),
            address_mode_u: wgpu::AddressMode::ClampToEdge,
            address_mode_v: wgpu::AddressMode::ClampToEdge,
            mag_filter: wgpu::FilterMode::Nearest,
            min_filter: wgpu::FilterMode::Nearest,
            mipmap_filter: wgpu::MipmapFilterMode::Nearest,
            ..Default::default()
        });
        let scene_placeholder = placeholder(device, "gui_scene_placeholder", None);
        let image_placeholder = placeholder(
            device,
            "gui_image_placeholder",
            Some(wgpu::TextureViewDimension::D2Array),
        );
        let backdrop_placeholder = placeholder(device, "gui_backdrop_placeholder", None);
        let texture_bind_group = create_gui_texture_bind_group(
            device,
            &texture_layout,
            &glyph_atlas,
            &ramps,
            &scene_placeholder,
            &scene_sampler,
            &image_placeholder,
            &pixel_sampler,
            (&backdrop_placeholder, &backdrop_placeholder),
        );
        let viewport_buffer = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("gui_viewport_uniform"),
            size: VIEWPORT_STRIDE * (1 + MAX_LAYERS as u64),
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        let viewport_bind_group = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("gui_viewport_bind_group"),
            layout: &viewport_layout,
            entries: &[wgpu::BindGroupEntry {
                binding: 0,
                resource: wgpu::BindingResource::Buffer(wgpu::BufferBinding {
                    buffer: &viewport_buffer,
                    offset: 0,
                    size: wgpu::BufferSize::new(std::mem::size_of::<GuiViewportUniform>() as u64),
                }),
            }],
        });
        let paint_buffer =
            create_table_buffer::<GuiPaintEntry>(device, "gui_paint_table", INITIAL_TABLE_ROWS);
        let clip_buffer =
            create_table_buffer::<GuiClipEntry>(device, "gui_clip_table", INITIAL_TABLE_ROWS);
        let point_buffer =
            create_table_buffer::<[f32; 4]>(device, "gui_path_points", INITIAL_TABLE_ROWS);
        let effect_buffer =
            create_table_buffer::<[f32; 4]>(device, "gui_effect_table", INITIAL_TABLE_ROWS);
        let table_bind_group = create_table_bind_group(
            device,
            &table_layout,
            [&paint_buffer, &clip_buffer, &point_buffer, &effect_buffer],
        );
        let no_layer = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("gui_no_layer"),
            layout: &layer_layout,
            entries: &[bind::view(0, &backdrop_placeholder)],
        });
        let vertices = [
            GuiVertex {
                position: [0.0, 0.0],
                uv: [0.0, 0.0],
            },
            GuiVertex {
                position: [1.0, 0.0],
                uv: [1.0, 0.0],
            },
            GuiVertex {
                position: [1.0, 1.0],
                uv: [1.0, 1.0],
            },
            GuiVertex {
                position: [0.0, 0.0],
                uv: [0.0, 0.0],
            },
            GuiVertex {
                position: [1.0, 1.0],
                uv: [1.0, 1.0],
            },
            GuiVertex {
                position: [0.0, 1.0],
                uv: [0.0, 1.0],
            },
        ];
        let vertex_buffer = device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
            label: Some("gui_unit_quad"),
            contents: bytemuck::cast_slice(&vertices),
            usage: wgpu::BufferUsages::VERTEX,
        });
        let instance_buffer = create_instance_buffer(device, INITIAL_INSTANCE_CAPACITY);

        Ok(Self {
            format,
            pipeline,
            layer_pipeline,
            opaque_pipeline,
            flat_pipeline,
            flat_layer_pipeline,
            erase_pipeline,
            glyph_atlas,
            ramps,
            texture_layout,
            scene_sampler,
            pixel_sampler,
            scene_uvs: Vec::new(),
            scene_view: scene_placeholder.clone(),
            image_view: image_placeholder,
            backdrop: GuiBackdrop::new(device, format),
            backdrop_placeholder,
            image_slots: Vec::new(),
            texture_bind_group,
            viewport_bind_group,
            viewport_buffer,
            uploaded_viewports: Vec::new(),
            table_layout,
            table_bind_group,
            paint_buffer,
            clip_buffer,
            point_buffer,
            effect_buffer,
            paint_rows: INITIAL_TABLE_ROWS,
            clip_rows: INITIAL_TABLE_ROWS,
            point_rows: INITIAL_TABLE_ROWS,
            effect_rows: INITIAL_TABLE_ROWS,
            effect_table: Vec::new(),
            uploaded_effect_table: Vec::new(),
            effect_pipelines: EffectPipelines::new(effect_layout, format),
            frame_pipelines: Vec::new(),
            frame_shaders: Vec::new(),
            layer_layout,
            no_layer,
            layer_targets: Vec::new(),
            effect_starts: HashMap::new(),
            timelines: Vec::new(),
            pointer: None,
            vertex_buffer,
            instance_buffer,
            instance_capacity: INITIAL_INSTANCE_CAPACITY,
            expanded_quads: Vec::new(),
            run_starts: Vec::new(),
            prepared: GuiInstanceData::default(),
            previous: GuiInstanceData::default(),
            text_layout_cache: Default::default(),
            text_quads: TextQuadCache::default(),
            prepared_frame: None,
            epoch: 0,
            atlas_generation: 0,
            image_rewrites: 0,
            gradient_keys: Vec::new(),
            instance_keys: Vec::new(),
            screen: ListPlan::default(),
            layer_plans: Vec::new(),
            unfinished: false,
            shown: None,
            canvas: None,
            canvas_current: false,
            #[cfg(any(test, feature = "test-support"))]
            preparations: 0,
            #[cfg(any(test, feature = "test-support"))]
            conservative_clipping: false,
            software: false,
        })
    }

    pub(crate) fn set_scene_atlas(&mut self, device: &wgpu::Device, atlas: &wgpu::TextureView) {
        self.scene_view = atlas.clone();
        self.epoch += 1;
        self.rebind_textures(device);
    }

    pub(crate) fn set_image_atlas(&mut self, device: &wgpu::Device, atlas: &wgpu::TextureView) {
        self.image_view = atlas.clone();
        self.epoch += 1;
        self.rebind_textures(device);
    }

    pub(crate) fn note_image_rewrites(&mut self, rewrites: u64) {
        if self.image_rewrites != rewrites {
            self.image_rewrites = rewrites;
            self.epoch += 1;
        }
    }

    pub(crate) fn set_pointer(&mut self, pointer: Option<[f32; 2]>) {
        self.pointer = pointer;
    }

    pub(crate) fn set_software(&mut self, software: bool) {
        self.software = software;
    }

    /// Tests compare the shortcuts with a picture drawn without any.
    fn optimizes(&self) -> bool {
        #[cfg(any(test, feature = "test-support"))]
        return !self.conservative_clipping;
        #[cfg(not(any(test, feature = "test-support")))]
        true
    }

    fn held_still(&self) -> bool {
        effects::reduced_motion() || self.software
    }

    pub(crate) fn animating(&self) -> bool {
        if self.effect_pipelines.building() {
            return true;
        }
        if self.unfinished {
            return true;
        }
        if self.held_still() {
            return false;
        }
        let now = effects::clock();
        self.timelines
            .iter()
            .any(|timeline| timeline.reads.time || timeline.moves_at(now))
    }

    pub(crate) fn follows_pointer(&self) -> bool {
        self.timelines.iter().any(|timeline| timeline.reads.pointer)
    }

    pub(crate) fn finish_effects(&mut self) {
        self.effect_pipelines.finish_building();
        self.prepared_frame = None;
    }

    fn rebind_textures(&mut self, device: &wgpu::Device) {
        self.texture_bind_group = create_gui_texture_bind_group(
            device,
            &self.texture_layout,
            &self.glyph_atlas,
            &self.ramps,
            &self.scene_view,
            &self.scene_sampler,
            &self.image_view,
            &self.pixel_sampler,
            (
                self.backdrop.view().unwrap_or(&self.backdrop_placeholder),
                self.backdrop
                    .sharp_view()
                    .unwrap_or(&self.backdrop_placeholder),
            ),
        );
        self.prepared_frame = None;
    }

    pub(crate) fn prepare(
        &mut self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        viewport: (u32, u32),
        data: &GuiRenderData,
        scene_uvs: &[[f32; 4]],
        image_slots: &[Option<GuiImageSlot>],
    ) -> anyhow::Result<()> {
        if self.effect_pipelines.collect() {
            self.prepared_frame = None;
        }
        if self
            .prepared_frame
            .as_ref()
            .is_some_and(|(size, previous)| *size == viewport && previous == data)
            && self.text_quads.fallbacks_current()
            && self.scene_uvs == scene_uvs
            && self.image_slots == image_slots
        {
            self.write_viewports(queue, viewport);
            return Ok(());
        }
        let optimize_clips = self.optimizes();
        if let Some((prev_size, prev_data)) = self.prepared_frame.as_mut()
            && *prev_size == viewport
            && self.text_quads.fallbacks_current()
            && self.scene_uvs == scene_uvs
            && self.image_slots == image_slots
            && try_patch_text_runs(
                &mut self.glyph_atlas,
                queue,
                viewport,
                data,
                prev_data,
                &mut self.text_layout_cache,
                &mut self.text_quads,
                &mut self.expanded_quads,
                &self.run_starts,
                &mut self.prepared,
                &self.instance_buffer,
                optimize_clips,
            )?
        {
            #[cfg(any(test, feature = "test-support"))]
            {
                self.preparations += 1;
            }
            self.instance_keys.clear();
            self.write_viewports(queue, viewport);
            return Ok(());
        }
        self.instance_keys.clear();
        self.scene_uvs.clear();
        self.scene_uvs.extend_from_slice(scene_uvs);
        self.image_slots.clear();
        self.image_slots.extend_from_slice(image_slots);
        let retained_frame = self.prepared_frame.take();
        #[cfg(any(test, feature = "test-support"))]
        {
            self.preparations += 1;
        }
        if self.ramps.upload(device, queue, &data.gradients) {
            self.rebind_textures(device);
        }
        expand_render_data_cached(
            &mut self.glyph_atlas,
            queue,
            data,
            &mut self.text_layout_cache,
            &mut self.text_quads,
            &mut self.expanded_quads,
            &mut self.run_starts,
        )?;
        let plans = self.plan_effects(device, data, viewport);
        std::mem::swap(&mut self.previous, &mut self.prepared);
        prepare_instances_into(
            &self.expanded_quads,
            &data.gradients,
            &data.paths,
            self.ramps.capacity(),
            viewport,
            scene_uvs,
            image_slots,
            &plans,
            &mut self.prepared,
            optimize_clips,
        );
        self.fit_layers(device);
        self.write_layer_rows();
        for (layer, target) in self.prepared.layers.iter().zip(&self.layer_targets) {
            GuiBackdrop::place_layer(queue, &target.share, layer.bounds, target.size);
        }
        self.gradient_keys.clear();
        self.gradient_keys
            .extend(data.gradients.iter().map(GuiGradient::key));
        let prepared = &self.prepared;
        let mut regroup = false;
        if prepared.paints.len() > self.paint_rows {
            self.paint_rows = prepared.paints.len().next_power_of_two();
            self.paint_buffer =
                create_table_buffer::<GuiPaintEntry>(device, "gui_paint_table", self.paint_rows);
            regroup = true;
        }
        if prepared.clips.len() > self.clip_rows {
            self.clip_rows = prepared.clips.len().next_power_of_two();
            self.clip_buffer =
                create_table_buffer::<GuiClipEntry>(device, "gui_clip_table", self.clip_rows);
            regroup = true;
        }
        if prepared.points.len() > self.point_rows {
            self.point_rows = prepared.points.len().next_power_of_two();
            self.point_buffer =
                create_table_buffer::<[f32; 4]>(device, "gui_path_points", self.point_rows);
            regroup = true;
        }
        if self.effect_table.len() > self.effect_rows {
            self.effect_rows = self.effect_table.len().next_power_of_two();
            self.effect_buffer =
                create_table_buffer::<[f32; 4]>(device, "gui_effect_table", self.effect_rows);
            self.uploaded_effect_table.clear();
            regroup = true;
        }
        if regroup {
            self.table_bind_group = create_table_bind_group(
                device,
                &self.table_layout,
                [
                    &self.paint_buffer,
                    &self.clip_buffer,
                    &self.point_buffer,
                    &self.effect_buffer,
                ],
            );
        }
        if bytemuck::cast_slice::<_, u8>(&prepared.points)
            != bytemuck::cast_slice::<_, u8>(&self.previous.points)
            || regroup
        {
            queue.write_buffer(
                &self.point_buffer,
                0,
                bytemuck::cast_slice(&prepared.points),
            );
        }
        if bytemuck::cast_slice::<_, u8>(&prepared.paints)
            != bytemuck::cast_slice::<_, u8>(&self.previous.paints)
            || regroup
        {
            queue.write_buffer(
                &self.paint_buffer,
                0,
                bytemuck::cast_slice(&prepared.paints),
            );
        }
        if bytemuck::cast_slice::<_, u8>(&prepared.clips)
            != bytemuck::cast_slice::<_, u8>(&self.previous.clips)
            || regroup
        {
            queue.write_buffer(&self.clip_buffer, 0, bytemuck::cast_slice(&prepared.clips));
        }
        if !self.effect_table.is_empty() && self.effect_table != self.uploaded_effect_table {
            queue.write_buffer(
                &self.effect_buffer,
                0,
                bytemuck::cast_slice(&self.effect_table),
            );
            self.uploaded_effect_table.clone_from(&self.effect_table);
        }
        self.write_viewports(queue, viewport);
        let instances = &self.prepared.instances;
        if instances.is_empty() {
            self.remember_frame(viewport, data, retained_frame);
            return Ok(());
        }
        let grew = instances.len() > self.instance_capacity;
        if grew {
            self.instance_capacity = instances.len().next_power_of_two();
            self.instance_buffer = create_instance_buffer(device, self.instance_capacity);
        }
        let force_full = grew || !optimize_clips;
        write_instance_pages(
            queue,
            &self.instance_buffer,
            bytemuck::cast_slice(instances),
            bytemuck::cast_slice(&self.previous.instances),
            force_full,
        );
        self.remember_frame(viewport, data, retained_frame);
        Ok(())
    }

    fn plan_effects(
        &mut self,
        device: &wgpu::Device,
        data: &GuiRenderData,
        viewport: (u32, u32),
    ) -> Vec<EffectPlan> {
        self.frame_pipelines.clear();
        self.frame_shaders.clear();
        self.effect_table.clear();
        self.timelines.clear();
        self.effect_pipelines.next_frame();
        for shader in data.shaders.iter() {
            self.effect_pipelines.get(device, shader);
        }
        if data.effects.is_empty() {
            self.effect_starts.clear();
            return Vec::new();
        }
        self.effect_table.push([0.0; 4]);
        let now = effects::clock();
        let mut starts = HashMap::with_capacity(data.effects.len());
        let mut slots: HashMap<u64, u16> = HashMap::new();
        let mut layers = 0;
        let expanded = |(quads, runs): (u32, u32)| -> usize {
            let runs = runs as usize;
            let after_quad = data
                .text_runs
                .get(runs)
                .map_or(data.quads.len(), |run| run.after_quad);
            let glyphs = self
                .run_starts
                .get(runs)
                .map_or(0, |start| start.saturating_sub(after_quad));
            quads as usize + glyphs
        };
        let mut plans = Vec::with_capacity(data.effects.len());
        for effect in &data.effects {
            let row = self.effect_table.len() as u32;
            let pipeline = self.effect_pipelines.get(device, &effect.shader);
            let layer = effect.layer.and_then(|span| {
                let content = expanded(span.start)..expanded(span.end);
                let bounds = layer_bounds(effect, viewport)?;
                (!content.is_empty()).then_some(LayerPlan {
                    element: effect.element,
                    content,
                    bounds,
                })
            });
            let layer = layer.filter(|_| {
                layers += 1;
                layers <= MAX_LAYERS
            });
            let drawn = pipeline.filter(|_| effect.layer.is_none() || layer.is_some());
            let slot = drawn.as_ref().map(|pipeline| {
                *slots.entry(effect.shader.hash).or_insert_with(|| {
                    self.frame_pipelines.push(pipeline.clone());
                    self.frame_shaders.push(effect.shader.hash);
                    (self.frame_pipelines.len() - 1) as u16
                })
            });
            let start = match &drawn {
                Some(pipeline) => {
                    let key = (effect.element, effect.settings.replay, effect.shader.hash);
                    let start = self.effect_starts.get(&key).copied().unwrap_or(now);
                    starts.insert(key, start);
                    self.timelines.push(Timeline {
                        start,
                        duration: effect.settings.duration,
                        reads: pipeline.reads,
                    });
                    start
                }
                None => now,
            };
            let reads_behind = drawn.as_ref().is_some_and(|pipeline| pipeline.reads.behind);
            write_rows(&mut self.effect_table, effect, start);
            let [x, y, width, height] = effect.rect;
            plans.push(EffectPlan {
                pipeline: slot,
                row,
                center: [x + width * 0.5, y + height * 0.5]
                    .map(|v| if v.is_finite() { v } else { 0.0 }),
                target: effect.settings.target,
                overflow: effect.settings.overflow.max(0.0),
                behind: if reads_behind {
                    effect.settings.behind_blur.round().clamp(1.0, 512.0) as u16
                } else {
                    0
                },
                clip_rect: effect.clip_rect,
                clip_mask: effect.clip_mask,
                layer: if drawn.is_some() { layer } else { None },
            });
        }
        self.effect_starts = starts;
        plans
    }

    fn fit_layers(&mut self, device: &wgpu::Device) {
        let layers = &self.prepared.layers;
        let mut spare = std::mem::take(&mut self.layer_targets);
        let need = |bounds: [u32; 4]| (bounds[2].max(1), bounds[3].max(1));
        let mut take = |bounds: [u32; 4], element: Option<u64>| {
            let (width, height) = need(bounds);
            let at = spare.iter().position(|target| {
                target.size.0 >= width
                    && target.size.1 >= height
                    && element.is_none_or(|element| target.element == element)
            })?;
            Some(spare.remove(at))
        };
        let own: Vec<Option<LayerTarget>> = layers
            .iter()
            .map(|layer| take(layer.bounds, Some(layer.element)))
            .collect();
        for (layer, own) in layers.iter().zip(own) {
            let mut target = own
                .or_else(|| take(layer.bounds, None))
                .unwrap_or_else(|| self.make_layer(device, need(layer.bounds)));
            target.element = layer.element;
            self.layer_targets.push(target);
        }
        let kept = 2usize.saturating_sub(self.layer_targets.len());
        self.layer_targets.extend(spare.into_iter().take(kept));
    }

    fn make_layer(&self, device: &wgpu::Device, need: (u32, u32)) -> LayerTarget {
        let size = (need.0.next_multiple_of(64), need.1.next_multiple_of(64));
        let texture = device.create_texture(&wgpu::TextureDescriptor {
            label: Some("gui_layer"),
            size: wgpu::Extent3d {
                width: size.0,
                height: size.1,
                depth_or_array_layers: 1,
            },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: self.format,
            usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::TEXTURE_BINDING,
            view_formats: &[],
            texture_binding_view_dimension: None,
        });
        let view = texture.create_view(&Default::default());
        let bind_group = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("gui_layer_bind_group"),
            layout: &self.layer_layout,
            entries: &[bind::view(0, &view)],
        });
        let (share, capture_binding) = self.backdrop.layer_binding(device, &view);
        LayerTarget {
            element: 0,
            drawn: None,
            size,
            view,
            bind_group,
            capture_binding,
            share,
        }
    }

    fn write_layer_rows(&mut self) {
        for (index, layer) in self.prepared.layers.iter().enumerate() {
            let Some(target) = self.layer_targets.get(index) else {
                continue;
            };
            let row = layer.row as usize + LAYER_ROW;
            if let Some(cell) = self.effect_table.get_mut(row) {
                *cell = [
                    layer.bounds[0] as f32,
                    layer.bounds[1] as f32,
                    target.size.0 as f32,
                    target.size.1 as f32,
                ];
            }
        }
    }

    fn write_viewports(&mut self, queue: &wgpu::Queue, viewport: (u32, u32)) {
        let screen = [viewport.0.max(1) as f32, viewport.1.max(1) as f32];
        let clock = [
            effects::clock(),
            f32::from(u8::from(self.held_still())),
            f32::from(u8::from(self.pointer.is_some())),
            0.0,
        ];
        let pointer = self.pointer.unwrap_or([-1.0e6; 2]);
        let mut viewports = Vec::with_capacity(1 + self.prepared.layers.len());
        viewports.push(GuiViewportUniform {
            size: screen,
            origin: [0.0; 2],
            screen,
            pointer,
            clock,
        });
        for (layer, target) in self.prepared.layers.iter().zip(&self.layer_targets) {
            viewports.push(GuiViewportUniform {
                size: [target.size.0 as f32, target.size.1 as f32],
                origin: [layer.bounds[0] as f32, layer.bounds[1] as f32],
                screen,
                pointer,
                clock,
            });
        }
        for (slot, uniform) in viewports.iter().enumerate() {
            if self.uploaded_viewports.get(slot) != Some(uniform) {
                queue.write_buffer(
                    &self.viewport_buffer,
                    slot as u64 * VIEWPORT_STRIDE,
                    bytemuck::bytes_of(uniform),
                );
            }
        }
        self.uploaded_viewports = viewports;
    }

    fn remember_frame(
        &mut self,
        viewport: (u32, u32),
        data: &GuiRenderData,
        previous: Option<((u32, u32), GuiRenderData)>,
    ) {
        let mut retained = previous.map(|(_, data)| data).unwrap_or_default();
        retained.clone_from(data);
        self.prepared_frame = Some((viewport, retained));
    }

    /// Draws the whole interface over what `target` holds.
    pub(super) fn draw(&mut self, encoder: &mut wgpu::CommandEncoder, target: &wgpu::TextureView) {
        let Some(size) = self.viewport() else {
            return;
        };
        self.plan_lists(size);
        self.screen.region = Region::whole(self.screen.next.area);
        self.draw_screen(encoder, target, Begin::Keep, None);
    }

    pub(crate) fn draw_over(
        &mut self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        encoder: &mut wgpu::CommandEncoder,
        target: &wgpu::TextureView,
        texture: &wgpu::Texture,
    ) {
        let Some(size) = self.viewport() else {
            return;
        };
        self.plan_lists(size);
        self.screen.region = Region::whole(self.screen.next.area);
        self.draw_captured(device, queue, encoder, target, texture, Begin::Keep);
    }

    /// Works out what a window showing only the interface must draw again.
    /// Returns whether anything must.
    pub(crate) fn plan_window(&mut self, background: [f32; 4]) -> bool {
        let Some(size) = self.viewport() else {
            return false;
        };
        self.plan_lists(size);
        self.screen.region = match &self.shown {
            Some((shown, behind)) if *behind == background => shown.changes(&self.screen.next),
            _ => Region::whole(self.screen.next.area),
        };
        !self.screen.region.is_empty()
    }

    /// Draws what [`Self::plan_window`] found. `target` must take copies if `keeps` is set.
    pub(crate) fn draw_window(
        &mut self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        encoder: &mut wgpu::CommandEncoder,
        target: &wgpu::Texture,
        background: [f32; 4],
        keeps: bool,
    ) {
        let area = self.screen.next.area;
        let share = self.screen.region.pixels() as f32 / area.pixels().max(1) as f32;
        let view = |texture: &wgpu::Texture| {
            texture.create_view(&wgpu::TextureViewDescriptor {
                label: Some("gui_window_view"),
                format: Some(self.format),
                ..Default::default()
            })
        };
        if !keeps || share > MOST_KEPT {
            self.canvas_current = false;
            self.screen.region = Region::whole(area);
            let view = view(target);
            self.draw_captured(
                device,
                queue,
                encoder,
                &view,
                target,
                Begin::Clear(background),
            );
        } else {
            let fits = self.canvas.as_ref().is_some_and(|canvas| {
                canvas.texture.size() == target.size() && canvas.texture.format() == target.format()
            });
            if !fits {
                let texture = device.create_texture(&wgpu::TextureDescriptor {
                    label: Some("gui_canvas"),
                    size: target.size(),
                    mip_level_count: 1,
                    sample_count: 1,
                    dimension: wgpu::TextureDimension::D2,
                    format: target.format(),
                    usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::COPY_SRC,
                    view_formats: &[self.format],
                    texture_binding_view_dimension: None,
                });
                let view = view(&texture);
                self.canvas = Some(Canvas { texture, view });
                self.canvas_current = false;
            }
            if !self.canvas_current {
                self.screen.region = Region::whole(area);
            }
            let canvas = self.canvas.take().expect("made above");
            self.draw_captured(
                device,
                queue,
                encoder,
                &canvas.view,
                &canvas.texture,
                Begin::over(&self.screen.region, area, background),
            );
            encoder.copy_texture_to_texture(
                canvas.texture.as_image_copy(),
                target.as_image_copy(),
                target.size(),
            );
            self.canvas = Some(canvas);
            self.canvas_current = true;
        }
        self.shown = Some((std::mem::take(&mut self.screen.next), background));
    }

    /// The window lost its picture.
    pub(crate) fn forget_window(&mut self) {
        self.shown = None;
    }

    fn viewport(&self) -> Option<(u32, u32)> {
        let [width, height] = self.uploaded_viewports.first()?.screen;
        Some((width as u32, height as u32))
    }

    fn draw_captured(
        &mut self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        encoder: &mut wgpu::CommandEncoder,
        target: &wgpu::TextureView,
        texture: &wgpu::Texture,
        begin: Begin,
    ) {
        let captures = self.screen.captures > 0;
        let screen = (captures && GuiBackdrop::can_capture(texture)).then_some((queue, texture));
        if screen.is_some() && self.backdrop.fit(device, texture) {
            self.rebind_textures(device);
        }
        self.draw_screen(encoder, target, begin, screen);
    }

    fn draw_screen(
        &mut self,
        encoder: &mut wgpu::CommandEncoder,
        target: &wgpu::TextureView,
        begin: Begin,
        screen: Option<(&wgpu::Queue, &wgpu::Texture)>,
    ) {
        let mut redrawn = Vec::new();
        self.draw_list(
            encoder,
            None,
            target,
            begin,
            screen,
            &mut 0,
            &mut Vec::new(),
            &mut redrawn,
        );
        for layer in redrawn {
            self.layer_targets[layer].drawn =
                Some(std::mem::take(&mut self.layer_plans[layer].next));
        }
    }

    fn plan_lists(&mut self, viewport: (u32, u32)) {
        let generation = self.glyph_atlas.generation();
        if self.atlas_generation != generation {
            self.atlas_generation = generation;
            self.epoch += 1;
        }
        if self.instance_keys.len() != self.prepared.instances.len() {
            self.write_instance_keys();
        }
        let now = self
            .uploaded_viewports
            .first()
            .map_or(0.0, |uniform| uniform.clock[0]);
        self.unfinished = !self.held_still()
            && self.timelines.iter().any(|timeline| {
                effects::since(now, timeline.start) < timeline.duration && timeline.moves_at(now)
            });
        let whole = Area::sized(viewport.0, viewport.1);
        let mut plans = std::mem::take(&mut self.layer_plans);
        plans.resize_with(self.prepared.layers.len(), ListPlan::default);
        for index in (0..plans.len()).rev() {
            let (before, after) = plans.split_at_mut(index + 1);
            let plan = &mut before[index];
            let layer = &self.prepared.layers[index];
            self.plan_list(
                plan,
                &layer.batches,
                Area::of(layer.bounds),
                whole,
                index + 1,
                after,
                now,
            );
            let held = self
                .layer_targets
                .get(index)
                .and_then(|target| target.drawn.as_ref());
            plan.region = match held {
                Some(drawn) if !plan.next.drawing.reads_behind() => drawn.changes(&plan.next),
                _ => Region::whole(plan.next.area),
            };
        }
        let mut screen = std::mem::take(&mut self.screen);
        self.plan_list(
            &mut screen,
            &self.prepared.batches,
            whole,
            whole,
            0,
            &plans,
            now,
        );
        self.screen = screen;
        self.layer_plans = plans;
    }

    /// `inner` holds the plans of the layers from `first` on.
    #[allow(clippy::too_many_arguments)]
    fn plan_list(
        &self,
        plan: &mut ListPlan,
        batches: &[GuiBatch],
        area: Area,
        screen: Area,
        first: usize,
        inner: &[ListPlan],
        now: f32,
    ) {
        plan.starts.clear();
        plan.captures = 0;
        plan.next.area = area;
        plan.next.epoch = self.epoch;
        let drawing = &mut plan.next.drawing;
        drawing.clear();
        for batch in batches {
            plan.starts.push(drawing.items.len());
            plan.captures += usize::from(batch.backdrop > 0);
            let shown = Area::from(batch.scissor).meet(area);
            let layer = usize::from(batch.layer)
                .checked_sub(1 + first)
                .and_then(|layer| inner.get(layer));
            if let Some(layer) = layer {
                plan.captures += layer.captures;
            }
            let effect = usize::from(batch.pipeline).checked_sub(1);
            let reads = effect
                .and_then(|slot| self.frame_pipelines.get(slot))
                .map(|pipeline| pipeline.reads);
            for at in batch.first_instance..batch.first_instance + batch.instance_count {
                let at = at as usize;
                let instance = &self.prepared.instances[at];
                let mut item = self.describe(at, instance, batch, shown, screen);
                item.key = mix(
                    item.key,
                    mix_bytes(
                        0,
                        &[
                            batch.scissor.x,
                            batch.scissor.y,
                            batch.scissor.w,
                            batch.scissor.h,
                        ],
                    ),
                );
                if let Some(reads) = reads {
                    self.describe_effect(&mut item, instance, effect.unwrap_or(0), reads, now);
                    if reads.behind {
                        item.reads = area;
                    }
                }
                if let Some(layer) = layer {
                    item.key = mix(item.key, layer.next.drawing.key());
                    item.live |= layer.next.drawing.live();
                    if layer.next.drawing.reads_behind() {
                        item.reads = area;
                    }
                }
                drawing.push(item);
            }
        }
        if plan.captures >= backdrop::MAX_CAPTURES {
            drawing.read_everything(area);
        }
    }

    fn describe(
        &self,
        at: usize,
        instance: &GuiInstance,
        batch: &GuiBatch,
        shown: Area,
        screen: Area,
    ) -> Item {
        let (low, high) = instance.corners();
        let bounds = Area::around(low, high).meet(shown);
        let mode = instance.shape[0];
        let mut item = Item {
            key: self.instance_keys[at],
            bounds,
            live: mode == MODE_SCENE,
            ..Item::default()
        };
        if batch.backdrop > 0 && batch.pipeline == 0 {
            let [across, down] = backdrop::support(
                (screen.right as u32, screen.bottom as u32),
                f32::from(batch.backdrop),
            );
            item.reads = if instance.upright() {
                bounds.grown(across, down)
            } else {
                screen
            }
            .meet(screen);
        }
        if batch.pipeline > 0
            || bounds.pixels() < LEAST_SPLIT
            || !instance.upright()
            || !self.optimizes()
        {
            return item;
        }
        let clip = instance.slots[2] as usize;
        let clipped = |area: Area| match clip {
            0 => area.meet(bounds),
            row => area.meet(bounds).meet(self.prepared.clips[row].inside()),
        };
        let inside = |inset: f32| inside_rounded(instance.screen_rect, instance.radii, inset);
        let plain = instance.slots[0] == 0.0;
        if mode == MODE_SHAPE {
            let [_, thickness, center, _] = instance.shape;
            let within = if thickness > 0.0 {
                inside((thickness * 0.5 - center).max(0.0))
            } else {
                inside(0.0)
            };
            if instance.color[3] <= 0.0 {
                item.hollow = within;
            } else if plain {
                item.flat = clipped(within);
            }
        } else if mode == MODE_GLYPH {
            if plain && instance.uv_rect == WHITE_UV_RECT && instance.effect[0] == 0.0 {
                item.flat = clipped(inside(0.0));
            }
        } else if mode == MODE_INNER_SHADOW {
            let [blur, spread, x, y] = instance.effect;
            let [left, top, width, height] = instance.screen_rect;
            item.hollow = inside_rounded(
                [left + x, top + y, width, height],
                instance.radii,
                (blur.max(0.5) + spread).max(0.0),
            );
        }
        if item.flat.pixels() < LEAST_SPLIT {
            item.flat = Area::default();
        }
        item.opaque = instance.color[3] >= 1.0;
        item
    }

    fn describe_effect(
        &self,
        item: &mut Item,
        instance: &GuiInstance,
        slot: usize,
        reads: effects::Reads,
        now: f32,
    ) {
        let row = instance.effect_row[0] as usize;
        let rows = &self.effect_table[row..row + EFFECT_ROWS];
        let timeline = Timeline {
            start: rows[3][0],
            duration: rows[3][1],
            reads,
        };
        let moves = !self.held_still() && timeline.moves_at(now);
        item.live |= moves;
        if reads.time && !self.held_still() {
            if reads.rate > 0.0 {
                item.key = mix(item.key, (now * reads.rate).floor() as u64);
            } else {
                item.live = true;
            }
        }
        item.key = mix(item.key, self.frame_shaders[slot]);
        item.key = mix_bytes(item.key, &rows[..LAYER_ROW]);
        item.key = mix(item.key, u64::from(moves));
        if reads.pointer {
            let pointer = self.uploaded_viewports[0].pointer;
            item.key = mix_bytes(item.key, &pointer);
        }
    }

    fn write_instance_keys(&mut self) {
        self.instance_keys.clear();
        let prepared = &self.prepared;
        let paint = |slot: f32| match slot as usize {
            0 => 0,
            row => self.gradient_keys.get(row - 1).copied().unwrap_or(0),
        };
        let mut path = (usize::MAX, 0);
        for instance in &prepared.instances {
            let mut bare = *instance;
            let [fill, stroke, clip, image] = bare.slots;
            bare.slots = [0.0, 0.0, 0.0, image];
            bare.effect_row = [0.0; 4];
            if matches!(bare.shape[0], MODE_PATH | MODE_PATH_FILL) {
                let first = bare.radii[0] as usize;
                if path.0 != first {
                    let last = (first + bare.radii[1] as usize + 1).min(prepared.points.len());
                    path = (first, mix_bytes(0, &prepared.points[first.min(last)..last]));
                }
                bare.radii[0] = 0.0;
                bare.uv_rect[0] -= first as f32;
            } else {
                path.1 = 0;
                path.0 = usize::MAX;
            }
            let mut key = mix_bytes(path.1, &[bare]);
            key = mix(key, paint(fill));
            key = mix(key, paint(stroke).rotate_left(1));
            if clip > 0.0 {
                key = mix_bytes(key, &[prepared.clips[clip as usize]]);
            }
            self.instance_keys.push(key);
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn draw_list(
        &self,
        encoder: &mut wgpu::CommandEncoder,
        list: Option<usize>,
        target: &wgpu::TextureView,
        mut begin: Begin,
        screen: Option<(&wgpu::Queue, &wgpu::Texture)>,
        captures: &mut usize,
        open: &mut Vec<usize>,
        redrawn: &mut Vec<usize>,
    ) {
        let (batches, plan) = match list {
            Some(layer) => (
                &self.prepared.layers[layer].batches[..],
                &self.layer_plans[layer],
            ),
            None => (&self.prepared.batches[..], &self.screen),
        };
        let mut start = 0;
        let mut parts = Vec::new();
        for (index, batch) in batches.iter().enumerate() {
            let takes = batch.backdrop > 0 && *captures < backdrop::MAX_CAPTURES;
            let capture = screen.filter(|_| takes);
            if batch.layer == 0 && capture.is_none() {
                continue;
            }
            *captures += usize::from(takes);
            let item = plan.starts[index];
            plan.next
                .drawing
                .visible(item, plan.next.drawing.items[item].bounds, &mut parts);
            if !parts.iter().any(|part| plan.region.touches(*part)) {
                if batch.layer > 0 {
                    *captures += self.layer_plans[usize::from(batch.layer - 1)].captures;
                }
                continue;
            }
            self.draw_batches(encoder, target, list, start..index, &mut begin);
            start = index;
            if batch.layer > 0 {
                self.draw_layer(
                    encoder,
                    usize::from(batch.layer - 1),
                    screen,
                    captures,
                    open,
                    redrawn,
                );
            }
            if let Some((queue, screen)) = capture {
                let layers: Vec<backdrop::OpenLayer<'_>> = open
                    .iter()
                    .filter_map(|&layer| {
                        Some(backdrop::OpenLayer {
                            binding: &self.layer_targets.get(layer)?.capture_binding,
                            bounds: self.prepared.layers[layer].bounds,
                        })
                    })
                    .collect();
                let region = self.backdrop_region(batch, *captures - 1, screen);
                self.backdrop.capture(
                    queue,
                    encoder,
                    screen,
                    f32::from(batch.backdrop),
                    &layers,
                    region,
                );
            }
        }
        self.draw_batches(encoder, target, list, start..batches.len(), &mut begin);
    }

    fn backdrop_region(
        &self,
        batch: &GuiBatch,
        captures: usize,
        screen: &wgpu::Texture,
    ) -> Option<[u32; 4]> {
        if batch.pipeline != 0 || batch.layer != 0 || captures + 1 >= backdrop::MAX_CAPTURES {
            return None;
        }
        let instance = self.prepared.instances.get(batch.first_instance as usize)?;
        if !instance.upright() {
            return None;
        }
        let [rx, ry, rw, rh] = instance.screen_rect;
        let pad = instance.shape[3].max(0.0);
        let sw = screen.width();
        let sh = screen.height();
        let x0 = ((rx - pad).floor().max(0.0) as u32)
            .max(batch.scissor.x)
            .min(sw);
        let y0 = ((ry - pad).floor().max(0.0) as u32)
            .max(batch.scissor.y)
            .min(sh);
        let x1 = ((rx + rw + pad).ceil().max(0.0) as u32)
            .min(batch.scissor.x.saturating_add(batch.scissor.w))
            .min(sw);
        let y1 = ((ry + rh + pad).ceil().max(0.0) as u32)
            .min(batch.scissor.y.saturating_add(batch.scissor.h))
            .min(sh);
        Some([x0, y0, x1.saturating_sub(x0), y1.saturating_sub(y0)])
    }

    fn draw_layer(
        &self,
        encoder: &mut wgpu::CommandEncoder,
        layer: usize,
        screen: Option<(&wgpu::Queue, &wgpu::Texture)>,
        captures: &mut usize,
        open: &mut Vec<usize>,
        redrawn: &mut Vec<usize>,
    ) {
        let Some(target) = self.layer_targets.get(layer) else {
            return;
        };
        let plan = &self.layer_plans[layer];
        if plan.region.is_empty() {
            *captures += plan.captures;
            return;
        }
        open.push(layer);
        self.draw_list(
            encoder,
            Some(layer),
            &target.view,
            Begin::over(&plan.region, plan.next.area, [0.0; 4]),
            screen,
            captures,
            open,
            redrawn,
        );
        open.pop();
        redrawn.push(layer);
    }

    fn draw_batches(
        &self,
        encoder: &mut wgpu::CommandEncoder,
        target: &wgpu::TextureView,
        list: Option<usize>,
        range: std::ops::Range<usize>,
        begin: &mut Begin,
    ) {
        if range.is_empty() && matches!(begin, Begin::Keep) {
            return;
        }
        let (batches, plan, origin, slot) = match list {
            Some(layer) => {
                let held = &self.prepared.layers[layer];
                (
                    &held.batches,
                    &self.layer_plans[layer],
                    (held.bounds[0], held.bounds[1]),
                    layer + 1,
                )
            }
            None => (&self.prepared.batches, &self.screen, (0, 0), 0),
        };
        let begin = std::mem::replace(begin, Begin::Keep);
        let color = |[r, g, b, a]: [f32; 4]| wgpu::Color {
            r: f64::from(r),
            g: f64::from(g),
            b: f64::from(b),
            a: f64::from(a),
        };
        let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
            label: Some("gui_pass"),
            color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                depth_slice: None,
                view: target,
                resolve_target: None,
                ops: wgpu::Operations {
                    load: match begin {
                        Begin::Clear(with) => wgpu::LoadOp::Clear(color(with)),
                        Begin::Keep | Begin::Erase(_) => wgpu::LoadOp::Load,
                    },
                    store: wgpu::StoreOp::Store,
                },
            })],
            depth_stencil_attachment: None,
            timestamp_writes: crate::render::gpu_scopes::render("gui_pass"),
            ..Default::default()
        });
        pass.set_bind_group(0, &self.texture_bind_group, &[]);
        pass.set_bind_group(
            1,
            &self.viewport_bind_group,
            &[(slot as u64 * VIEWPORT_STRIDE) as u32],
        );
        pass.set_bind_group(2, &self.table_bind_group, &[]);
        pass.set_vertex_buffer(0, Some(self.vertex_buffer.slice(..)));
        pass.set_vertex_buffer(1, Some(self.instance_buffer.slice(..)));
        if let Begin::Erase(with) = begin {
            pass.set_pipeline(&self.erase_pipeline);
            pass.set_blend_constant(color(with));
            for area in &plan.region.areas {
                set_scissor(&mut pass, area.scissor(origin));
                pass.draw(0..3, 0..1);
            }
        }
        let mut brush = Brush {
            gui: self,
            pass,
            origin,
            in_layer: list.is_some(),
            pipeline: None,
            scissor: None,
        };
        let drawing = &plan.next.drawing;
        let mut parts = Vec::new();
        for area in &plan.region.areas {
            for (batch, &start) in batches[range.clone()]
                .iter()
                .zip(&plan.starts[range.clone()])
            {
                let clip = Area::from(batch.scissor).meet(*area);
                if clip.is_empty() {
                    continue;
                }
                let look = Look::Batch(batch.pipeline, batch.layer);
                let mut run = batch.first_instance..batch.first_instance;
                for (offset, item) in drawing.items[start..start + batch.instance_count as usize]
                    .iter()
                    .enumerate()
                {
                    let instance = batch.first_instance + offset as u32;
                    if !item.bounds.touches(clip) {
                        continue;
                    }
                    if item.bounds.pixels() < LEAST_SPLIT {
                        if run.end != instance {
                            brush.draw(look, clip, run);
                            run = instance..instance;
                        }
                        run.end = instance + 1;
                        continue;
                    }
                    brush.draw(look, clip, run);
                    run = instance + 1..instance + 1;
                    drawing.visible(start + offset, item.bounds.meet(clip), &mut parts);
                    for part in &parts {
                        brush.draw(
                            Look::Flat(item.opaque),
                            part.meet(item.flat),
                            instance..instance + 1,
                        );
                    }
                    cut(&mut parts, item.flat);
                    for part in &parts {
                        brush.draw(look, *part, instance..instance + 1);
                    }
                }
                brush.draw(look, clip, run);
            }
        }
    }
}

fn set_scissor(pass: &mut wgpu::RenderPass<'_>, rect: ScissorRect) {
    pass.set_scissor_rect(rect.x, rect.y, rect.w, rect.h);
}

#[derive(Clone, Copy, Eq, PartialEq)]
enum Look {
    Flat(bool),
    /// A batch's pipeline and layer.
    Batch(u16, u16),
}

struct Brush<'a> {
    gui: &'a GuiPipeline,
    pass: wgpu::RenderPass<'a>,
    origin: (u32, u32),
    in_layer: bool,
    pipeline: Option<Look>,
    scissor: Option<Area>,
}

impl Brush<'_> {
    fn draw(&mut self, look: Look, area: Area, instances: std::ops::Range<u32>) {
        if area.is_empty() || instances.is_empty() {
            return;
        }
        if self.pipeline != Some(look) {
            self.pipeline = Some(look);
            self.take_up(look);
        }
        if self.scissor != Some(area) {
            self.scissor = Some(area);
            set_scissor(&mut self.pass, area.scissor(self.origin));
        }
        self.pass.draw(0..6, instances);
    }

    fn take_up(&mut self, look: Look) {
        let gui = self.gui;
        let pipeline = match look {
            Look::Flat(true) => &gui.opaque_pipeline,
            Look::Flat(false) if self.in_layer => &gui.flat_layer_pipeline,
            Look::Flat(false) => &gui.flat_pipeline,
            Look::Batch(slot, layer) => {
                let effect = usize::from(slot)
                    .checked_sub(1)
                    .and_then(|slot| gui.frame_pipelines.get(slot));
                match effect {
                    Some(effect) => {
                        let picture = usize::from(layer)
                            .checked_sub(1)
                            .and_then(|layer| gui.layer_targets.get(layer));
                        self.pass.set_bind_group(
                            3,
                            picture.map_or(&gui.no_layer, |picture| &picture.bind_group),
                            &[],
                        );
                        if self.in_layer {
                            &effect.layer
                        } else {
                            &effect.screen
                        }
                    }
                    None if self.in_layer => &gui.layer_pipeline,
                    None => &gui.pipeline,
                }
            }
        };
        self.pass.set_pipeline(pipeline);
    }
}

const LAYER_ROW: usize = 10;

fn layer_bounds(effect: &GuiEffectDraw, viewport: (u32, u32)) -> Option<[u32; 4]> {
    let reach = effect.settings.overflow.max(0.0);
    let [x, y, w, h] = effect.rect;
    let corners = [
        [x - reach, y - reach],
        [x + w + reach, y - reach],
        [x - reach, y + h + reach],
        [x + w + reach, y + h + reach],
    ];
    let (sin, cos) = effect.rotation_degrees.to_radians().sin_cos();
    let origin = effect.rotation_origin;
    let (mut low, mut high) = ([f32::MAX; 2], [f32::MIN; 2]);
    for [cx, cy] in corners {
        let (dx, dy) = (cx - origin[0], cy - origin[1]);
        let mut point = [
            dx * cos - dy * sin + origin[0],
            dx * sin + dy * cos + origin[1],
        ];
        if let Some(moved) = effect.transform {
            point = moved.apply(point);
        }
        low = [low[0].min(point[0]), low[1].min(point[1])];
        high = [high[0].max(point[0]), high[1].max(point[1])];
    }
    if let Some(clip) = effect.clip_rect {
        low = [low[0].max(clip.x), low[1].max(clip.y)];
        high = [high[0].min(clip.x + clip.w), high[1].min(clip.y + clip.h)];
    }
    let x0 = low[0].floor().max(0.0) as u32;
    let y0 = low[1].floor().max(0.0) as u32;
    let x1 = (high[0].ceil().max(0.0) as u32).min(viewport.0);
    let y1 = (high[1].ceil().max(0.0) as u32).min(viewport.1);
    (x1 > x0 && y1 > y0).then(|| [x0, y0, x1 - x0, y1 - y0])
}

fn write_rows(table: &mut Vec<[f32; 4]>, effect: &GuiEffectDraw, start: f32) {
    let s = &effect.settings;
    let rows: [[f32; 4]; EFFECT_ROWS] = [
        effect.rect,
        effect.radii,
        effect.color,
        [
            start,
            s.duration.max(0.0),
            effect.state as f32,
            s.behind_blur,
        ],
        [s.progress, s.intensity, s.speed, s.scale],
        [s.seed, s.overflow, s.origin[0], s.origin[1]],
        [
            s.direction[0],
            s.direction[1],
            s.target.wire_value() as f32,
            0.0,
        ],
        [s.color[0], s.color[1], s.color[2], 1.0],
        [s.color2[0], s.color2[1], s.color2[2], 1.0],
        [s.color3[0], s.color3[1], s.color3[2], 1.0],
        [0.0; 4],
        [0.0; 4],
    ];
    table.extend(rows.map(|row| row.map(|value| if value.is_finite() { value } else { 0.0 })));
}

fn write_instance_pages(
    queue: &wgpu::Queue,
    buffer: &wgpu::Buffer,
    current: &[u8],
    previous: &[u8],
    force_full: bool,
) {
    const PAGE: usize = 64 * std::mem::size_of::<GuiInstance>();
    let mut ranges: [std::ops::Range<usize>; 8] = std::array::from_fn(|_| 0..0);
    let (mut count, mut start) = (0usize, None);
    if !force_full {
        for (page, bytes) in current.chunks(PAGE).enumerate() {
            let at = page * PAGE;
            let dirty = previous.get(at..at + bytes.len()) != Some(bytes);
            if dirty {
                start.get_or_insert(at);
            }
            if !dirty && let Some(from) = start.take() {
                if count == ranges.len() {
                    queue.write_buffer(buffer, 0, current);
                    return;
                }
                ranges[count] = from..at;
                count += 1;
            }
        }
        if let Some(from) = start {
            if count == ranges.len() {
                queue.write_buffer(buffer, 0, current);
                return;
            }
            ranges[count] = from..current.len();
            count += 1;
        }
    }
    if force_full
        || ranges[..count]
            .iter()
            .map(std::ops::Range::len)
            .sum::<usize>()
            > current.len() * 3 / 4
    {
        queue.write_buffer(buffer, 0, current);
    } else {
        for range in &ranges[..count] {
            queue.write_buffer(buffer, range.start as u64, &current[range.clone()]);
        }
    }
}

fn create_table_buffer<T: Pod>(device: &wgpu::Device, label: &str, rows: usize) -> wgpu::Buffer {
    buffers::storage(
        device,
        label,
        (rows.max(1) * std::mem::size_of::<T>()) as u64,
    )
}

fn create_table_bind_group(
    device: &wgpu::Device,
    layout: &wgpu::BindGroupLayout,
    [paints, clips, points, effects]: [&wgpu::Buffer; 4],
) -> wgpu::BindGroup {
    device.create_bind_group(&wgpu::BindGroupDescriptor {
        label: Some("gui_table_bind_group"),
        layout,
        entries: &[
            bind::buffer(0, paints),
            bind::buffer(1, clips),
            bind::buffer(2, points),
            bind::buffer(3, effects),
        ],
    })
}

fn create_instance_buffer(device: &wgpu::Device, capacity: usize) -> wgpu::Buffer {
    device.create_buffer(&wgpu::BufferDescriptor {
        label: Some("gui_instances"),
        size: (capacity * std::mem::size_of::<GuiInstance>()) as u64,
        usage: wgpu::BufferUsages::VERTEX | wgpu::BufferUsages::COPY_DST,
        mapped_at_creation: false,
    })
}

#[allow(clippy::too_many_arguments)]
fn create_gui_texture_bind_group(
    device: &wgpu::Device,
    layout: &wgpu::BindGroupLayout,
    glyph_atlas: &GlyphAtlas,
    ramps: &GradientRamps,
    scenes: &wgpu::TextureView,
    scene_sampler: &wgpu::Sampler,
    images: &wgpu::TextureView,
    pixel_sampler: &wgpu::Sampler,
    (blurred, behind): (&wgpu::TextureView, &wgpu::TextureView),
) -> wgpu::BindGroup {
    device.create_bind_group(&wgpu::BindGroupDescriptor {
        label: Some("gui_texture_bind_group"),
        layout,
        entries: &[
            bind::view(0, glyph_atlas.view()),
            bind::sampler(1, glyph_atlas.sampler()),
            bind::view(2, ramps.view()),
            bind::sampler(3, ramps.sampler()),
            bind::view(4, scenes),
            bind::sampler(5, scene_sampler),
            bind::view(6, images),
            bind::sampler(7, scene_sampler),
            bind::sampler(8, pixel_sampler),
            bind::view(9, blurred),
            bind::view(10, behind),
        ],
    })
}
