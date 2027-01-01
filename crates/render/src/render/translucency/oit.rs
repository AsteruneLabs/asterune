use crate::mesh::Vertex;
use crate::render::depth::{DEPTH_FORMAT, DEPTH_NEARER, DEPTH_NEARER_OR_EQUAL};
use crate::render::frame::draw::sort_back_to_front;
use crate::render::frame::passes::FrameDraws;
use crate::render::geometry::mesh::GpuMesh;
use crate::render::gfx::{Gfx, pipeline_cache};
use crate::render::layout::{self, Shape};
use crate::render::particles::particle_batch::ParticleBatcher;
use crate::render::pipelines::static_vertex_buffers;
use crate::render::post::on_demand::OnDemand;
use crate::render::post::tonemap::HDR_FORMAT;
use crate::render::{bind, effects};
use crate::settings;

const OIT_ACCUMULATED_FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::Rgba16Float;
const OIT_REVEALAGE_FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::R8Unorm;

pub(crate) struct Oit {
    targets: OnDemand<OitTargets>,
    mesh_pipelines: [wgpu::RenderPipeline; 2],
    static_mesh_pipelines: [wgpu::RenderPipeline; 2],
    #[cfg(feature = "particles")]
    particle_pipelines: [wgpu::RenderPipeline; 2],
    composite: wgpu::RenderPipeline,
    composite_layout: wgpu::BindGroupLayout,
}

struct OitTargets {
    accumulated: wgpu::TextureView,
    revealage: wgpu::TextureView,
    composite_group: wgpu::BindGroup,
}

pub(crate) fn oit_targets() -> [Option<wgpu::ColorTargetState>; 2] {
    [
        Some(wgpu::ColorTargetState {
            format: OIT_ACCUMULATED_FORMAT,
            blend: Some(wgpu::BlendState {
                color: wgpu::BlendComponent {
                    src_factor: wgpu::BlendFactor::One,
                    dst_factor: wgpu::BlendFactor::One,
                    operation: wgpu::BlendOperation::Add,
                },
                alpha: wgpu::BlendComponent {
                    src_factor: wgpu::BlendFactor::One,
                    dst_factor: wgpu::BlendFactor::One,
                    operation: wgpu::BlendOperation::Add,
                },
            }),
            write_mask: wgpu::ColorWrites::ALL,
        }),
        Some(wgpu::ColorTargetState {
            format: OIT_REVEALAGE_FORMAT,
            blend: Some(wgpu::BlendState {
                color: wgpu::BlendComponent {
                    src_factor: wgpu::BlendFactor::Zero,
                    dst_factor: wgpu::BlendFactor::OneMinusSrc,
                    operation: wgpu::BlendOperation::Add,
                },
                alpha: wgpu::BlendComponent {
                    src_factor: wgpu::BlendFactor::Zero,
                    dst_factor: wgpu::BlendFactor::OneMinusSrc,
                    operation: wgpu::BlendOperation::Add,
                },
            }),
            write_mask: wgpu::ColorWrites::ALL,
        }),
    ]
}

fn create_oit_pipeline(
    device: &wgpu::Device,
    world_layout: &wgpu::PipelineLayout,
    world_shader: &wgpu::ShaderModule,
    label: &str,
    vertex: &str,
    fragment: &str,
    instanced: bool,
    particles: bool,
) -> wgpu::RenderPipeline {
    let mesh_buffers = [Some(wgpu::VertexBufferLayout {
        array_stride: std::mem::size_of::<Vertex>() as u64,
        step_mode: wgpu::VertexStepMode::Vertex,
        attributes: &Vertex::ATTRIBUTES,
    })];
    let instanced_buffers = static_vertex_buffers();
    device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
        label: Some(label),
        layout: Some(world_layout),
        vertex: wgpu::VertexState {
            module: world_shader,
            entry_point: Some(vertex),
            compilation_options: Default::default(),
            buffers: if instanced {
                &instanced_buffers
            } else {
                &mesh_buffers
            },
        },
        fragment: Some(wgpu::FragmentState {
            module: world_shader,
            entry_point: Some(fragment),
            compilation_options: Default::default(),
            targets: &oit_targets(),
        }),
        primitive: wgpu::PrimitiveState {
            cull_mode: if particles {
                None
            } else {
                Some(wgpu::Face::Back)
            },
            ..Default::default()
        },
        depth_stencil: Some(wgpu::DepthStencilState {
            format: DEPTH_FORMAT,
            depth_write_enabled: Some(false),
            depth_compare: Some(if particles {
                DEPTH_NEARER_OR_EQUAL
            } else {
                DEPTH_NEARER
            }),
            stencil: Default::default(),
            bias: Default::default(),
        }),
        multisample: wgpu::MultisampleState::default(),
        multiview_mask: None,
        cache: pipeline_cache::current().as_ref(),
    })
}

