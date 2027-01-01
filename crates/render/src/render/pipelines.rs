use crate::mesh::Vertex;
use crate::render::depth::{DEPTH_FORMAT, DEPTH_NEARER, DEPTH_NEARER_OR_EQUAL};
use crate::render::geometry::bundle::StaticInstance;
use crate::render::gfx::pipeline_cache;
#[cfg(feature = "render-shadows")]
use crate::render::lighting::shadow::SHADOW_FORMAT;
use crate::render::mip_chain::MipContent;
use crate::render::multisample::{sample_count, world_sample_count};
use crate::render::post::screen_space::SCREEN_SURFACE_FORMAT;
use crate::render::post::temporal::opaque_color_formats;
use crate::render::post::tonemap::HDR_FORMAT;

pub(super) fn create_world_pipeline(
    device: &wgpu::Device,
    layout: &wgpu::PipelineLayout,
    shader: &wgpu::ShaderModule,
    format: wgpu::TextureFormat,
    transparent: bool,
) -> wgpu::RenderPipeline {
    let samples = if transparent {
        sample_count()
    } else {
        world_sample_count()
    };
    create_world_pipeline_from(
        device,
        layout,
        shader,
        format,
        transparent,
        "fs_main",
        samples,
        !transparent,
    )
}

pub(super) fn create_world_pipeline_after_prepass(
    device: &wgpu::Device,
    layout: &wgpu::PipelineLayout,
    shader: &wgpu::ShaderModule,
    format: wgpu::TextureFormat,
) -> wgpu::RenderPipeline {
    create_world_pipeline_from(
        device,
        layout,
        shader,
        format,
        false,
        "fs_main",
        world_sample_count(),
        false,
    )
}

pub(super) fn create_scene_world_pipeline(
    device: &wgpu::Device,
    layout: &wgpu::PipelineLayout,
    shader: &wgpu::ShaderModule,
    format: wgpu::TextureFormat,
    write_depth: bool,
) -> wgpu::RenderPipeline {
    create_world_pipeline_from(
        device,
        layout,
        shader,
        format,
        false,
        "fs_main",
        sample_count(),
        write_depth,
    )
}

pub(super) fn create_fade_pipeline(
    device: &wgpu::Device,
    layout: &wgpu::PipelineLayout,
    shader: &wgpu::ShaderModule,
    fragment: &str,
    after_prepass: bool,
) -> wgpu::RenderPipeline {
    create_world_pipeline_from(
        device,
        layout,
        shader,
        HDR_FORMAT,
        false,
        fragment,
        world_sample_count(),
        !after_prepass,
    )
}

fn create_world_pipeline_from(
    device: &wgpu::Device,
    layout: &wgpu::PipelineLayout,
    shader: &wgpu::ShaderModule,
    format: wgpu::TextureFormat,
    transparent: bool,
    fragment: &str,
    samples: u32,
    writes_depth: bool,
) -> wgpu::RenderPipeline {
    device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
        label: Some(if transparent {
            "transparent_world_pipeline"
        } else {
            "world_pipeline"
        }),
        layout: Some(layout),
        vertex: wgpu::VertexState {
            module: shader,
            entry_point: Some("vs_main"),
            compilation_options: Default::default(),
            buffers: &[Some(wgpu::VertexBufferLayout {
                array_stride: std::mem::size_of::<Vertex>() as u64,
                step_mode: wgpu::VertexStepMode::Vertex,
                attributes: &Vertex::ATTRIBUTES,
            })],
        },
        fragment: Some(wgpu::FragmentState {
            module: shader,
            entry_point: Some(fragment),
            compilation_options: Default::default(),
            targets: &if transparent {
                vec![
                    Some(wgpu::ColorTargetState {
                        format,
                        blend: Some(wgpu::BlendState::ALPHA_BLENDING),
                        write_mask: wgpu::ColorWrites::ALL,
                    }),
                    None,
                ]
            } else {
                opaque_color_targets(format)
            },
        }),
        primitive: wgpu::PrimitiveState {
            cull_mode: Some(wgpu::Face::Back),
            ..Default::default()
        },
        depth_stencil: Some(wgpu::DepthStencilState {
            format: DEPTH_FORMAT,
            depth_write_enabled: Some(writes_depth),
            depth_compare: Some(if transparent {
                DEPTH_NEARER
            } else {
                DEPTH_NEARER_OR_EQUAL
            }),
            stencil: Default::default(),
            bias: Default::default(),
        }),
        multisample: wgpu::MultisampleState {
            count: samples,
            ..Default::default()
        },
        multiview_mask: None,
        cache: pipeline_cache::current().as_ref(),
    })
}

