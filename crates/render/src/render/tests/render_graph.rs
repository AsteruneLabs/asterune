use glam::Mat4;

use crate::render::graph::{
    Contract, PassContext, RenderGraphBuilder, RenderPass, Resource, Stage,
};
use crate::render::{
    Geometry, Gfx, GuiRenderData, ParticleBatcher, effects, perspective_reverse_z,
};

struct GreenTonemap;

impl RenderPass for GreenTonemap {
    fn name(&self) -> &str {
        "green tonemap"
    }

    fn record(&mut self, context: &mut PassContext<'_>) {
        context
            .encoder
            .begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("green tonemap"),
                color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                    view: context.output,
                    depth_slice: None,
                    resolve_target: None,
                    ops: wgpu::Operations {
                        load: wgpu::LoadOp::Clear(wgpu::Color::GREEN),
                        store: wgpu::StoreOp::Store,
                    },
                })],
                ..Default::default()
            });
    }
}

#[derive(Default)]
struct AddRed {
    pipeline: Option<(wgpu::RenderPipeline, wgpu::BindGroupLayout)>,
}

impl RenderPass for AddRed {
    fn name(&self) -> &str {
        "add red"
    }

    fn record(&mut self, context: &mut PassContext<'_>) {
        draw_through(
            &mut self.pipeline,
            context,
            "return vec4<f32>(1.0, seen.g, seen.b, 1.0);",
        );
    }
}

pub(super) struct Through {
    pub(super) name: &'static str,
    pub(super) frames: std::sync::Arc<std::sync::atomic::AtomicUsize>,
    pub(super) resets: std::sync::Arc<std::sync::atomic::AtomicUsize>,
    pipeline: Option<(wgpu::RenderPipeline, wgpu::BindGroupLayout)>,
}

impl Through {
    pub(super) fn new(name: &'static str) -> Self {
        Self {
            name,
            frames: Default::default(),
            resets: Default::default(),
            pipeline: None,
        }
    }
}

impl RenderPass for Through {
    fn name(&self) -> &str {
        self.name
    }

    fn record(&mut self, context: &mut PassContext<'_>) {
        self.frames
            .fetch_add(1, std::sync::atomic::Ordering::SeqCst);
        draw_through(&mut self.pipeline, context, "return seen;");
    }

    fn reset_history(&mut self) {
        self.resets
            .fetch_add(1, std::sync::atomic::Ordering::SeqCst);
    }
}

fn draw_through(
    cache: &mut Option<(wgpu::RenderPipeline, wgpu::BindGroupLayout)>,
    context: &mut PassContext<'_>,
    body: &str,
) {
    {
        let device = context.device;
        let (pipeline, layout) = cache.get_or_insert_with(|| {
            let layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
                label: Some("add red"),
                entries: &[wgpu::BindGroupLayoutEntry {
                    binding: 0,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Texture {
                        sample_type: wgpu::TextureSampleType::Float { filterable: false },
                        view_dimension: wgpu::TextureViewDimension::D2,
                        multisampled: false,
                    },
                    count: None,
                }],
            });
            let module = device.create_shader_module(wgpu::ShaderModuleDescriptor {
                label: Some("add red"),
                source: wgpu::ShaderSource::Wgsl(
                    "@group(0) @binding(0) var input: texture_2d<f32>;
                     @vertex fn vs(@builtin(vertex_index) i: u32) -> @builtin(position) vec4<f32> {
                         let uv = vec2<f32>(f32((i << 1u) & 2u), f32(i & 2u));
                         return vec4<f32>(uv * 2.0 - 1.0, 0.0, 1.0);
                     }
                     @fragment fn fs(@builtin(position) at: vec4<f32>) -> @location(0) vec4<f32> {
                         let seen = textureLoad(input, vec2<i32>(at.xy), 0);
                         BODY
                     }"
                    .replace("BODY", body)
                    .into(),
                ),
            });
            let pipeline_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
                label: Some("add red"),
                bind_group_layouts: &[Some(&layout)],
                immediate_size: 0,
            });
            let pipeline = device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
                label: Some("add red"),
                layout: Some(&pipeline_layout),
                vertex: wgpu::VertexState {
                    module: &module,
                    entry_point: Some("vs"),
                    compilation_options: Default::default(),
                    buffers: &[],
                },
                fragment: Some(wgpu::FragmentState {
                    module: &module,
                    entry_point: Some("fs"),
                    compilation_options: Default::default(),
                    targets: &[Some(context.output_format.into())],
                }),
                primitive: Default::default(),
                depth_stencil: None,
                multisample: Default::default(),
                multiview_mask: None,
                cache: None,
            });
            (pipeline, layout)
        });
        let group = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("add red"),
            layout,
            entries: &[wgpu::BindGroupEntry {
                binding: 0,
                resource: wgpu::BindingResource::TextureView(
                    context.input.expect("it modifies the display picture"),
                ),
            }],
        });
        let mut pass = context
            .encoder
            .begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("add red"),
                color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                    view: context.output,
                    depth_slice: None,
                    resolve_target: None,
                    ops: wgpu::Operations {
                        load: wgpu::LoadOp::Clear(wgpu::Color::BLACK),
                        store: wgpu::StoreOp::Store,
                    },
                })],
                ..Default::default()
            });
        pass.set_pipeline(pipeline);
        pass.set_bind_group(0, &group, &[]);
        pass.draw(0..3, 0..1);
    }
}