pub(crate) fn create_oit_mesh_pipeline(
    device: &wgpu::Device,
    world_layout: &wgpu::PipelineLayout,
    world_shader: &wgpu::ShaderModule,
) -> wgpu::RenderPipeline {
    create_oit_pipeline(
        device,
        world_layout,
        world_shader,
        "oit_mesh_variant",
        "vs_main",
        "fs_oit",
        false,
        false,
    )
}

impl Oit {
    pub(crate) fn new(
        device: &wgpu::Device,
        world_layout: &wgpu::PipelineLayout,
        world_shader: &wgpu::ShaderModule,
        width: u32,
        height: u32,
    ) -> Self {
        let pipeline =
            |label: &str, vertex: &str, fragment: &str, instanced: bool, particles: bool| {
                create_oit_pipeline(
                    device,
                    world_layout,
                    world_shader,
                    label,
                    vertex,
                    fragment,
                    instanced,
                    particles,
                )
            };
        #[cfg(feature = "particles")]
        let [
            mesh,
            mesh_premultiplied,
            static_mesh,
            static_mesh_premultiplied,
            particles,
            particles_premultiplied,
        ] = pipeline_cache::build_each(
            [
                ("oit_mesh", "vs_main", "fs_oit", false, false),
                (
                    "oit_mesh_premultiplied",
                    "vs_main",
                    "fs_oit_premultiplied",
                    false,
                    false,
                ),
                ("oit_static_mesh", "vs_static", "fs_oit", true, false),
                (
                    "oit_static_mesh_premultiplied",
                    "vs_static",
                    "fs_oit_premultiplied",
                    true,
                    false,
                ),
                ("oit_particles", "vs_static", "fs_oit", true, true),
                (
                    "oit_particles_premultiplied",
                    "vs_static",
                    "fs_oit_premultiplied",
                    true,
                    true,
                ),
            ],
            |(label, vertex, fragment, instanced, particles)| {
                pipeline(label, vertex, fragment, instanced, particles)
            },
        );
        #[cfg(not(feature = "particles"))]
        let [
            mesh,
            mesh_premultiplied,
            static_mesh,
            static_mesh_premultiplied,
        ] = pipeline_cache::build_each(
            [
                ("oit_mesh", "vs_main", "fs_oit", false, false),
                (
                    "oit_mesh_premultiplied",
                    "vs_main",
                    "fs_oit_premultiplied",
                    false,
                    false,
                ),
                ("oit_static_mesh", "vs_static", "fs_oit", true, false),
                (
                    "oit_static_mesh_premultiplied",
                    "vs_static",
                    "fs_oit_premultiplied",
                    true,
                    false,
                ),
            ],
            |(label, vertex, fragment, instanced, particles)| {
                pipeline(label, vertex, fragment, instanced, particles)
            },
        );
        let mesh_pipelines = [mesh, mesh_premultiplied];
        let static_mesh_pipelines = [static_mesh, static_mesh_premultiplied];
        #[cfg(feature = "particles")]
        let particle_pipelines = [particles, particles_premultiplied];
        let shader =
            crate::render::builtin_shaders::module(device, "oit_composite", wgsl!("oit_composite"));
        let texture_entry =
            |binding| layout::texture(binding, wgpu::ShaderStages::FRAGMENT).unfilterable();
        let composite_layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("oit_composite"),
            entries: &[texture_entry(0), texture_entry(1)],
        });
        let layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("oit_composite"),
            bind_group_layouts: &[Some(&composite_layout)],
            immediate_size: 0,
        });
        let composite = device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label: Some("oit_composite"),
            layout: Some(&layout),
            vertex: wgpu::VertexState {
                module: &shader,
                entry_point: Some("vs_main"),
                compilation_options: Default::default(),
                buffers: &[],
            },
            fragment: Some(wgpu::FragmentState {
                module: &shader,
                entry_point: Some("fs_main"),
                compilation_options: Default::default(),
                targets: &[
                    Some(wgpu::ColorTargetState {
                        format: HDR_FORMAT,
                        blend: Some(wgpu::BlendState::ALPHA_BLENDING),
                        write_mask: wgpu::ColorWrites::ALL,
                    }),
                    None,
                ],
            }),
            primitive: Default::default(),
            depth_stencil: Some(wgpu::DepthStencilState {
                format: DEPTH_FORMAT,
                depth_write_enabled: Some(false),
                depth_compare: Some(wgpu::CompareFunction::Always),
                stencil: Default::default(),
                bias: Default::default(),
            }),
            multisample: wgpu::MultisampleState::default(),
            multiview_mask: None,
            cache: pipeline_cache::current().as_ref(),
        });
        Self {
            targets: OnDemand::new(width, height),
            mesh_pipelines,
            static_mesh_pipelines,
            #[cfg(feature = "particles")]
            particle_pipelines,
            composite,
            composite_layout,
        }
    }
}

