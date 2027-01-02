use glam::{Mat4, Vec3};

use crate::render::TerrainScene;
use crate::render::depth::{DEPTH_FORMAT, DEPTH_NEARER};
use crate::render::effects::{self, LocalLight};
use crate::render::geometry::bundle::WorldRenderBundle;
use crate::render::geometry::mesh::GpuMesh;
use crate::render::gfx::Gfx;
use crate::render::gfx::assemble::{CameraBindResources, create_camera_bind_groups};
use crate::render::gfx::pipeline_cache;
use crate::render::layout::{self, Shape};
use crate::render::lighting::environment_maps::ENVIRONMENT_FORMAT;
use crate::render::lighting::light_tree::{GpuLocalLight, LightNode, LightTree, MAX_LIGHT_NODES};
use crate::render::lighting::local_lights::pack_local_lights;
use crate::render::lighting::shadow::{
    Casters, LocalShadowKind, LocalShadowPipelines, LocalShadows, SHADOW_FORMAT, shadow_ortho,
};
use crate::render::pipelines::{STATIC_VERTEX_ATTRIBUTES, static_vertex_buffers};
use crate::render::post::temporal::create_temporal_view_buffer;
use crate::render::uniforms::CameraUniforms;
use crate::render::{bind, buffers};

use super::super::LightProbesUniform;

pub(crate) struct BakeKit {
    pub(crate) dynamic: wgpu::RenderPipeline,
    pub(crate) static_world: wgpu::RenderPipeline,
    #[cfg(feature = "render-terrain")]
    pub(crate) terrain: wgpu::RenderPipeline,
    pub(crate) integrate: wgpu::ComputePipeline,
    pub(crate) integrate_layout: wgpu::BindGroupLayout,
}

check_on_demand!(|gfx| drop(BakeKit::new(gfx)));

impl BakeKit {
    pub(crate) fn new(gfx: &Gfx) -> Self {
        let device = &gfx.device;
        let capturer = &gfx.reflection_probes.capturer;
        let world_shader = &capturer.world_shader;
        let world_layout = &capturer.world_layout;
        let target = [Some(wgpu::ColorTargetState {
            format: ENVIRONMENT_FORMAT,
            blend: Some(wgpu::BlendState::REPLACE),
            write_mask: wgpu::ColorWrites::ALL,
        })];
        let depth = || {
            Some(wgpu::DepthStencilState {
                format: DEPTH_FORMAT,
                depth_write_enabled: Some(true),
                depth_compare: Some(DEPTH_NEARER),
                stencil: Default::default(),
                bias: Default::default(),
            })
        };
        let dynamic_buffers = [Some(wgpu::VertexBufferLayout {
            array_stride: std::mem::size_of::<crate::mesh::Vertex>() as u64,
            step_mode: wgpu::VertexStepMode::Vertex,
            attributes: &STATIC_VERTEX_ATTRIBUTES,
        })];
        let static_buffers = static_vertex_buffers();
        let capture = |label: &str,
                       layout: &wgpu::PipelineLayout,
                       vertex: &str,
                       fragment: &str,
                       buffers: &[Option<wgpu::VertexBufferLayout<'_>>]| {
            device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
                label: Some(label),
                layout: Some(layout),
                vertex: wgpu::VertexState {
                    module: world_shader,
                    entry_point: Some(vertex),
                    compilation_options: Default::default(),
                    buffers,
                },
                fragment: Some(wgpu::FragmentState {
                    module: world_shader,
                    entry_point: Some(fragment),
                    compilation_options: Default::default(),
                    targets: &target,
                }),
                primitive: wgpu::PrimitiveState {
                    cull_mode: None,
                    ..Default::default()
                },
                depth_stencil: depth(),
                multisample: Default::default(),
                multiview_mask: None,
                cache: pipeline_cache::current().as_ref(),
            })
        };
        let dynamic = capture(
            "probe_bake_dynamic",
            world_layout,
            "vs_main",
            "fs_probe_bake",
            &dynamic_buffers,
        );
        let static_world = capture(
            "probe_bake_static",
            world_layout,
            "vs_static",
            "fs_probe_bake",
            &static_buffers,
        );
        #[cfg(feature = "render-terrain")]
        let terrain = capture(
            "probe_bake_terrain",
            &gfx.terrain.layout,
            "vs_terrain",
            "fs_terrain_probe_bake",
            &crate::render::terrain::surface::vertex_layouts(),
        );
        let compute = wgpu::ShaderStages::COMPUTE;
        let integrate_layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("probe_integrate_bgl"),
            entries: &[
                layout::texture(0, compute).unfilterable(),
                layout::depth_texture(1, compute),
                layout::storage(2, compute),
                layout::storage_texture(3, compute, super::super::PROBE_ATLAS_FORMAT),
                layout::storage_texture(4, compute, super::super::PROBE_ATLAS_FORMAT),
                layout::storage_mut(5, compute),
                layout::texture(6, compute).cube(),
                layout::sampler(7, compute),
            ],
        });
        let shader = crate::render::builtin_shaders::module(
            device,
            "probe_integrate",
            wgsl!("probe_integrate"),
        );
        let integrate = device.create_compute_pipeline(&wgpu::ComputePipelineDescriptor {
            label: Some("probe_integrate"),
            layout: Some(
                &device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
                    label: Some("probe_integrate_layout"),
                    bind_group_layouts: &[Some(&integrate_layout)],
                    immediate_size: 0,
                }),
            ),
            module: &shader,
            entry_point: Some("integrate"),
            compilation_options: Default::default(),
            cache: pipeline_cache::current().as_ref(),
        });
        Self {
            dynamic,
            static_world,
            #[cfg(feature = "render-terrain")]
            terrain,
            integrate,
            integrate_layout,
        }
    }
}