fn centre_of_frame(graph: RenderGraphBuilder) -> Option<[u8; 3]> {
    let graph = graph.compile().expect("a valid graph");
    let Ok(mut gfx) = Gfx::new_offscreen(16, 16) else {
        eprintln!("skipping the render graph: no compatible GPU adapter");
        return None;
    };
    gfx.set_offscreen_readback(true);
    gfx.set_temporal_accumulation(false);
    gfx.set_render_graph(graph);
    let (vertices, indices) = crate::mesh::cuboid(glam::Vec3::ONE);
    let particles = ParticleBatcher::new(Geometry::new(&gfx, &vertices, &indices));
    let pixels = gfx
        .render(
            std::iter::empty(),
            None,
            &particles,
            &GuiRenderData::default(),
            glam::Vec3::ZERO,
            perspective_reverse_z(1.0, 1.0, 0.1, 100.0) * Mat4::IDENTITY,
            effects::PostProcess::default(),
            None,
        )
        .expect("an offscreen frame")
        .expect("its pixels");
    let centre = &pixels[(8 * 16 + 8) * 4..][..3];
    Some([centre[0], centre[1], centre[2]])
}

struct BlueWorld;

impl RenderPass for BlueWorld {
    fn name(&self) -> &str {
        "blue world"
    }

    fn record(&mut self, context: &mut PassContext<'_>) {
        assert!(context.input.is_none(), "a producer reads nothing");
        context
            .encoder
            .begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("blue world"),
                color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                    view: context.output,
                    depth_slice: None,
                    resolve_target: None,
                    ops: wgpu::Operations {
                        load: wgpu::LoadOp::Clear(wgpu::Color {
                            r: 0.0,
                            g: 0.0,
                            b: 0.6,
                            a: 1.0,
                        }),
                        store: wgpu::StoreOp::Store,
                    },
                })],
                ..Default::default()
            });
    }
}

#[test]
fn custom_passes_respect_tonemap_replacement_order() {
    let mut graph = RenderGraphBuilder::new();
    graph.replace("tonemap", GreenTonemap).unwrap();
    let Some(green) = centre_of_frame(graph) else {
        return;
    };
    assert_eq!(green, [0, 255, 0], "the replacement tonemap drew the frame");

    let mut graph = RenderGraphBuilder::new();
    graph.replace("tonemap", GreenTonemap).unwrap();
    graph
        .add(AddRed::default(), Contract::modifies(Resource::Display))
        .unwrap();
    let Some(yellow) = centre_of_frame(graph) else {
        return;
    };
    assert_eq!(
        yellow,
        [255, 255, 0],
        "the display pass read the tonemap's picture and wrote the frame"
    );

    let mut graph = RenderGraphBuilder::new();
    graph.replace("tonemap", GreenTonemap).unwrap();
    graph
        .add(
            AddRed::default(),
            Contract::modifies(Resource::Display).after("tonemap"),
        )
        .unwrap();
    let Some(yellow) = centre_of_frame(graph) else {
        return;
    };
    assert_eq!(yellow, [255, 255, 0]);
}

#[test]
fn engine_presents_game_rendered_world() {
    let mut graph = RenderGraphBuilder::new();
    graph
        .remove_stage(Stage::Shadows)
        .remove_stage(Stage::World)
        .remove("custom_effects")
        .unwrap();
    #[cfg(feature = "render-post")]
    graph
        .remove("fog_diffusion")
        .unwrap()
        .remove("depth_of_field")
        .unwrap();
    graph
        .add(BlueWorld, Contract::produces(Resource::SceneColor))
        .unwrap();
    let Some([red, green, blue]) = centre_of_frame(graph) else {
        return;
    };
    assert!(
        blue > 100 && blue > red + 60 && blue > green + 60,
        "the built-in lens and tonemap showed the game's picture: {:?}",
        [red, green, blue]
    );
}

