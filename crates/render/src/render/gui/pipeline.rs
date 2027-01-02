use std::collections::HashMap;
use std::sync::Arc;

use asterune_text::{FaceSpec, GuiFontFace, TextLayout, TextStyle};
use bytemuck::Pod;
use wgpu::util::DeviceExt;

use crate::render::gfx::pipeline_cache;
use crate::render::glyph::GlyphAtlas;
use crate::render::gui::backdrop::{self, GuiBackdrop};
use crate::render::gui::effects::{self, EFFECT_ROWS, EffectPipeline, EffectPipelines};
use crate::render::gui::expand::{
    EffectPlan, GuiInstanceData, LayerPlan, TextQuadCache, expand_render_data_cached,
    prepare_instances_into, try_patch_text_runs,
};
use crate::render::gui::ramps::GradientRamps;
use crate::render::gui::types::{
    GUI_SHADER_SOURCE, GuiClipEntry, GuiEffectDraw, GuiInstance, GuiPaintEntry, GuiQuad,
    GuiRenderData, GuiVertex, GuiViewportUniform, INITIAL_INSTANCE_CAPACITY, INITIAL_TABLE_ROWS,
};
use crate::render::gui_images::GuiImageSlot;
use crate::render::layout::{self, Shape};
use crate::render::{bind, buffers};
use asterune_text::raster::TextTone;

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
    size: (u32, u32),
    view: wgpu::TextureView,
    bind_group: wgpu::BindGroup,
    capture_binding: wgpu::BindGroup,
    share: wgpu::Buffer,
}

#[derive(Clone, Copy, Debug)]
struct Timeline {
    start: f32,
    duration: f32,
    reads: effects::Reads,
}