impl OitTargets {
    fn new(device: &wgpu::Device, layout: &wgpu::BindGroupLayout, width: u32, height: u32) -> Self {
        let make = |label, format| {
            device
                .create_texture(&wgpu::TextureDescriptor {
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
                    usage: wgpu::TextureUsages::RENDER_ATTACHMENT
                        | wgpu::TextureUsages::TEXTURE_BINDING,
                    view_formats: &[],
                    texture_binding_view_dimension: None,
                })
                .create_view(&wgpu::TextureViewDescriptor::default())
        };
        let accumulated = make("oit_accumulated", OIT_ACCUMULATED_FORMAT);
        let revealage = make("oit_revealage", OIT_REVEALAGE_FORMAT);
        let composite_group = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("oit_composite"),
            layout,
            entries: &[bind::view(0, &accumulated), bind::view(1, &revealage)],
        });
        Self {
            accumulated,
            revealage,
            composite_group,
        }
    }
}

impl Oit {
    pub fn resize(&mut self, width: u32, height: u32) {
        self.targets.resize(width, height);
    }

    #[cfg(feature = "particles")]
    fn particle_pipeline(&self, blend: effects::BlendMode) -> &wgpu::RenderPipeline {
        &self.particle_pipelines[usize::from(blend == effects::BlendMode::PremultipliedAlpha)]
    }
}

impl Gfx {
    pub(crate) fn frame_uses_oit(&self) -> bool {
        self.oit.is_some() && settings::current().profile().order_independent_transparency
    }

