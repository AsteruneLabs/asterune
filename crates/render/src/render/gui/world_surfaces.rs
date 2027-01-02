use std::collections::HashMap;

use glam::Mat4;

use crate::render;
use crate::render::depth::{DEPTH_FORMAT, DEPTH_NEARER_OR_EQUAL};
use asterune_runtime::instance::InstanceArena;

use crate::panel_draw::{PANEL_VERTEX, PanelImage, PanelPipeline, PanelPlacement, panel_sampler};
use crate::render::gui::WorldSurfaceLayout;
use crate::render::gui::types::{GuiInteraction, GuiRenderData};
use crate::render::layout::{self, Shape};
use crate::render::post::tonemap::HDR_FORMAT;
use crate::render::{Gfx, bind};

const SHARPNESS: f32 = 2.0;
const MAX_SIDE: f32 = 2048.0;

fn shows_video(data: &GuiRenderData) -> bool {
    data.images
        .iter()
        .any(|content| content.starts_with(crate::render::video_frames::LIVE_SCHEME))
}

fn canvas_raster(canvas: (f32, f32)) -> ((u32, u32), f32) {
    let side = |value: f32| {
        if value.is_finite() {
            value.max(1.0)
        } else {
            1.0
        }
    };
    let canvas = (side(canvas.0), side(canvas.1));
    let scale = (MAX_SIDE / canvas.0.max(canvas.1)).min(SHARPNESS);
    let size = (
        ((canvas.0 * scale).ceil() as u32).clamp(1, MAX_SIDE as u32),
        ((canvas.1 * scale).ceil() as u32).clamp(1, MAX_SIDE as u32),
    );
    (size, scale)
}

pub struct WorldSurface {
    pub id: u64,
    pub data: GuiRenderData,
    pub canvas: (f32, f32),
    pub placement: PanelPlacement,
    pub on_top: bool,
    pub light_influence: f32,
    pub brightness: f32,
}

impl WorldSurface {
    pub fn laid_out(
        arena: &InstanceArena,
        surface: WorldSurfaceLayout,
        interaction: GuiInteraction,
    ) -> Self {
        let across = surface.half_across.normalize_or(glam::Vec3::X);
        let up = -surface.half_down.normalize_or(-glam::Vec3::Y);
        Self {
            id: surface.id,
            data: GuiRenderData::from_screen_and_world_layouts(
                arena,
                &[],
                &surface.layouts,
                interaction,
            ),
            canvas: surface.canvas,
            placement: PanelPlacement {
                position: surface.center + surface.normal * 0.01,
                rotation: glam::Quat::from_mat3(&glam::Mat3::from_cols(across, up, surface.normal)),
                size: glam::Vec2::new(
                    surface.half_across.length() * 2.0,
                    surface.half_down.length() * 2.0,
                ),
                radius: 0.0,
            },
            on_top: surface.on_top,
            light_influence: surface.light_influence,
            brightness: surface.brightness,
        }
    }
}

#[derive(Clone, Copy)]
struct SurfaceDraw {
    id: u64,
    placement: PanelPlacement,
    on_top: bool,
    light_influence: f32,
    brightness: f32,
    /// It shows a playing video: its pixels change by themselves, and
    /// temporal anti-aliasing must not average its frames together.
    live: bool,
}

#[derive(Default)]
pub(crate) struct WorldSurfaces {
    pipeline: Option<PanelPipeline>,
    scene_pipeline: Option<ScenePanelPipeline>,
    images: HashMap<u64, PanelImage>,
    cached_data: HashMap<u64, CachedCanvas>,
    rendered_at: HashMap<u64, asterune_platform::time::Instant>,
    #[expect(
        clippy::type_complexity,
        reason = "keyed by surface and eye; the resources it was made from"
    )]
    scene_bind_groups: std::cell::RefCell<
        HashMap<(u64, usize, usize), (wgpu::TextureView, wgpu::Texture, wgpu::BindGroup)>,
    >,
    draws: Vec<SurfaceDraw>,
    #[cfg(test)]
    rasterizations: usize,
}