pub(super) fn opaque_color_targets(
    format: wgpu::TextureFormat,
) -> Vec<Option<wgpu::ColorTargetState>> {
    opaque_color_formats()
        .iter()
        .enumerate()
        .map(|(index, target)| {
            target.map(|target| wgpu::ColorTargetState {
                format: if index == 0 { format } else { target },
                blend: (target != SCREEN_SURFACE_FORMAT).then_some(wgpu::BlendState::REPLACE),
                write_mask: wgpu::ColorWrites::ALL,
            })
        })
        .collect()
}

pub(super) fn create_particle_pipeline(
    device: &wgpu::Device,
    layout: &wgpu::PipelineLayout,
    shader: &wgpu::ShaderModule,
    format: wgpu::TextureFormat,
    blend: wgpu::BlendState,
) -> wgpu::RenderPipeline {
    device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
        label: Some("particle_blend_pipeline"),
        layout: Some(layout),
        vertex: wgpu::VertexState {
            module: shader,
            entry_point: Some("vs_main"),
            compilation_options: Default::default(),
            buffers: &[Some(wgpu::VertexBufferLayout {
                array_stride: std::mem::size_of::<Vertex>() as u64,
                step_mode: wgpu::VertexStepMode::Vertex,
                attributes: &Vertex::ATTRIBUTES,
            })],
        },
        fragment: Some(wgpu::FragmentState {
            module: shader,
            entry_point: Some("fs_main"),
            compilation_options: Default::default(),
            targets: &[
                Some(wgpu::ColorTargetState {
                    format,
                    blend: Some(blend),
                    write_mask: wgpu::ColorWrites::ALL,
                }),
                None,
            ],
        }),
        primitive: wgpu::PrimitiveState {
            cull_mode: None,
            ..Default::default()
        },
        depth_stencil: Some(wgpu::DepthStencilState {
            format: DEPTH_FORMAT,
            depth_write_enabled: Some(false),
            depth_compare: Some(DEPTH_NEARER_OR_EQUAL),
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
}

#[cfg(feature = "particles")]
pub(super) fn create_instanced_particle_pipeline(
    device: &wgpu::Device,
    layout: &wgpu::PipelineLayout,
    shader: &wgpu::ShaderModule,
    format: wgpu::TextureFormat,
    blend: wgpu::BlendState,
) -> wgpu::RenderPipeline {
    instanced_particle_pipeline(device, layout, shader, format, Some(blend), false)
}

#[cfg(feature = "particles")]
pub(super) fn create_mesh_particle_pipeline(
    device: &wgpu::Device,
    layout: &wgpu::PipelineLayout,
    shader: &wgpu::ShaderModule,
    format: wgpu::TextureFormat,
) -> wgpu::RenderPipeline {
    instanced_particle_pipeline(device, layout, shader, format, None, true)
}

#[cfg(feature = "particles")]
fn instanced_particle_pipeline(
    device: &wgpu::Device,
    layout: &wgpu::PipelineLayout,
    shader: &wgpu::ShaderModule,
    format: wgpu::TextureFormat,
    blend: Option<wgpu::BlendState>,
    solid: bool,
) -> wgpu::RenderPipeline {
    device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
        label: Some(if solid {
            "mesh_particle_pipeline"
        } else {
            "instanced_particle_pipeline"
        }),
        layout: Some(layout),
        vertex: wgpu::VertexState {
            module: shader,
            entry_point: Some("vs_static"),
            compilation_options: Default::default(),
            buffers: &static_vertex_buffers(),
        },
        fragment: Some(wgpu::FragmentState {
            module: shader,
            entry_point: Some("fs_main"),
            compilation_options: Default::default(),
            targets: &[
                Some(wgpu::ColorTargetState {
                    format,
                    blend,
                    write_mask: wgpu::ColorWrites::ALL,
                }),
                None,
            ],
        }),
        primitive: wgpu::PrimitiveState {
            cull_mode: solid.then_some(wgpu::Face::Back),
            ..Default::default()
        },
        depth_stencil: Some(wgpu::DepthStencilState {
            format: DEPTH_FORMAT,
            depth_write_enabled: Some(solid),
            depth_compare: Some(DEPTH_NEARER_OR_EQUAL),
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
}

#[cfg(feature = "particles")]
pub(super) fn create_particle_motion_pipeline(
    device: &wgpu::Device,
    layout: &wgpu::PipelineLayout,
    shader: &wgpu::ShaderModule,
) -> wgpu::RenderPipeline {
    device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
        label: Some("particle_motion_pipeline"),
        layout: Some(layout),
        vertex: wgpu::VertexState {
            module: shader,
            entry_point: Some("vs_static"),
            compilation_options: Default::default(),
            buffers: &static_vertex_buffers(),
        },
        fragment: Some(wgpu::FragmentState {
            module: shader,
            entry_point: Some("fs_particle_motion"),
            compilation_options: Default::default(),
            targets: &[Some(wgpu::ColorTargetState {
                format: crate::render::post::temporal::MOTION_FORMAT,
                blend: Some(wgpu::BlendState {
                    color: wgpu::BlendComponent {
                        src_factor: wgpu::BlendFactor::SrcAlpha,
                        dst_factor: wgpu::BlendFactor::OneMinusSrcAlpha,
                        operation: wgpu::BlendOperation::Add,
                    },
                    alpha: wgpu::BlendComponent::REPLACE,
                }),
                write_mask: wgpu::ColorWrites::RED | wgpu::ColorWrites::GREEN,
            })],
        }),
        primitive: wgpu::PrimitiveState {
            cull_mode: None,
            ..Default::default()
        },
        depth_stencil: Some(wgpu::DepthStencilState {
            format: DEPTH_FORMAT,
            depth_write_enabled: Some(false),
            depth_compare: Some(DEPTH_NEARER_OR_EQUAL),
            stencil: Default::default(),
            bias: Default::default(),
        }),
        multisample: wgpu::MultisampleState::default(),
        multiview_mask: None,
        cache: pipeline_cache::current().as_ref(),
    })
}

const STATIC_INSTANCE_ATTRIBUTES: [wgpu::VertexAttribute; 7] = wgpu::vertex_attr_array![3 => Float32x4, 4 => Float32x4, 5 => Float32x4, 6 => Float32x4, 7 => Float32x4, 8 => Float32x4, 9 => Uint32x4];
pub(super) const STATIC_VERTEX_ATTRIBUTES: [wgpu::VertexAttribute; 5] = Vertex::ATTRIBUTES;

pub(super) fn static_vertex_buffers() -> [Option<wgpu::VertexBufferLayout<'static>>; 2] {
    [
        wgpu::VertexBufferLayout {
            array_stride: std::mem::size_of::<Vertex>() as u64,
            step_mode: wgpu::VertexStepMode::Vertex,
            attributes: &STATIC_VERTEX_ATTRIBUTES,
        },
        wgpu::VertexBufferLayout {
            array_stride: std::mem::size_of::<StaticInstance>() as u64,
            step_mode: wgpu::VertexStepMode::Instance,
            attributes: &STATIC_INSTANCE_ATTRIBUTES,
        },
    ]
    .map(Some)
}

const PREVIOUS_MODEL_ATTRIBUTES: [wgpu::VertexAttribute; 4] =
    wgpu::vertex_attr_array![10 => Float32x4, 11 => Float32x4, 12 => Float32x4, 13 => Float32x4];

pub(super) fn moving_vertex_buffers() -> [Option<wgpu::VertexBufferLayout<'static>>; 3] {
    let [vertex, instance] = static_vertex_buffers();
    [
        vertex,
        instance,
        Some(wgpu::VertexBufferLayout {
            array_stride: std::mem::size_of::<[[f32; 4]; 4]>() as u64,
            step_mode: wgpu::VertexStepMode::Instance,
            attributes: &PREVIOUS_MODEL_ATTRIBUTES,
        }),
    ]
}

pub(super) fn create_static_world_pipeline(
    device: &wgpu::Device,
    layout: &wgpu::PipelineLayout,
    shader: &wgpu::ShaderModule,
    format: wgpu::TextureFormat,
) -> wgpu::RenderPipeline {
    create_instanced_world_pipeline(device, layout, shader, format, false, true)
}

pub(super) fn create_moving_world_pipeline(
    device: &wgpu::Device,
    layout: &wgpu::PipelineLayout,
    shader: &wgpu::ShaderModule,
    format: wgpu::TextureFormat,
) -> wgpu::RenderPipeline {
    create_instanced_world_pipeline(device, layout, shader, format, true, true)
}

pub(super) fn create_instanced_world_pipeline_after_prepass(
    device: &wgpu::Device,
    layout: &wgpu::PipelineLayout,
    shader: &wgpu::ShaderModule,
    format: wgpu::TextureFormat,
    moving: bool,
) -> wgpu::RenderPipeline {
    create_instanced_world_pipeline(device, layout, shader, format, moving, false)
}

fn create_instanced_world_pipeline(
    device: &wgpu::Device,
    layout: &wgpu::PipelineLayout,
    shader: &wgpu::ShaderModule,
    format: wgpu::TextureFormat,
    moving: bool,
    writes_depth: bool,
) -> wgpu::RenderPipeline {
    let static_buffers = static_vertex_buffers();
    let moving_buffers = moving_vertex_buffers();
    device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
        label: Some(if moving {
            "moving_instances_world_pipeline"
        } else {
            "static_cluster_world_pipeline"
        }),
        layout: Some(layout),
        vertex: wgpu::VertexState {
            module: shader,
            entry_point: Some(if moving { "vs_moving" } else { "vs_static" }),
            compilation_options: Default::default(),
            buffers: if moving {
                &moving_buffers
            } else {
                &static_buffers
            },
        },
        fragment: Some(wgpu::FragmentState {
            module: shader,
            entry_point: Some("fs_main"),
            compilation_options: Default::default(),
            targets: &opaque_color_targets(format),
        }),
        primitive: wgpu::PrimitiveState {
            cull_mode: Some(wgpu::Face::Back),
            ..Default::default()
        },
        depth_stencil: Some(wgpu::DepthStencilState {
            format: DEPTH_FORMAT,
            depth_write_enabled: Some(writes_depth),
            depth_compare: Some(DEPTH_NEARER_OR_EQUAL),
            stencil: Default::default(),
            bias: Default::default(),
        }),
        multisample: wgpu::MultisampleState {
            count: world_sample_count(),
            ..Default::default()
        },
        multiview_mask: None,
        cache: pipeline_cache::current().as_ref(),
    })
}