pub(crate) const CAPTURE_SLOTS: u32 = 8;

pub(crate) struct CaptureAtlas {
    pub(crate) size: u32,
    pub(crate) colour: wgpu::TextureView,
    pub(crate) depth: wgpu::TextureView,
}

impl CaptureAtlas {
    pub(crate) fn new(device: &wgpu::Device, size: u32) -> Self {
        let atlas = |label: &str, format: wgpu::TextureFormat| {
            device
                .create_texture(&wgpu::TextureDescriptor {
                    label: Some(label),
                    size: wgpu::Extent3d {
                        width: size * 6,
                        height: size * CAPTURE_SLOTS,
                        depth_or_array_layers: 1,
                    },
                    mip_level_count: 1,
                    sample_count: 1,
                    dimension: wgpu::TextureDimension::D2,
                    format,
                    usage: wgpu::TextureUsages::RENDER_ATTACHMENT
                        | wgpu::TextureUsages::TEXTURE_BINDING,
                    view_formats: &[],
                    texture_binding_view_dimension: None,
                })
                .create_view(&wgpu::TextureViewDescriptor::default())
        };
        Self {
            size,
            colour: atlas("probe_bake_capture", ENVIRONMENT_FORMAT),
            depth: atlas("probe_bake_capture_depth", DEPTH_FORMAT),
        }
    }
}

pub(crate) const SUN_SHADOW_SIZE: [u32; 2] = [1024, 2048];
const BAKE_SHADOW_RANGE: f32 = 2293.76;

pub(crate) struct BakeContext {
    pub(crate) lights: wgpu::Buffer,
    pub(crate) tree: wgpu::Buffer,
    pub(crate) point_shadows: LocalShadows,
    pub(crate) projected_shadows: LocalShadows,
    pub(crate) sun_shadow: wgpu::Texture,
    pub(crate) probe_uniform: wgpu::Buffer,
    pub(crate) faces: Vec<FaceCamera>,
    pub(crate) template: CameraUniforms,
    pub(crate) bound_generation: u64,
}

pub(crate) struct FaceCamera {
    pub(crate) buffer: wgpu::Buffer,
    pub(crate) temporal: wgpu::Buffer,
    pub(crate) bind_group: wgpu::BindGroup,
}