#[cfg(not(test))]
const PANEL_INTERVAL: asterune_platform::time::Duration =
    asterune_platform::time::Duration::from_micros(16_667);
#[cfg(test)]
const PANEL_INTERVAL: asterune_platform::time::Duration = asterune_platform::time::Duration::ZERO;

#[derive(PartialEq)]
struct CachedCanvas {
    data: GuiRenderData,
    world_pictures: Vec<Option<(wgpu::Texture, u64)>>,
}

impl CachedCanvas {
    fn for_data(gfx: &Gfx, data: &GuiRenderData) -> Option<Self> {
        (data.images.is_empty() && data.scene_views.iter().all(|view| view.world.is_some())).then(
            || Self {
                data: data.clone(),
                world_pictures: data
                    .scene_views
                    .iter()
                    .map(|view| gfx.world_view_version(view.instance_id))
                    .collect(),
            },
        )
    }
}

const SCENE_SHADER: &str = r#"
struct Panel {
    view_proj: mat4x4<f32>,
    model: mat4x4<f32>,
    shape: vec4<f32>,
    viewport: vec4<f32>,
    // xyz: the face's normal; w: LightInfluence
    look: vec4<f32>,
    // x: Brightness; y: the tonemapper (Tonemapper::shader_index)
    emission: vec4<f32>,
};
@group(1) @binding(0) var<uniform> panel: Panel;
@group(1) @binding(1) var gui: texture_2d<f32>;
@group(1) @binding(2) var gui_sampler: sampler;
@group(1) @binding(3) var t_adapted: texture_2d<f32>;

fn max3(value: vec3<f32>) -> f32 {
    return max(value.r, max(value.g, value.b));
}

/// What to emit so the tonemapped picture shows `shown` (display-linear):
/// a scale found by bisection through the frame's own exposure and curve.
/// White is held a little under the curve's top, where its inverse runs off.
fn emitted_for(shown: vec3<f32>) -> vec3<f32> {
    let wanted = min(max3(shown), 0.92);
    if wanted <= 1e-5 {
        return vec3<f32>(0.0);
    }
    var exposure = max(camera.key_color.a, 1e-6);
    if camera.auto_exposure.x > 0.5 {
        exposure *= exp2(textureLoad(t_adapted, vec2<i32>(0), 0).r);
    }
    let method = u32(panel.emission.y);
    var low = -16.0;
    var high = 16.0;
    for (var step = 0; step < 20; step += 1) {
        let middle = (low + high) * 0.5;
        if max3(tonemap_curve(shown * exp2(middle) * exposure, method)) < wanted {
            low = middle;
        } else {
            high = middle;
        }
    }
    return shown * exp2((low + high) * 0.5);
}

// The quad lies a few millimetres off its face. Its depth is also pulled this
// share of the way towards the eye (which does not move it on screen), so
// the face never wins the depth test against it at a slant or far away.
const DEPTH_PULL: f32 = 1.0005;

@vertex
fn vs_scene(@builtin(vertex_index) index: u32) -> Out {
    var out = panel_vertex(index);
    out.position.z *= DEPTH_PULL;
    return out;
}

@fragment
fn fs(in: Out, @builtin(front_facing) front: bool) -> @location(0) vec4<f32> {
    // The world's textures' level choice (sharper under temporal
    // anti-aliasing), taken before anything is discarded.
    let ddx = texture_gradient(dpdx(in.uv));
    let ddy = texture_gradient(dpdy(in.uv));
    if (!front) {
        discard;
    }
    // The GUI image is premultiplied and sRGB-encoded.
    let sampled = textureSampleGrad(gui, gui_sampler, in.uv, ddx, ddy);
    if (sampled.a <= 0.0) {
        discard;
    }
    let shown = srgb_to_linear(clamp(sampled.rgb / sampled.a, vec3<f32>(0.0), vec3<f32>(1.0)));
    let normal = normalize(panel.look.xyz);
    let sun = normalize(camera.sun_dir.xyz);
    // Lit as a matte surface is in the world shader (sun and sky, unshadowed).
    let lit = shown * (max(dot(normal, sun), 0.0) * camera.key_color.rgb + camera.ambient.rgb);
    let emitted = emitted_for(shown) * panel.emission.x;
    let color = mix(emitted, lit, clamp(panel.look.w, 0.0, 1.0));
    return vec4<f32>(color * sampled.a, sampled.a);
}