pub(super) fn create_prepass_pipeline(
    device: &wgpu::Device,
    layout: &wgpu::PipelineLayout,
    shader: &wgpu::ShaderModule,
    instanced: bool,
    fragment: Option<&str>,
    samples: u32,
) -> wgpu::RenderPipeline {
    let dynamic_buffers = [wgpu::VertexBufferLayout {
        array_stride: std::mem::size_of::<Vertex>() as u64,
        step_mode: wgpu::VertexStepMode::Vertex,
        attributes: &STATIC_VERTEX_ATTRIBUTES,
    }]
    .map(Some);
    let static_buffers = static_vertex_buffers();
    let label = match (instanced, fragment.is_some()) {
        (true, true) => "static_prepass_pipeline",
        (true, false) => "static_prepass_solid_pipeline",
        (false, true) => "prepass_pipeline",
        (false, false) => "prepass_solid_pipeline",
    };
    device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
        label: Some(label),
        layout: Some(layout),
        vertex: wgpu::VertexState {
            module: shader,
            entry_point: Some(if instanced { "vs_static" } else { "vs_main" }),
            compilation_options: Default::default(),
            buffers: if instanced {
                &static_buffers
            } else {
                &dynamic_buffers
            },
        },
        fragment: fragment.map(|entry| wgpu::FragmentState {
            module: shader,
            entry_point: Some(entry),
            compilation_options: Default::default(),
            targets: &[],
        }),
        primitive: wgpu::PrimitiveState {
            cull_mode: Some(wgpu::Face::Back),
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
            count: samples,
            ..Default::default()
        },
        multiview_mask: None,
        cache: pipeline_cache::current().as_ref(),
    })
}