#[test]
fn second_eye_reuses_frame_work_with_distinct_view() {
    use std::sync::Arc;
    use std::sync::atomic::{AtomicUsize, Ordering};
    let (width, height) = (48, 32);
    let draw = |eyes: &[f32], graph: RenderGraphBuilder| -> Option<Vec<u8>> {
        let Ok(mut gfx) = Gfx::new_offscreen(width, height) else {
            eprintln!("skipping the second eye: no compatible GPU adapter");
            return None;
        };
        gfx.set_offscreen_readback(true);
        gfx.set_temporal_accumulation(false);
        gfx.set_render_graph(graph.compile().expect("a valid graph"));
        let (vertices, indices) = crate::mesh::cuboid(glam::Vec3::ONE);
        let cube = Geometry::new(&gfx, &vertices, &indices);
        let particles = ParticleBatcher::new(cube.clone());
        let block = crate::render::geometry::mesh::GpuMesh::new(
            &gfx,
            cube,
            None,
            [0.8, 0.3, 0.2, 1.0],
            [1.0; 2],
            false,
            0,
        );
        block.write_model(
            &gfx,
            Mat4::from_translation(glam::Vec3::new(0.0, 0.0, -4.0)),
        );
        let projection = perspective_reverse_z(1.0, width as f32 / height as f32, 0.1, 100.0);
        let mut pixels = None;
        for (index, &x) in eyes.iter().enumerate() {
            gfx.set_secondary_view(index > 0);
            let eye = glam::Vec3::new(x, 0.0, 0.0);
            let view_proj = projection
                * glam::camera::rh::view::look_at_mat4(eye, eye - glam::Vec3::Z, glam::Vec3::Y);
            pixels = gfx
                .render(
                    std::iter::once(&block),
                    None,
                    &particles,
                    &GuiRenderData::default(),
                    eye,
                    view_proj,
                    effects::PostProcess::default(),
                    None,
                )
                .expect("an offscreen frame");
        }
        gfx.set_secondary_view(false);
        pixels
    };
    let per_view = Through::new("per view");
    let per_frame = Through::new("per frame");
    let (per_view_frames, per_frame_frames): (Arc<AtomicUsize>, Arc<AtomicUsize>) =
        (per_view.frames.clone(), per_frame.frames.clone());
    let mut graph = RenderGraphBuilder::new();
    graph
        .add(per_view, Contract::modifies(Resource::Display))
        .unwrap()
        .add(per_frame, Contract::modifies(Resource::Display).per_frame())
        .unwrap();
    let (Some(right), Some(alone)) = (
        draw(&[-0.032, 0.032], graph),
        draw(&[0.032], RenderGraphBuilder::new()),
    ) else {
        return;
    };
    assert_eq!(
        per_view_frames.load(Ordering::SeqCst),
        2,
        "once for each eye"
    );
    assert_eq!(
        per_frame_frames.load(Ordering::SeqCst),
        1,
        "once for the frame"
    );
    let worst = right
        .iter()
        .zip(&alone)
        .map(|(a, b)| a.abs_diff(*b))
        .max()
        .unwrap_or(0);
    assert!(
        worst <= 6,
        "the second eye differs from its view drawn alone by {worst}/255"
    );
}

struct Copy(
    &'static str,
    Option<(wgpu::RenderPipeline, wgpu::BindGroupLayout)>,
);

impl RenderPass for Copy {
    fn name(&self) -> &str {
        self.0
    }

    fn record(&mut self, context: &mut PassContext<'_>) {
        draw_through(&mut self.1, context, "return seen;");
    }
}

#[test]
fn render_graph_allocates_only_live_targets() {
    let mut graph = RenderGraphBuilder::new();
    graph
        .add(
            Copy("first lens", None),
            Contract::modifies(Resource::LensColor),
        )
        .unwrap()
        .add(
            Copy("second lens", None),
            Contract::modifies(Resource::LensColor),
        )
        .unwrap()
        .add(
            Copy("third lens", None),
            Contract::modifies(Resource::LensColor),
        )
        .unwrap()
        .add(
            Copy("first tint", None),
            Contract::modifies(Resource::SceneColor),
        )
        .unwrap()
        .add(
            Copy("second tint", None),
            Contract::modifies(Resource::SceneColor),
        )
        .unwrap();
    let graph = graph.compile().expect("a valid graph");
    let Ok(mut gfx) = Gfx::new_offscreen(16, 16) else {
        eprintln!("skipping the graph's targets: no compatible GPU adapter");
        return;
    };
    gfx.set_offscreen_readback(true);
    gfx.set_temporal_accumulation(false);
    gfx.set_render_graph(graph);
    assert_eq!(
        gfx.graph_targets.borrow().made(),
        (0, 0),
        "nothing before a frame"
    );
    let (vertices, indices) = crate::mesh::cuboid(glam::Vec3::ONE);
    let particles = ParticleBatcher::new(Geometry::new(&gfx, &vertices, &indices));
    gfx.render(
        std::iter::empty(),
        None,
        &particles,
        &GuiRenderData::default(),
        glam::Vec3::ZERO,
        perspective_reverse_z(1.0, 1.0, 0.1, 100.0) * Mat4::IDENTITY,
        effects::PostProcess::default(),
        None,
    )
    .expect("an offscreen frame");
    assert_eq!(gfx.graph_targets.borrow().made(), (2, 1));
    gfx.set_render_graph(
        RenderGraphBuilder::new()
            .compile()
            .expect("the built-in frame"),
    );
    assert_eq!(
        gfx.graph_targets.borrow().made(),
        (0, 0),
        "a new plan lets them go"
    );
}