// A panel showing a playing video, drawn again into the scene's alpha only:
// over 1 there is "reactive" to temporal anti-aliasing (as a traced
// reflection is), which then follows the picture instead of averaging its
// frames into streaks.
@fragment
fn fs_reactive(in: Out, @builtin(front_facing) front: bool) -> @location(0) vec4<f32> {
    let ddx = texture_gradient(dpdx(in.uv));
    let ddy = texture_gradient(dpdy(in.uv));
    if (!front) {
        discard;
    }
    let coverage = textureSampleGrad(gui, gui_sampler, in.uv, ddx, ddy).a;
    if (coverage <= 0.0) {
        discard;
    }
    return vec4<f32>(0.0, 0.0, 0.0, coverage);
}
"#;

fn scene_shader() -> String {
    let curve = wgsl!("post/tonemap_curve")
        .replace("@group(0) @binding(4)", "@group(1) @binding(4)")
        .replace("@group(0) @binding(5)", "@group(1) @binding(5)");
    format!(
        "{}{curve}{SCENE_SHADER}{PANEL_VERTEX}",
        wgsl!("camera_uniforms")
    )
}

struct ScenePanelPipeline {
    pipeline: wgpu::RenderPipeline,
    reactive: wgpu::RenderPipeline,
    layout: wgpu::BindGroupLayout,
    sampler: wgpu::Sampler,
}

check_on_demand!(|gfx| {
    let samples = crate::render::scene_sample_count();
    PanelPipeline::new(&gfx.device, gfx.frame_format(), samples);
    ScenePanelPipeline::new(&gfx.device, &gfx.camera_bgl, samples);
});

impl ScenePanelPipeline {
    fn new(device: &wgpu::Device, camera_layout: &wgpu::BindGroupLayout, samples: u32) -> Self {
        let shader =
            crate::render::builtin_shaders::module(device, "surface_gui_scene", scene_shader());

        let sampler = |binding| layout::sampler(binding, wgpu::ShaderStages::FRAGMENT);
        let layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("surface_gui_scene"),
            entries: &[
                layout::uniform(0, wgpu::ShaderStages::VERTEX_FRAGMENT),
                layout::texture(1, wgpu::ShaderStages::FRAGMENT),
                sampler(2),
                layout::texture(3, wgpu::ShaderStages::FRAGMENT).unfilterable(),
                layout::texture(4, wgpu::ShaderStages::FRAGMENT).d3(),
                sampler(5),
            ],
        });
        let pipeline_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("surface_gui_scene"),
            bind_group_layouts: &[Some(camera_layout), Some(&layout)],
            immediate_size: 0,
        });
        let make = |label, entry_point, target: wgpu::ColorTargetState| {
            device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
                label: Some(label),
                layout: Some(&pipeline_layout),
                vertex: wgpu::VertexState {
                    module: &shader,
                    entry_point: Some("vs_scene"),
                    compilation_options: Default::default(),
                    buffers: &[],
                },
                fragment: Some(wgpu::FragmentState {
                    module: &shader,
                    entry_point: Some(entry_point),
                    compilation_options: Default::default(),
                    targets: &[Some(target)],
                }),
                primitive: wgpu::PrimitiveState {
                    front_face: wgpu::FrontFace::Cw,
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
                    count: samples,
                    ..Default::default()
                },
                multiview_mask: None,
                cache: None,
            })
        };
        let pipeline = make(
            "surface_gui_scene",
            "fs",
            wgpu::ColorTargetState {
                format: HDR_FORMAT,
                blend: Some(wgpu::BlendState::PREMULTIPLIED_ALPHA_BLENDING),
                write_mask: wgpu::ColorWrites::ALL,
            },
        );
        let add = wgpu::BlendComponent {
            src_factor: wgpu::BlendFactor::One,
            dst_factor: wgpu::BlendFactor::One,
            operation: wgpu::BlendOperation::Add,
        };
        let reactive = make(
            "surface_gui_scene_reactive",
            "fs_reactive",
            wgpu::ColorTargetState {
                format: HDR_FORMAT,
                blend: Some(wgpu::BlendState {
                    color: add,
                    alpha: add,
                }),
                write_mask: wgpu::ColorWrites::ALPHA,
            },
        );
        let sampler = device.create_sampler(&panel_sampler("surface_gui_scene"));
        Self {
            pipeline,
            reactive,
            layout,
            sampler,
        }
    }
}