pub(super) fn create_texture(
    device: &wgpu::Device,
    queue: &wgpu::Queue,
    rgba: &[u8],
    size: u32,
) -> wgpu::TextureView {
    let texture = device.create_texture(&wgpu::TextureDescriptor {
        label: Some("mesh_texture"),
        size: wgpu::Extent3d {
            width: size,
            height: size,
            depth_or_array_layers: 1,
        },
        mip_level_count: 1,
        sample_count: 1,
        dimension: wgpu::TextureDimension::D2,
        format: wgpu::TextureFormat::Rgba8UnormSrgb,
        usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
        view_formats: &[],
        texture_binding_view_dimension: None,
    });
    queue.write_texture(
        wgpu::TexelCopyTextureInfo {
            texture: &texture,
            mip_level: 0,
            origin: wgpu::Origin3d::ZERO,
            aspect: wgpu::TextureAspect::All,
        },
        rgba,
        wgpu::TexelCopyBufferLayout {
            offset: 0,
            bytes_per_row: Some(4 * size),
            rows_per_image: Some(size),
        },
        wgpu::Extent3d {
            width: size,
            height: size,
            depth_or_array_layers: 1,
        },
    );
    texture.create_view(&Default::default())
}

pub(crate) fn create_mipped_linear_texture(
    device: &wgpu::Device,
    queue: &wgpu::Queue,
    image: &image::RgbaImage,
    label: &str,
) -> wgpu::TextureView {
    create_mipped_texture(
        device,
        queue,
        image,
        label,
        wgpu::TextureFormat::Rgba8Unorm,
        MipContent::Linear,
    )
}