impl BakeContext {
    pub(crate) fn new(
        gfx: &Gfx,
        lights: &[(LocalLight, f32)],
        center: Vec3,
        radius: f32,
        quality: usize,
        casters: &[&GpuMesh],
        static_world: Option<&WorldRenderBundle>,
        terrain: Option<&TerrainScene>,
    ) -> Self {
        let device = &gfx.device;
        let lights_buffer = buffers::storage(
            device,
            "probe_bake_lights",
            (crate::render::lighting::light_tree::MAX_LOCAL_LIGHTS
                * std::mem::size_of::<GpuLocalLight>()) as u64,
        );
        let tree_buffer = buffers::storage(
            device,
            "probe_bake_light_tree",
            (MAX_LIGHT_NODES * std::mem::size_of::<LightNode>()) as u64,
        );
        let packed = pack_local_lights(lights, center, true);
        if !packed.uniforms.is_empty() {
            gfx.queue
                .write_buffer(&lights_buffer, 0, bytemuck::cast_slice(&packed.uniforms));
            let mut tree = LightTree::default();
            tree.update(&packed.uniforms);
            gfx.queue.write_buffer(&tree_buffer, 0, tree.node_bytes());
        }
        let point_shadows =
            LocalShadows::new(device, LocalShadowKind::Point, &gfx.shadow_camera_bgl);
        let projected_shadows =
            LocalShadows::new(device, LocalShadowKind::Projected, &gfx.shadow_camera_bgl);
        point_shadows.set_casters(
            &gfx.queue,
            packed
                .point_shadow_casters
                .iter()
                .map(|light| (light.position, light.range, light.layers)),
            1,
            packed.point_shadow_casters.iter().map(|light| {
                let views = effects::point_shadow_views(light.position, light.range, light.near);
                (0_u64, views)
            }),
        );
        projected_shadows.set_casters(
            &gfx.queue,
            packed
                .projected_shadow_casters
                .iter()
                .map(|light| (light.position, light.range, light.layers)),
            1,
            packed
                .projected_shadow_casters
                .iter()
                .map(|light| (0_u64, [light.view])),
        );
        let template = gfx.frame_camera.get();
        let sun = Vec3::from_slice(&template.sun_dir[..3]).normalize_or(Vec3::Y);
        let sun_size = SUN_SHADOW_SIZE[quality.min(1)];
        let sun_matrix = shadow_ortho(center, sun, radius, sun_size, 0.0);
        let sun_shadow = device.create_texture(&wgpu::TextureDescriptor {
            label: Some("probe_bake_sun_shadow"),
            size: wgpu::Extent3d {
                width: sun_size,
                height: sun_size,
                depth_or_array_layers: crate::render::constants::SHADOW_CASCADES as u32,
            },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: SHADOW_FORMAT,
            usage: wgpu::TextureUsages::RENDER_ATTACHMENT
                | wgpu::TextureUsages::TEXTURE_BINDING
                | wgpu::TextureUsages::COPY_SRC
                | wgpu::TextureUsages::COPY_DST,
            view_formats: &[],
            texture_binding_view_dimension: None,
        });
        let mut encoder = device.create_command_encoder(&wgpu::CommandEncoderDescriptor {
            label: Some("probe_bake_shadows"),
        });
        gfx.render_bake_sun_shadow(
            &mut encoder,
            &sun_shadow,
            sun_matrix,
            casters,
            static_world,
            terrain,
        );
        let rows = Default::default();
        let casters = Casters::new(casters);
        point_shadows.render(
            gfx,
            &rows,
            &mut encoder,
            &LocalShadowPipelines {
                masked: &gfx.shadow_pipelines.point,
                solid: &gfx.shadow_pipelines.point_solid,
                batched: &gfx.shadow_pipelines.static_point,
                batched_masked: &gfx.shadow_pipelines.static_sun,
                instanced: &gfx.shadow_pipelines.static_point,
                static_model: &gfx.static_model_bg,
            },
            &casters,
            static_world,
            None,
            true,
            None,
        );
        projected_shadows.render(
            gfx,
            &rows,
            &mut encoder,
            &LocalShadowPipelines {
                masked: &gfx.shadow_pipelines.sun,
                solid: &gfx.shadow_pipelines.sun_solid,
                batched: &gfx.shadow_pipelines.static_sun_solid,
                batched_masked: &gfx.shadow_pipelines.static_sun,
                instanced: &gfx.shadow_pipelines.static_sun,
                static_model: &gfx.static_model_bg,
            },
            &casters,
            static_world,
            None,
            true,
            None,
        );
        gfx.queue.submit(std::iter::once(encoder.finish()));

        let mut template = template;
        template.cascade_view_proj = CameraUniforms::single_shadow_map(sun_matrix);
        template.cascade_blend = Default::default();
        template.camera_pos[3] = sun_size as f32;
        template.local_shadow_matrices = packed.shadow_matrices;
        template.local_meta = [packed.uniforms.len() as f32, BAKE_SHADOW_RANGE, 0.0, 0.0];
        template.light_grid_origin = [0.0; 4];
        template.light_grid_size = [0.0; 4];
        template.light_grid_border = [0.0; 4];
        template.submerged_water = [0.0; 4];
        template.projection = [0.0; 4];
        template.viewport = [0.0; 4];
        template.screen_space = [0.0; 4];
        template.weather = [0.0; 4];
        template.effects = [0.0, 1.0, 0.0, 0.0];

        let probe_uniform = buffers::uniform(
            device,
            "probe_bake_light_probes",
            std::mem::size_of::<LightProbesUniform>() as u64,
        );
        let mut context = Self {
            lights: lights_buffer,
            tree: tree_buffer,
            point_shadows,
            projected_shadows,
            sun_shadow,
            probe_uniform,
            faces: Vec::new(),
            template,
            bound_generation: u64::MAX,
        };
        context.bind(gfx);
        context
    }