impl Gfx {
    pub fn prepare_world_surfaces(&mut self, surfaces: Vec<WorldSurface>) -> anyhow::Result<()> {
        let mut state = std::mem::take(&mut self.world_surfaces);
        state.draws.clear();
        if surfaces.is_empty() {
            state.images.clear();
            state.cached_data.clear();
            state.rendered_at.clear();
            state.scene_bind_groups.borrow_mut().clear();
            self.world_surfaces = state;
            return Ok(());
        }
        let format = self.frame_format();
        if state.pipeline.is_none() {
            state.pipeline = Some(PanelPipeline::new(
                &self.device,
                format,
                render::scene_sample_count(),
            ));
        }
        if state.scene_pipeline.is_none() {
            state.scene_pipeline = Some(ScenePanelPipeline::new(
                &self.device,
                &self.camera_bgl,
                render::scene_sample_count(),
            ));
        }
        let saved = (self.gui_target.get(), self.gui_scale());
        let mut kept = HashMap::with_capacity(surfaces.len());
        let mut cached_data = HashMap::new();
        let mut result = Ok(());
        for surface in surfaces.into_iter().rev() {
            let (size, scale) = canvas_raster(surface.canvas);
            let (image, reusable) = match state.images.remove(&surface.id) {
                Some(image) if image.size() == size => (image, true),
                _ => (PanelImage::new(&self.device, format, size), false),
            };
            let now = asterune_platform::time::Instant::now();
            let recent = reusable
                && crate::fixed_timestep().is_none()
                && state
                    .rendered_at
                    .get(&surface.id)
                    .is_some_and(|at| now.duration_since(*at) < PANEL_INTERVAL);
            if recent {
                if let Some(cached) = state.cached_data.remove(&surface.id) {
                    cached_data.insert(surface.id, cached);
                }
                kept.insert(surface.id, image);
                state.draws.push(SurfaceDraw {
                    id: surface.id,
                    placement: surface.placement,
                    on_top: surface.on_top,
                    light_influence: surface.light_influence,
                    brightness: surface.brightness,
                    live: shows_video(&surface.data),
                });
                continue;
            }
            let cached = CachedCanvas::for_data(self, &surface.data);
            let unchanged = reusable
                && cached.is_some()
                && state.cached_data.get(&surface.id) == cached.as_ref();
            if !unchanged {
                state.rendered_at.insert(surface.id, now);
                self.set_gui_target_size(Some(size));
                self.gui_scale = scale;
                if let Err(error) = self.render_gui_panel(&image.texture, &surface.data) {
                    result = Err(error);
                    break;
                }
                #[cfg(test)]
                {
                    state.rasterizations += 1;
                }
            }
            if let Some(cached) = cached {
                cached_data.insert(surface.id, cached);
            }
            kept.insert(surface.id, image);
            state.draws.push(SurfaceDraw {
                id: surface.id,
                placement: surface.placement,
                on_top: surface.on_top,
                light_influence: surface.light_influence,
                brightness: surface.brightness,
                live: shows_video(&surface.data),
            });
        }
        self.set_gui_target_size(saved.0);
        self.gui_scale = saved.1;
        state.draws.sort_by_key(|draw| draw.on_top);
        state.rendered_at.retain(|id, _| kept.contains_key(id));
        state
            .scene_bind_groups
            .borrow_mut()
            .retain(|(id, _, _), _| kept.contains_key(id));
        state.images = kept;
        state.cached_data = cached_data;
        self.world_surfaces = state;
        result
    }