fn create_mipped_texture(
    device: &wgpu::Device,
    queue: &wgpu::Queue,
    image: &image::RgbaImage,
    label: &str,
    format: wgpu::TextureFormat,
    content: MipContent,
) -> wgpu::TextureView {
    let chain = super::mip_chain::mip_chain(image, content);
    upload_levels(
        device,
        queue,
        std::iter::once(image).chain(&chain),
        chain.len() as u32 + 1,
        label,
        format,
    )
}

pub fn upload_mip_chain(
    device: &wgpu::Device,
    queue: &wgpu::Queue,
    levels: &[impl std::borrow::Borrow<image::RgbaImage>],
    srgb: bool,
    label: &str,
) -> wgpu::TextureView {
    upload_levels(
        device,
        queue,
        levels.iter().map(|level| level.borrow()),
        levels.len() as u32,
        label,
        rgba_format(srgb),
    )
}

pub(super) fn rgba_format(srgb: bool) -> wgpu::TextureFormat {
    if srgb {
        wgpu::TextureFormat::Rgba8UnormSrgb
    } else {
        wgpu::TextureFormat::Rgba8Unorm
    }
}

pub(super) fn mipped_texture(
    device: &wgpu::Device,
    first: &image::RgbaImage,
    mip_level_count: u32,
    label: &str,
    format: wgpu::TextureFormat,
) -> wgpu::Texture {
    device.create_texture(&wgpu::TextureDescriptor {
        label: Some(label),
        size: wgpu::Extent3d {
            width: first.width(),
            height: first.height(),
            depth_or_array_layers: 1,
        },
        mip_level_count,
        sample_count: 1,
        dimension: wgpu::TextureDimension::D2,
        format,
        usage: wgpu::TextureUsages::TEXTURE_BINDING
            | wgpu::TextureUsages::COPY_SRC
            | wgpu::TextureUsages::COPY_DST,
        view_formats: &[],
        texture_binding_view_dimension: None,
    })
}

fn upload_levels<'a>(
    device: &wgpu::Device,
    queue: &wgpu::Queue,
    mut levels: impl Iterator<Item = &'a image::RgbaImage>,
    mip_level_count: u32,
    label: &str,
    format: wgpu::TextureFormat,
) -> wgpu::TextureView {
    let first = levels.next().expect("a chain has its full-size level");
    let texture = mipped_texture(device, first, mip_level_count, label, format);
    for (mip, level) in std::iter::once(first).chain(levels).enumerate() {
        queue.write_texture(
            wgpu::TexelCopyTextureInfo {
                texture: &texture,
                mip_level: mip as u32,
                origin: wgpu::Origin3d::ZERO,
                aspect: wgpu::TextureAspect::All,
            },
            level.as_raw(),
            wgpu::TexelCopyBufferLayout {
                offset: 0,
                bytes_per_row: Some(4 * level.width()),
                rows_per_image: Some(level.height()),
            },
            wgpu::Extent3d {
                width: level.width(),
                height: level.height(),
                depth_or_array_layers: 1,
            },
        );
    }
    texture.create_view(&Default::default())
}

pub(super) const ENVIRONMENT_SIZE: u32 = 256;
pub(super) const ENVIRONMENT_MIP_LEVELS: u32 = 9;
pub(super) const SKYBOX_SIZE: u32 = 512;
pub const SKYBOX_MAX_SIZE: u32 = 2048;