    pub(crate) fn draw_oit(
        &self,
        encoder: &mut wgpu::CommandEncoder,
        draws: &FrameDraws<'_>,
        particles: &ParticleBatcher,
        camera: glam::Vec3,
        last_world_pass: bool,
        include_transmissive: bool,
    ) {
        let Some(oit) = &self.oit else {
            return;
        };
        let environment = self.active_environment.get();
        let mut blended: Vec<&GpuMesh> = draws
            .transparent
            .iter()
            .chain(draws.transmissive.iter().filter(|_| include_transmissive))
            .copied()
            .collect();
        let ordered = blended.iter().any(|mesh| mesh.blend().is_order_dependent())
            || self.has_oit_particles(particles)
            || self.ribbons.has_oit_draws();
        let targets = ordered.then(|| {
            oit.targets.get_or_make(|width, height| {
                OitTargets::new(&self.device, &oit.composite_layout, width, height)
            })
        });
        if let Some(targets) = targets {
            let frame_key = self.world_variants.frame_key().without_screen_gi();
            let rows = self.material_rows.borrow();
            let mut oit_alpha: Vec<&GpuMesh> = Vec::new();
            let mut oit_premul: Vec<&GpuMesh> = Vec::new();
            let mut oit_variant: Vec<&GpuMesh> = Vec::new();
            for mesh in blended
                .iter()
                .copied()
                .filter(|mesh| mesh.blend().is_order_dependent())
            {
                match mesh.blend() {
                    effects::BlendMode::Alpha => {
                        let has_variant = self
                            .world_variants
                            .resolve_key(frame_key, &mesh.draw_needs(), &rows)
                            .and_then(|k| {
                                self.world_variants
                                    .pipeline_for(k, |p| p.oit_transparent.is_some())
                            })
                            .unwrap_or(false);
                        if has_variant {
                            oit_variant.push(mesh);
                        } else {
                            oit_alpha.push(mesh);
                        }
                    }
                    effects::BlendMode::PremultipliedAlpha => oit_premul.push(mesh),
                    _ => {}
                }
            }
            let mut alpha_inst = self.oit_instances[0].borrow_mut();
            let mut premul_inst = self.oit_instances[1].borrow_mut();
            alpha_inst.prepare_oit(&self.device, &self.queue, &mut oit_alpha, Some(&rows));
            premul_inst.prepare_oit(&self.device, &self.queue, &mut oit_premul, Some(&rows));
            let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("oit_accumulate_pass"),
                color_attachments: &[
                    Some(wgpu::RenderPassColorAttachment {
                        depth_slice: None,
                        view: &targets.accumulated,
                        resolve_target: None,
                        ops: wgpu::Operations {
                            load: wgpu::LoadOp::Clear(wgpu::Color::TRANSPARENT),
                            store: wgpu::StoreOp::Store,
                        },
                    }),
                    Some(wgpu::RenderPassColorAttachment {
                        depth_slice: None,
                        view: &targets.revealage,
                        resolve_target: None,
                        ops: wgpu::Operations {
                            load: wgpu::LoadOp::Clear(wgpu::Color::WHITE),
                            store: wgpu::StoreOp::Store,
                        },
                    }),
                ],
                depth_stencil_attachment: Some(self.scene_depth_read_only_attachment()),
                timestamp_writes: crate::render::gpu_scopes::render("oit_accumulate_pass"),
                ..Default::default()
            });
            self.apply_world_viewport(&mut pass);
            pass.set_bind_group(0, &self.camera_bgs[environment], &[]);
            alpha_inst.draw_instanced_with(&mut pass, &oit.static_mesh_pipelines[0]);
            premul_inst.draw_instanced_with(&mut pass, &oit.static_mesh_pipelines[1]);
            if !oit_alpha.is_empty() {
                pass.set_pipeline(&oit.mesh_pipelines[0]);
                for mesh in &oit_alpha {
                    pass.set_bind_group(1, mesh.bind_group(), &[]);
                    pass.set_vertex_buffer(0, Some(mesh.geometry.vbuf.slice(..)));
                    pass.set_index_buffer(mesh.geometry.ibuf.slice(..), wgpu::IndexFormat::Uint32);
                    pass.draw_indexed(0..mesh.geometry.index_count, 0, 0..1);
                }
            }
            if !oit_premul.is_empty() {
                pass.set_pipeline(&oit.mesh_pipelines[1]);
                for mesh in &oit_premul {
                    pass.set_bind_group(1, mesh.bind_group(), &[]);
                    pass.set_vertex_buffer(0, Some(mesh.geometry.vbuf.slice(..)));
                    pass.set_index_buffer(mesh.geometry.ibuf.slice(..), wgpu::IndexFormat::Uint32);
                    pass.draw_indexed(0..mesh.geometry.index_count, 0, 0..1);
                }
            }
            let mut last_wanted = None;
            let mut bound = None;
            for mesh in &oit_variant {
                let wanted = frame_key.for_draw(mesh.draw_needs().off(&rows));
                if last_wanted != Some(wanted) {
                    last_wanted = Some(wanted);
                    let resolved =
                        self.world_variants
                            .resolve_key(frame_key, &mesh.draw_needs(), &rows);
                    if bound != Some(resolved) {
                        let pipeline = resolved.and_then(|k| {
                            self.world_variants
                                .pipeline_for(k, |p| p.oit_transparent.clone())
                                .flatten()
                        });
                        match &pipeline {
                            Some(p) => pass.set_pipeline(p),
                            None => pass.set_pipeline(&oit.mesh_pipelines[0]),
                        }
                        bound = Some(resolved);
                    }
                }
                pass.set_bind_group(1, mesh.bind_group(), &[]);
                pass.set_vertex_buffer(0, Some(mesh.geometry.vbuf.slice(..)));
                pass.set_index_buffer(mesh.geometry.ibuf.slice(..), wgpu::IndexFormat::Uint32);
                pass.draw_indexed(0..mesh.geometry.index_count, 0, 0..1);
            }
            #[cfg(feature = "particles")]
            self.draw_oit_particles(&mut pass, oit, particles);
            self.ribbons.draw_oit(&mut pass, particles);
        }
        let needs_sort = include_transmissive && !draws.transmissive.is_empty();
        blended.retain(|mesh| !mesh.blend().is_order_dependent());
        #[cfg(feature = "particles")]
        let has_particles = particles.instance_count() > 0
            || self.gpu_particles.as_ref().is_some_and(|gpu| gpu.active());
        #[cfg(not(feature = "particles"))]
        let has_particles = false;
        let has_ribbons = self.ribbons.has_draws();
        if !ordered && blended.is_empty() && !has_particles && !has_ribbons {
            return;
        }
        if needs_sort {
            sort_back_to_front(&mut blended, camera);
        }
        #[cfg(feature = "particles")]
        let writes_depth = particles.has_mesh_draws()
            || self.gpu_particles.as_ref().is_some_and(|gpu| gpu.active());
        #[cfg(not(feature = "particles"))]
        let writes_depth = false;
        let depth_attachment = if writes_depth {
            self.scene_depth_attachment()
        } else {
            self.scene_depth_read_only_attachment()
        };
        let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
            label: Some("oit_composite_pass"),
            color_attachments: &[Some(self.scene_attachment(last_world_pass)), None],
            depth_stencil_attachment: Some(depth_attachment),
            timestamp_writes: crate::render::gpu_scopes::render("oit_composite_pass"),
            ..Default::default()
        });
        self.apply_world_viewport(&mut pass);
        if let Some(targets) = targets {
            pass.set_pipeline(&oit.composite);
            pass.set_bind_group(0, &targets.composite_group, &[]);
            pass.draw(0..3, 0..1);
        }
        pass.set_bind_group(0, &self.camera_bgs[environment], &[]);
        self.draw_transparent_meshes(&mut pass, &blended);
        #[cfg(feature = "particles")]
        {
            self.draw_mesh_particles(&mut pass, particles);
            if let Some(gpu) = &self.gpu_particles {
                gpu.draw_meshes(&mut pass, particles, &self.pipelines.particle_mesh);
            }
            self.draw_particle_batches_where(&mut pass, particles, |blend| {
                !blend.is_order_dependent()
            });
            if let Some(gpu) = &self.gpu_particles {
                gpu.draw(&mut pass, particles, true);
            }
        }
        self.ribbons.draw(&mut pass, particles, true);
    }

    fn has_oit_particles(&self, particles: &ParticleBatcher) -> bool {
        #[cfg(feature = "particles")]
        {
            particles
                .drawable()
                .any(|(.., blend)| blend.is_order_dependent())
                || self
                    .gpu_particles
                    .as_ref()
                    .is_some_and(|gpu| gpu.has_oit_draws())
        }
        #[cfg(not(feature = "particles"))]
        {
            let _ = particles;
            false
        }
    }

    #[cfg(feature = "particles")]
    fn draw_oit_particles<'a>(
        &'a self,
        pass: &mut wgpu::RenderPass<'a>,
        oit: &'a Oit,
        particles: &'a ParticleBatcher,
    ) {
        let mut bound: Option<effects::BlendMode> = None;
        for (bind_group, buffer, range, blend) in particles.drawable() {
            if !blend.is_order_dependent() {
                continue;
            }
            if bound != Some(blend) {
                pass.set_pipeline(oit.particle_pipeline(blend));
                bound = Some(blend);
            }
            pass.set_bind_group(1, bind_group, &[]);
            pass.set_vertex_buffer(0, Some(particles.quad.vbuf.slice(..)));
            pass.set_vertex_buffer(1, Some(buffer.slice(..)));
            pass.set_index_buffer(particles.quad.ibuf.slice(..), wgpu::IndexFormat::Uint32);
            pass.draw_indexed(0..particles.quad.index_count, 0, range);
        }
        if let Some(gpu) = &self.gpu_particles {
            gpu.draw_oit(pass, particles);
        }
    }
}