pub(super) fn gui_render_pipeline(
    device: &wgpu::Device,
    layout: &wgpu::PipelineLayout,
    module: &wgpu::ShaderModule,
    (vertex, fragment): (&str, &str),
    format: wgpu::TextureFormat,
    blend: wgpu::BlendState,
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
                blend: Some(blend),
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
    #[cfg(any(test, feature = "test-support"))]
    pub(super) preparations: usize,
    #[cfg(any(test, feature = "test-support"))]
    pub(super) conservative_clipping: bool,
    software: bool,
    pub(super) text_tone: TextTone,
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
            wgpu::BlendState::ALPHA_BLENDING,
            "gui_pipeline",
        );
        let layer_pipeline = gui_render_pipeline(
            device,
            &pipeline_layout,
            &shader,
            ("vs_main", "fs_main"),
            format,
            LAYER_BLENDING,
            "gui_layer_pipeline",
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
            text_tone: glyph_atlas.tone(),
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
            #[cfg(any(test, feature = "test-support"))]
            preparations: 0,
            #[cfg(any(test, feature = "test-support"))]
            conservative_clipping: false,
            software: false,
        })
    }

    pub(crate) fn set_scene_atlas(&mut self, device: &wgpu::Device, atlas: &wgpu::TextureView) {
        self.scene_view = atlas.clone();
        self.rebind_textures(device);
    }

    pub(crate) fn set_image_atlas(&mut self, device: &wgpu::Device, atlas: &wgpu::TextureView) {
        self.image_view = atlas.clone();
        self.rebind_textures(device);
    }

    pub(crate) fn set_pointer(&mut self, pointer: Option<[f32; 2]>) {
        self.pointer = pointer;
    }

    pub(crate) fn set_software(&mut self, software: bool) {
        self.software = software;
    }

    fn held_still(&self) -> bool {
        effects::reduced_motion() || self.software
    }

    pub(crate) fn animating(&self) -> bool {
        if self.effect_pipelines.building() {
            return true;
        }
        if self.held_still() {
            return false;
        }
        let now = effects::clock();
        self.timelines.iter().any(|timeline| {
            let running = effects::since(now, timeline.start) < timeline.duration;
            let counting = timeline.duration <= 0.0 || running;
            timeline.reads.time
                || (timeline.reads.elapsed && counting)
                || (timeline.reads.progress && running)
        })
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
        let optimize_clips = {
            #[cfg(any(test, feature = "test-support"))]
            {
                !self.conservative_clipping
            }
            #[cfg(not(any(test, feature = "test-support")))]
            {
                true
            }
        };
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
            self.write_viewports(queue, viewport);
            return Ok(());
        }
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
            {
                #[cfg(any(test, feature = "test-support"))]
                {
                    !self.conservative_clipping
                }
                #[cfg(not(any(test, feature = "test-support")))]
                {
                    true
                }
            },
        );
        self.fit_layers(device);
        self.write_layer_rows();
        for (layer, target) in self.prepared.layers.iter().zip(&self.layer_targets) {
            GuiBackdrop::place_layer(queue, &target.share, layer.bounds, target.size);
        }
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
        let force_full = grew || {
            #[cfg(any(test, feature = "test-support"))]
            {
                self.conservative_clipping
            }
            #[cfg(not(any(test, feature = "test-support")))]
            {
                false
            }
        };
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
                (!content.is_empty()).then_some(LayerPlan { content, bounds })
            });
            let layer = layer.filter(|_| {
                layers += 1;
                layers <= MAX_LAYERS
            });
            let drawn = pipeline.filter(|_| effect.layer.is_none() || layer.is_some());
            let slot = drawn.as_ref().map(|pipeline| {
                *slots.entry(effect.shader.hash).or_insert_with(|| {
                    self.frame_pipelines.push(pipeline.clone());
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
        for (index, layer) in layers.iter().enumerate() {
            let need = (layer.bounds[2].max(1), layer.bounds[3].max(1));
            let fits = self
                .layer_targets
                .get(index)
                .is_some_and(|target| target.size.0 >= need.0 && target.size.1 >= need.1);
            if fits {
                continue;
            }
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
                usage: wgpu::TextureUsages::RENDER_ATTACHMENT
                    | wgpu::TextureUsages::TEXTURE_BINDING,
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
            let target = LayerTarget {
                size,
                view,
                bind_group,
                capture_binding,
                share,
            };
            if index < self.layer_targets.len() {
                self.layer_targets[index] = target;
            } else {
                self.layer_targets.push(target);
            }
        }
        self.layer_targets.truncate(layers.len().max(2));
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
        let (text_gamma, text_tone) = match self.text_tone {
            TextTone::Engine => ([0.0; 4], [0.0; 4]),
            TextTone::System {
                gamma_ratios,
                contrast,
            } => (gamma_ratios, [1.0, contrast, 0.0, 0.0]),
        };
        let mut viewports = Vec::with_capacity(1 + self.prepared.layers.len());
        viewports.push(GuiViewportUniform {
            size: screen,
            origin: [0.0; 2],
            screen,
            pointer,
            clock,
            text_gamma,
            text_tone,
        });
        for (layer, target) in self.prepared.layers.iter().zip(&self.layer_targets) {
            viewports.push(GuiViewportUniform {
                size: [target.size.0 as f32, target.size.1 as f32],
                origin: [layer.bounds[0] as f32, layer.bounds[1] as f32],
                screen,
                pointer,
                clock,
                text_gamma,
                text_tone,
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

    pub(super) fn draw(&self, encoder: &mut wgpu::CommandEncoder, target: &wgpu::TextureView) {
        self.draw_list(encoder, None, target, None, &mut 0, &mut Vec::new());
    }

    pub(crate) fn draw_over(
        &mut self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        encoder: &mut wgpu::CommandEncoder,
        target: &wgpu::TextureView,
        texture: &wgpu::Texture,
    ) {
        let captures = self.prepared.batches.iter().any(|batch| batch.backdrop > 0)
            || self
                .prepared
                .layers
                .iter()
                .any(|layer| layer.batches.iter().any(|batch| batch.backdrop > 0));
        let screen = (captures && GuiBackdrop::can_capture(texture)).then_some((queue, texture));
        if screen.is_some() && self.backdrop.fit(device, texture) {
            self.rebind_textures(device);
        }
        self.draw_list(encoder, None, target, screen, &mut 0, &mut Vec::new());
    }

    fn draw_list(
        &self,
        encoder: &mut wgpu::CommandEncoder,
        list: Option<usize>,
        target: &wgpu::TextureView,
        screen: Option<(&wgpu::Queue, &wgpu::Texture)>,
        captures: &mut usize,
        open: &mut Vec<usize>,
    ) {
        let batches = match list {
            Some(layer) => &self.prepared.layers[layer].batches[..],
            None => &self.prepared.batches[..],
        };
        let mut start = 0;
        for (index, batch) in batches.iter().enumerate() {
            let capture =
                screen.filter(|_| batch.backdrop > 0 && *captures < backdrop::MAX_CAPTURES);
            if batch.layer == 0 && capture.is_none() {
                continue;
            }
            self.draw_batches(encoder, target, list, &batches[start..index]);
            start = index;
            if batch.layer > 0 {
                self.draw_layer(
                    encoder,
                    usize::from(batch.layer - 1),
                    screen,
                    captures,
                    open,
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
                let region = self.backdrop_region(batch, *captures, screen);
                self.backdrop.capture(
                    queue,
                    encoder,
                    screen,
                    f32::from(batch.backdrop),
                    &layers,
                    region,
                );
                *captures += 1;
            }
        }
        self.draw_batches(encoder, target, list, &batches[start..]);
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
        let upright = (instance.rotation[0] - 1.0).abs() < 1e-4
            && instance.rotation[1].abs() < 1e-4
            && instance.transform == GuiInstance::UPRIGHT[0]
            && instance.transform_offset == GuiInstance::UPRIGHT[1];
        if !upright {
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
    ) {
        let Some(target) = self.layer_targets.get(layer) else {
            return;
        };
        drop(encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
            label: Some("gui_layer_clear"),
            color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                depth_slice: None,
                view: &target.view,
                resolve_target: None,
                ops: wgpu::Operations {
                    load: wgpu::LoadOp::Clear(wgpu::Color::TRANSPARENT),
                    store: wgpu::StoreOp::Store,
                },
            })],
            depth_stencil_attachment: None,
            timestamp_writes: crate::render::gpu_scopes::render("gui_layer_clear"),
            ..Default::default()
        }));
        open.push(layer);
        self.draw_list(encoder, Some(layer), &target.view, screen, captures, open);
        open.pop();
    }

    fn draw_batches(
        &self,
        encoder: &mut wgpu::CommandEncoder,
        target: &wgpu::TextureView,
        list: Option<usize>,
        batches: &[GuiBatch],
    ) {
        if batches.is_empty() {
            return;
        }
        let (frame, slot) = match list {
            Some(layer) => {
                let Some(target) = self.layer_targets.get(layer) else {
                    return;
                };
                let bounds = self.prepared.layers[layer].bounds;
                (Some(((bounds[0], bounds[1]), target.size)), layer + 1)
            }
            None => (None, 0),
        };
        let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
            label: Some("gui_pass"),
            color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                depth_slice: None,
                view: target,
                resolve_target: None,
                ops: wgpu::Operations {
                    load: wgpu::LoadOp::Load,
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
        let mut bound = None;
        for batch in batches {
            let scissor = match frame {
                Some((origin, size)) => match layer_scissor(batch.scissor, origin, size) {
                    Some(scissor) => scissor,
                    None => continue,
                },
                None => batch.scissor,
            };
            if bound != Some((batch.pipeline, batch.layer)) {
                let effect = usize::from(batch.pipeline)
                    .checked_sub(1)
                    .and_then(|slot| self.frame_pipelines.get(slot));
                match effect {
                    Some(effect) => {
                        pass.set_pipeline(if frame.is_some() {
                            &effect.layer
                        } else {
                            &effect.screen
                        });
                        let picture = usize::from(batch.layer)
                            .checked_sub(1)
                            .and_then(|layer| self.layer_targets.get(layer));
                        pass.set_bind_group(
                            3,
                            picture.map_or(&self.no_layer, |picture| &picture.bind_group),
                            &[],
                        );
                    }
                    None if frame.is_some() => pass.set_pipeline(&self.layer_pipeline),
                    None => pass.set_pipeline(&self.pipeline),
                }
                bound = Some((batch.pipeline, batch.layer));
            }
            pass.set_scissor_rect(scissor.x, scissor.y, scissor.w, scissor.h);
            pass.draw(
                0..6,
                batch.first_instance..batch.first_instance + batch.instance_count,
            );
        }
    }
}

const LAYER_ROW: usize = 10;

fn layer_scissor(
    scissor: ScissorRect,
    origin: (u32, u32),
    size: (u32, u32),
) -> Option<ScissorRect> {
    let x0 = scissor.x.max(origin.0);
    let y0 = scissor.y.max(origin.1);
    let x1 = (scissor.x + scissor.w).min(origin.0 + size.0);
    let y1 = (scissor.y + scissor.h).min(origin.1 + size.1);
    (x1 > x0 && y1 > y0).then(|| ScissorRect {
        x: x0 - origin.0,
        y: y0 - origin.1,
        w: x1 - x0,
        h: y1 - y0,
    })
}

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