#[cfg(feature = "render-shadows")]
pub(super) fn create_static_sun_shadow_pipeline(
    device: &wgpu::Device,
    layout: &wgpu::PipelineLayout,
    shader: &wgpu::ShaderModule,
    masked: bool,
) -> wgpu::RenderPipeline {
    device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
        label: Some(if masked {
            "static_cluster_sun_shadow_pipeline"
        } else {
            "static_cluster_sun_shadow_solid_pipeline"
        }),
        layout: Some(layout),
        vertex: wgpu::VertexState {
            module: shader,
            entry_point: Some("vs_static"),
            compilation_options: Default::default(),
            buffers: &static_vertex_buffers(),
        },
        fragment: masked.then(|| wgpu::FragmentState {
            module: shader,
            entry_point: Some("fs_mask"),
            compilation_options: Default::default(),
            targets: &[],
        }),
        primitive: wgpu::PrimitiveState {
            cull_mode: None,
            ..Default::default()
        },
        depth_stencil: Some(wgpu::DepthStencilState {
            format: SHADOW_FORMAT,
            depth_write_enabled: Some(true),
            depth_compare: Some(wgpu::CompareFunction::LessEqual),
            stencil: Default::default(),
            bias: wgpu::DepthBiasState {
                constant: 0,
                slope_scale: 0.0,
                clamp: 0.0,
            },
        }),
        multisample: wgpu::MultisampleState::default(),
        multiview_mask: None,
        cache: pipeline_cache::current().as_ref(),
    })
}

#[cfg(feature = "render-shadows")]
pub(super) fn create_static_point_shadow_pipeline(
    device: &wgpu::Device,
    layout: &wgpu::PipelineLayout,
    shader: &wgpu::ShaderModule,
) -> wgpu::RenderPipeline {
    device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
        label: Some("static_cluster_point_shadow_pipeline"),
        layout: Some(layout),
        vertex: wgpu::VertexState {
            module: shader,
            entry_point: Some("vs_static"),
            compilation_options: Default::default(),
            buffers: &static_vertex_buffers(),
        },
        fragment: None,
        primitive: wgpu::PrimitiveState {
            cull_mode: None,
            ..Default::default()
        },
        depth_stencil: Some(wgpu::DepthStencilState {
            format: SHADOW_FORMAT,
            depth_write_enabled: Some(true),
            depth_compare: Some(wgpu::CompareFunction::LessEqual),
            stencil: Default::default(),
            bias: wgpu::DepthBiasState::default(),
        }),
        multisample: wgpu::MultisampleState::default(),
        multiview_mask: None,
        cache: pipeline_cache::current().as_ref(),
    })
}

#[cfg(feature = "render-shadows")]
pub(super) fn create_point_shadow_pipeline(
    device: &wgpu::Device,
    layout: &wgpu::PipelineLayout,
    shader: &wgpu::ShaderModule,
    masked: bool,
) -> wgpu::RenderPipeline {
    device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
        label: Some(if masked {
            "point_shadow_pipeline"
        } else {
            "point_shadow_solid_pipeline"
        }),
        layout: Some(layout),
        vertex: wgpu::VertexState {
            module: shader,
            entry_point: Some("vs_main"),
            compilation_options: Default::default(),
            buffers: &[Some(wgpu::VertexBufferLayout {
                array_stride: std::mem::size_of::<Vertex>() as u64,
                step_mode: wgpu::VertexStepMode::Vertex,
                attributes: &Vertex::ATTRIBUTES,
            })],
        },
        fragment: masked.then(|| wgpu::FragmentState {
            module: shader,
            entry_point: Some("fs_mask"),
            compilation_options: Default::default(),
            targets: &[],
        }),
        primitive: wgpu::PrimitiveState {
            cull_mode: None,
            ..Default::default()
        },
        depth_stencil: Some(wgpu::DepthStencilState {
            format: SHADOW_FORMAT,
            depth_write_enabled: Some(true),
            depth_compare: Some(wgpu::CompareFunction::LessEqual),
            stencil: Default::default(),
            bias: wgpu::DepthBiasState::default(),
        }),
        multisample: wgpu::MultisampleState::default(),
        multiview_mask: None,
        cache: pipeline_cache::current().as_ref(),
    })
}