    pub(crate) fn bind(&mut self, gfx: &Gfx) {
        let mut resources: CameraBindResources = gfx.camera_resources.clone();
        resources.shadow_array_view = self.sun_shadow.create_view(&wgpu::TextureViewDescriptor {
            dimension: Some(wgpu::TextureViewDimension::D2Array),
            ..Default::default()
        });
        resources.point_shadow_cube_array_view = self.point_shadows.sampled_view.clone();
        resources.projected_shadow_array_view = self.projected_shadows.sampled_view.clone();
        resources.probe_uniform = self.probe_uniform.clone();
        resources.probe_cells = gfx.probe_volumes.cells.empty_view.clone();
        let faces = std::mem::take(&mut self.faces);
        self.faces = (0..6 * CAPTURE_SLOTS as usize)
            .map(|face| {
                let (buffer, temporal) = match faces.get(face) {
                    Some(camera) => (camera.buffer.clone(), camera.temporal.clone()),
                    None => (
                        buffers::uniform(
                            &gfx.device,
                            "probe_bake_face",
                            std::mem::size_of::<CameraUniforms>() as u64,
                        ),
                        create_temporal_view_buffer(&gfx.device),
                    ),
                };
                let [bind_group, _] = create_camera_bind_groups(
                    &gfx.device,
                    &gfx.camera_bgl,
                    &buffer,
                    &temporal,
                    &gfx.legacy_light_grid_buf,
                    &self.lights,
                    &self.tree,
                    &resources,
                );
                FaceCamera {
                    buffer,
                    temporal,
                    bind_group,
                }
            })
            .collect();
        self.bound_generation = gfx.world_bind_generation.get();
    }
}

impl Gfx {
    fn render_bake_sun_shadow(
        &self,
        encoder: &mut wgpu::CommandEncoder,
        texture: &wgpu::Texture,
        matrix: Mat4,
        casters: &[&GpuMesh],
        static_world: Option<&WorldRenderBundle>,
        terrain: Option<&TerrainScene>,
    ) {
        let camera = buffers::uniform(&self.device, "probe_bake_sun_camera", 64);
        self.queue
            .write_buffer(&camera, 0, bytemuck::cast_slice(&matrix.to_cols_array_2d()));
        let camera_bg = self.device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("probe_bake_sun_camera"),
            layout: &self.shadow_camera_bgl,
            entries: &[bind::buffer(0, &camera)],
        });
        let first = texture.create_view(&wgpu::TextureViewDescriptor {
            dimension: Some(wgpu::TextureViewDimension::D2),
            base_array_layer: 0,
            array_layer_count: Some(1),
            ..Default::default()
        });
        let volume = crate::render::scene::CascadeVolume::new(matrix);
        {
            let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("probe_bake_sun_shadow"),
                color_attachments: &[],
                depth_stencil_attachment: Some(wgpu::RenderPassDepthStencilAttachment {
                    view: &first,
                    depth_ops: Some(wgpu::Operations {
                        load: wgpu::LoadOp::Clear(1.0),
                        store: wgpu::StoreOp::Store,
                    }),
                    stencil_ops: None,
                }),
                timestamp_writes: crate::render::gpu_scopes::render("probe_bake_sun_shadow"),
                ..Default::default()
            });
            pass.set_pipeline(&self.shadow_pipelines.sun);
            pass.set_bind_group(0, &camera_bg, &[]);
            for mesh in casters {
                let mut bounds = mesh.bounds();
                bounds.radius += 12.0;
                if !volume.intersects(bounds) {
                    continue;
                }
                pass.set_bind_group(1, mesh.bind_group(), &[]);
                pass.set_vertex_buffer(0, Some(mesh.geometry.vbuf.slice(..)));
                pass.set_index_buffer(mesh.geometry.ibuf.slice(..), wgpu::IndexFormat::Uint32);
                pass.draw_indexed(0..mesh.geometry.index_count, 0, 0..1);
            }
            if let Some(bundle) = static_world {
                pass.set_pipeline(&self.shadow_pipelines.static_sun);
                pass.set_bind_group(0, &camera_bg, &[]);
                pass.set_bind_group(1, &self.static_model_bg, &[]);
                bundle.encode_cascade_casters(&mut pass, matrix);
            }
            if let Some(terrain) = terrain {
                self.draw_terrain_shadow_with(&mut pass, terrain, &camera_bg, matrix);
            }
        }
        let size = texture.size();
        for layer in 1..size.depth_or_array_layers {
            encoder.copy_texture_to_texture(
                wgpu::TexelCopyTextureInfo {
                    texture,
                    mip_level: 0,
                    origin: wgpu::Origin3d::ZERO,
                    aspect: wgpu::TextureAspect::All,
                },
                wgpu::TexelCopyTextureInfo {
                    texture,
                    mip_level: 0,
                    origin: wgpu::Origin3d {
                        x: 0,
                        y: 0,
                        z: layer,
                    },
                    aspect: wgpu::TextureAspect::All,
                },
                wgpu::Extent3d {
                    width: size.width,
                    height: size.height,
                    depth_or_array_layers: 1,
                },
            );
        }
    }
}