    pub(crate) fn draw_world_surfaces(
        &self,
        encoder: &mut wgpu::CommandEncoder,
        target: &wgpu::TextureView,
        view_projection: Mat4,
    ) {
        let surfaces = &self.world_surfaces;
        let Some(pipeline) = &surfaces.pipeline else {
            return;
        };
        let eye = usize::from(self.secondary_view.get());
        let size = self.frame_size();
        for draw in surfaces.draws.iter().filter(|draw| draw.on_top) {
            if let Some(image) = surfaces.images.get(&draw.id) {
                pipeline.encode(
                    &self.device,
                    &self.queue,
                    encoder,
                    image,
                    target,
                    size,
                    self.scene_depth_view(),
                    eye,
                    view_projection,
                    draw.placement,
                    true,
                    self.world_viewport.get(),
                );
            }
        }
    }

    pub(crate) fn draw_world_surfaces_in_scene(&self, encoder: &mut wgpu::CommandEncoder) {
        let view_projection = Mat4::from_cols_array_2d(&self.frame_camera.get().view_proj);
        let surfaces = &self.world_surfaces;
        let Some(pipeline) = &surfaces.scene_pipeline else {
            return;
        };
        let eye = usize::from(self.secondary_view.get());
        let size = self.frame_size();
        let adapted = self.auto_exposure.adapted_views()[self.auto_exposure.adapted_index()];
        let tables = self.tonemap.tables.entries();
        let tonemapper = self.tonemapper.get().shader_index();
        let mut bind_groups = Vec::new();
        for draw in surfaces.draws.iter().filter(|draw| !draw.on_top) {
            let Some(image) = surfaces.images.get(&draw.id) else {
                continue;
            };
            let placement = draw.placement;
            let uniform = &image.uniforms[eye.min(1)];
            let model = Mat4::from_rotation_translation(placement.rotation, placement.position);
            let normal = placement.rotation * glam::Vec3::Z;
            let mut bytes = [0.0f32; 48];
            bytes[..16].copy_from_slice(&view_projection.to_cols_array());
            bytes[16..32].copy_from_slice(&model.to_cols_array());
            bytes[32..36].copy_from_slice(&[placement.size.x, placement.size.y, 0.0, 1.0]);
            bytes[36..40].copy_from_slice(&[size.0 as f32, size.1 as f32, 0.0, 0.0]);
            bytes[40..44].copy_from_slice(&[normal.x, normal.y, normal.z, draw.light_influence]);
            bytes[44..48].copy_from_slice(&[draw.brightness, tonemapper, 0.0, 0.0]);
            self.queue
                .write_buffer(uniform, 0, bytemuck::cast_slice(&bytes));
            let mut cached = surfaces.scene_bind_groups.borrow_mut();
            let slot = (draw.id, eye, self.auto_exposure.adapted_index());
            let reusable = cached
                .get(&slot)
                .filter(|(exposure, picture, _)| exposure == adapted && *picture == image.texture);
            let bind_group = match reusable {
                Some((_, _, bind_group)) => bind_group.clone(),
                None => {
                    let gui = image.texture.create_view(&wgpu::TextureViewDescriptor {
                        format: Some(image.texture.format().remove_srgb_suffix()),
                        ..Default::default()
                    });
                    let [table, table_sampler] = tables.clone();
                    let bind_group = self.device.create_bind_group(&wgpu::BindGroupDescriptor {
                        label: Some("surface_gui_scene"),
                        layout: &pipeline.layout,
                        entries: &[
                            bind::buffer(0, uniform),
                            bind::view(1, &gui),
                            bind::sampler(2, &pipeline.sampler),
                            bind::view(3, adapted),
                            table,
                            table_sampler,
                        ],
                    });
                    cached.insert(
                        slot,
                        (adapted.clone(), image.texture.clone(), bind_group.clone()),
                    );
                    bind_group
                }
            };
            bind_groups.push((bind_group, draw.live));
        }
        if bind_groups.is_empty() {
            return;
        }
        let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
            label: Some("surface_gui_scene"),
            color_attachments: &[Some(self.scene_attachment(false))],
            depth_stencil_attachment: Some(self.scene_depth_attachment()),
            timestamp_writes: crate::render::gpu_scopes::render("surface_gui_scene"),
            ..Default::default()
        });
        self.apply_world_viewport(&mut pass);
        pass.set_pipeline(&pipeline.pipeline);
        pass.set_bind_group(0, &self.camera_bgs[self.active_environment.get()], &[]);
        for (bind_group, _) in &bind_groups {
            pass.set_bind_group(1, bind_group, &[]);
            pass.draw(0..6, 0..1);
        }
        if bind_groups.iter().any(|(_, live)| *live) {
            pass.set_pipeline(&pipeline.reactive);
            for (bind_group, _) in bind_groups.iter().filter(|(_, live)| *live) {
                pass.set_bind_group(1, bind_group, &[]);
                pass.draw(0..6, 0..1);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn canvas_cache_reuses_pixels_and_invalidates_changes() {
        let Ok(mut gfx) = Gfx::new_offscreen(64, 64) else {
            eprintln!("skipping canvas cache regression: no compatible GPU adapter");
            return;
        };
        let make = |color, canvas| WorldSurface {
            id: 7,
            data: GuiRenderData {
                quads: vec![crate::render::gui::types::GuiQuad::new(
                    [0.0, 0.0, 16.0, 16.0],
                    color,
                )]
                .into(),
                ..Default::default()
            },
            canvas,
            placement: PanelPlacement {
                position: glam::Vec3::ZERO,
                rotation: glam::Quat::IDENTITY,
                size: glam::Vec2::ONE,
                radius: 0.0,
            },
            on_top: false,
            light_influence: 0.0,
            brightness: 1.0,
        };
        gfx.prepare_world_surfaces(vec![make([1.0; 4], (16.0, 16.0))])
            .unwrap();
        assert_eq!(gfx.world_surfaces.rasterizations, 1);
        gfx.prepare_world_surfaces(vec![make([1.0; 4], (16.0, 16.0))])
            .unwrap();
        assert_eq!(
            gfx.world_surfaces.rasterizations, 1,
            "unchanged pixels reused"
        );
        gfx.prepare_world_surfaces(vec![make([0.0; 4], (16.0, 16.0))])
            .unwrap();
        assert_eq!(gfx.world_surfaces.rasterizations, 2, "paint changes redraw");
        gfx.prepare_world_surfaces(vec![make([0.0; 4], (32.0, 16.0))])
            .unwrap();
        assert_eq!(
            gfx.world_surfaces.rasterizations, 3,
            "resized canvas redraws"
        );
        let mut dynamic = make([0.0; 4], (32.0, 16.0));
        dynamic.data.images.push("asterune://editable/test".into());
        assert!(
            CachedCanvas::for_data(&gfx, &dynamic.data).is_none(),
            "mutable and asynchronous images must continue refreshing"
        );
        gfx.prepare_world_surfaces(Vec::new()).unwrap();
        assert!(gfx.world_surfaces.cached_data.is_empty());
        gfx.prepare_world_surfaces(vec![make([0.0; 4], (32.0, 16.0))])
            .unwrap();
        assert_eq!(
            gfx.world_surfaces.rasterizations, 4,
            "reappearing canvas redraws"
        );
    }

    #[test]
    fn scene_shader_validates() {
        let source = scene_shader();
        let module = naga::front::wgsl::parse_str(&source)
            .unwrap_or_else(|error| panic!("{}", error.emit_to_string(&source)));
        naga::valid::Validator::new(
            naga::valid::ValidationFlags::all(),
            naga::valid::Capabilities::all(),
        )
        .validate(&module)
        .unwrap_or_else(|error| panic!("{error:?}"));
    }

    #[test]
    fn large_canvases_fit_texture_without_cropping() {
        let (size, scale) = canvas_raster((16_384.0, 8192.0));
        assert_eq!(size, (2048, 1024));
        assert_eq!(scale, 0.125);
        assert_eq!(canvas_raster((200.0, 100.0)), ((400, 200), 2.0));
    }
}
