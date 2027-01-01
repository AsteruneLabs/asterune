use std::rc::Rc;

use asterune_core_types::terrain::{Palette, TerrainMaterial};
use asterune_runtime::instance::TerrainComponent;
use asterune_terrain::surface::SurfaceVertex;
use glam::{Mat4, Vec3, Vec4};
use wgpu::util::DeviceExt;

use super::chunks::{ChunkInstance, Chunks};
use super::detail;
pub use super::overlays::{TerrainBrushOverlay, TerrainRegionOverlay};
use super::relief::{DEEPEST, RELIEF_REACH, ReliefPass, patch_layouts};
use crate::color;
use crate::render::depth::{DEPTH_FORMAT, DEPTH_NEARER, DEPTH_NEARER_OR_EQUAL};
use crate::render::geometry::mesh::Geometry;
use crate::render::gfx::{Gfx, pipeline_cache};
#[cfg(feature = "render-shadows")]
use crate::render::lighting::shadow::SHADOW_FORMAT;
use crate::render::materials::material_library::{packed_material, want_pictures};
use crate::render::materials::material_variants;
use crate::render::multisample::world_sample_count;
use crate::render::pipelines::opaque_color_targets;
use crate::render::post::tonemap::HDR_FORMAT;
use crate::render::scene::Frustum;
#[cfg(feature = "render-shadows")]
use crate::render::scene::sphere_in_cascade;
#[cfg(feature = "render-shadows")]
use crate::render::shaders::TERRAIN_SHADOW_SHADER_SOURCE;
use crate::render::world_variants::DrawNeeds;
use crate::render::{bind, layout};

const VERTEX_ATTRIBUTES: [wgpu::VertexAttribute; 7] = wgpu::vertex_attr_array![
    0 => Uint16x4,
    1 => Uint32,
    2 => Snorm16x2,
    3 => Snorm16x2,
    4 => Uint8x4,
    5 => Unorm8x4,
    6 => Unorm8x4,
];
const CHUNK_ATTRIBUTES: [wgpu::VertexAttribute; 2] = wgpu::vertex_attr_array![
    7 => Float32x4,
    8 => Float32x2,
];

pub(crate) fn vertex_layouts() -> [Option<wgpu::VertexBufferLayout<'static>>; 2] {
    [
        Some(wgpu::VertexBufferLayout {
            array_stride: size_of::<SurfaceVertex>() as u64,
            step_mode: wgpu::VertexStepMode::Vertex,
            attributes: &VERTEX_ATTRIBUTES,
        }),
        Some(wgpu::VertexBufferLayout {
            array_stride: size_of::<ChunkInstance>() as u64,
            step_mode: wgpu::VertexStepMode::Instance,
            attributes: &CHUNK_ATTRIBUTES,
        }),
    ]
}

/// What each material the ground can be of is drawn as, by its byte: its word
/// for the material table, and its tint (linear) with the gain on top.
/// Must match the head of `TerrainLook` in `shaders/terrain_vertex.wgsl` and
/// `RtTerrain` in `shaders/ray_tracing.wgsl`.
#[repr(C)]
#[derive(Clone, Copy, Debug, PartialEq, bytemuck::Pod, bytemuck::Zeroable)]
pub(crate) struct TerrainMaterials {
    words: [[u32; 4]; 64],
    colors: [[f32; 4]; 256],
}

/// Must match `TerrainLook` in `shaders/terrain_vertex.wgsl`.
#[repr(C)]
#[derive(Clone, Copy, Debug, PartialEq, bytemuck::Pod, bytemuck::Zeroable)]
pub(crate) struct TerrainLookUniform {
    materials: TerrainMaterials,
    depths: [[f32; 4]; 64],
    brush_center: [f32; 4],
    brush_color: [f32; 4],
    brush_shape: [f32; 4],
    brush_extra: [f32; 4],
    region_min: [f32; 4],
    region_max: [f32; 4],
    region_color: [f32; 4],
    params: [f32; 4],
    eye: [f32; 4],
    previous_eye: [f32; 4],
}

const _: () = assert!(std::mem::size_of::<TerrainLookUniform>() == (64 + 256 + 64 + 10) * 16);

impl Default for TerrainLookUniform {
    fn default() -> Self {
        bytemuck::Zeroable::zeroed()
    }
}

pub(crate) struct TerrainPipelines {
    prepass: wgpu::RenderPipeline,
    opaque: wgpu::RenderPipeline,
    opaque_after_prepass: wgpu::RenderPipeline,
    relief_prepass: wgpu::RenderPipeline,
    relief_opaque: wgpu::RenderPipeline,
    relief_opaque_after_prepass: wgpu::RenderPipeline,
    relief: ReliefPass,
    pub(crate) layout: wgpu::PipelineLayout,
    #[cfg_attr(not(feature = "render-gi"), allow(dead_code))]
    pub(crate) look_layout: wgpu::BindGroupLayout,
    #[cfg(feature = "render-shadows")]
    shadow: wgpu::RenderPipeline,
    uniforms: wgpu::Buffer,
    pub(crate) bind_group: wgpu::BindGroup,
}

pub(crate) fn create_terrain_opaque_pipeline(
    device: &wgpu::Device,
    layout: &wgpu::PipelineLayout,
    world_shader: &wgpu::ShaderModule,
    relief: bool,
    after_prepass: bool,
) -> wgpu::RenderPipeline {
    let buffers = if relief {
        patch_layouts()
    } else {
        vertex_layouts()
    };
    device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
        label: Some("terrain_opaque"),
        layout: Some(layout),
        vertex: vertex_state(world_shader, relief, &buffers),
        fragment: Some(wgpu::FragmentState {
            module: world_shader,
            entry_point: Some("fs_terrain"),
            compilation_options: Default::default(),
            targets: &opaque_color_targets(HDR_FORMAT),
        }),
        primitive: wgpu::PrimitiveState {
            cull_mode: Some(wgpu::Face::Back),
            ..Default::default()
        },
        depth_stencil: Some(wgpu::DepthStencilState {
            format: DEPTH_FORMAT,
            depth_write_enabled: Some(!after_prepass),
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

fn vertex_state<'a>(
    module: &'a wgpu::ShaderModule,
    relief: bool,
    buffers: &'a [Option<wgpu::VertexBufferLayout<'a>>],
) -> wgpu::VertexState<'a> {
    wgpu::VertexState {
        module,
        entry_point: Some(if relief {
            "vs_terrain_relief"
        } else {
            "vs_terrain"
        }),
        compilation_options: Default::default(),
        buffers,
    }
}

#[cfg(feature = "render-shadows")]
fn create_terrain_shadow_pipeline(
    device: &wgpu::Device,
    shadow_camera_bgl: &wgpu::BindGroupLayout,
    look: &wgpu::BindGroupLayout,
) -> wgpu::RenderPipeline {
    let shadow_shader = crate::render::builtin_shaders::module(
        device,
        "terrain_shadow",
        TERRAIN_SHADOW_SHADER_SOURCE,
    );
    let shadow_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
        label: Some("terrain_shadow"),
        bind_group_layouts: &[Some(shadow_camera_bgl), None, Some(look)],
        immediate_size: 0,
    });
    device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
        label: Some("terrain_sun_shadow"),
        layout: Some(&shadow_layout),
        vertex: wgpu::VertexState {
            module: &shadow_shader,
            entry_point: Some("vs_terrain_shadow"),
            compilation_options: Default::default(),
            buffers: &vertex_layouts(),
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
            bias: Default::default(),
        }),
        multisample: wgpu::MultisampleState::default(),
        multiview_mask: None,
        cache: pipeline_cache::current().as_ref(),
    })
}

#[derive(Clone)]
pub(crate) struct TerrainLayouts {
    pub(crate) look: wgpu::BindGroupLayout,
    pub(crate) pipeline: wgpu::PipelineLayout,
}

impl TerrainLayouts {
    pub(crate) fn new(
        device: &wgpu::Device,
        camera_bgl: &wgpu::BindGroupLayout,
        model_bgl: &wgpu::BindGroupLayout,
    ) -> Self {
        let look = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("terrain_look"),
            entries: &[layout::uniform(
                0,
                wgpu::ShaderStages::VERTEX_FRAGMENT | wgpu::ShaderStages::COMPUTE,
            )],
        });
        let pipeline = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("terrain_layout"),
            bind_group_layouts: &[Some(camera_bgl), Some(model_bgl), Some(&look)],
            immediate_size: 0,
        });
        Self { look, pipeline }
    }
}

impl TerrainPipelines {
    pub(crate) fn new(
        device: &wgpu::Device,
        TerrainLayouts {
            look: layout,
            pipeline: pipeline_layout,
        }: TerrainLayouts,
        #[cfg_attr(not(feature = "render-shadows"), allow(unused_variables))]
        shadow_camera_bgl: &crate::render::modules::ShadowCameraLayout,
        world_shader: &wgpu::ShaderModule,
    ) -> Self {
        let uniforms = device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
            label: Some("terrain_look"),
            contents: bytemuck::bytes_of(&TerrainLookUniform::default()),
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
        });
        let bind_group = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("terrain_look"),
            layout: &layout,
            entries: &[bind::buffer(0, &uniforms)],
        });
        let prepass = |relief: bool, buffers: &[_]| {
            device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
                label: Some("terrain_prepass"),
                layout: Some(&pipeline_layout),
                vertex: vertex_state(world_shader, relief, buffers),
                fragment: None,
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
                    count: world_sample_count(),
                    ..Default::default()
                },
                multiview_mask: None,
                cache: pipeline_cache::current().as_ref(),
            })
        };
        let opaque = |relief, after_prepass| {
            create_terrain_opaque_pipeline(
                device,
                &pipeline_layout,
                world_shader,
                relief,
                after_prepass,
            )
        };
        let (
            [relief_prepass, prepass],
            [
                opaque,
                relief_opaque,
                opaque_after_prepass,
                relief_opaque_after_prepass,
            ],
            relief,
        ) = asterune_platform::thread::scope(|scope| {
            use pipeline_cache::{join, spawn};
            let (prepass, opaque, layout) = (&prepass, &opaque, &layout);
            let prepasses = [
                spawn(scope, move || prepass(true, &patch_layouts())),
                spawn(scope, move || prepass(false, &vertex_layouts())),
            ];
            let opaques = [(false, false), (true, false), (false, true), (true, true)]
                .map(|(relief, after)| spawn(scope, move || opaque(relief, after)));
            let relief = spawn(scope, move || ReliefPass::new(device, layout));
            (prepasses.map(join), opaques.map(join), join(relief))
        });
        #[cfg(feature = "render-shadows")]
        let shadow = create_terrain_shadow_pipeline(device, shadow_camera_bgl, &layout);
        Self {
            prepass,
            opaque,
            opaque_after_prepass,
            relief_prepass,
            relief_opaque,
            relief_opaque_after_prepass,
            relief,
            layout: pipeline_layout,
            look_layout: layout,
            #[cfg(feature = "render-shadows")]
            shadow,
            uniforms,
            bind_group,
        }
    }
}

#[derive(Default)]
pub struct TerrainScene {
    chunks: Chunks,
    look: TerrainLookUniform,
    brush: Option<TerrainBrushOverlay>,
    region: Option<TerrainRegionOverlay>,
    clock: f32,
    eye: Vec3,
    previous_eye: Vec3,
}

impl TerrainScene {
    pub(crate) fn revision(&self) -> u64 {
        self.chunks.revision()
    }

    #[cfg(feature = "render-shadows")]
    pub(crate) fn cast_key(&self, half: f32, texel: f32) -> u64 {
        use std::hash::{Hash, Hasher};
        const TRAVEL: f32 = 32.0;
        let still = half * 1.25 < detail::morph_range(0).0;
        let place = if still {
            glam::IVec3::ZERO
        } else {
            (self.eye / (texel * TRAVEL)).round().as_ivec3()
        };
        let mut hasher = rustc_hash::FxHasher::default();
        (self.chunks.laid(), place.to_array()).hash(&mut hasher);
        hasher.finish()
    }

    pub(crate) fn traced_chunks(&self) -> impl Iterator<Item = &Rc<Geometry>> {
        self.chunks.traced()
    }

    pub(crate) fn materials(&self) -> &TerrainMaterials {
        &self.look.materials
    }

    pub fn new() -> Self {
        Self::default()
    }

    pub fn meshing(&self) -> bool {
        self.chunks.behind()
    }

    pub fn is_empty(&self) -> bool {
        self.chunks.is_empty()
    }

    pub fn triangle_count(&self) -> usize {
        self.chunks.triangle_count()
    }

    pub fn chunk_count(&self) -> usize {
        self.chunks.drawn_count()
    }

    pub fn bytes(&self) -> u64 {
        self.chunks.bytes()
    }

    pub fn set_brush(&mut self, brush: Option<TerrainBrushOverlay>) {
        self.brush = brush;
    }

    pub fn brush(&self) -> Option<TerrainBrushOverlay> {
        self.brush
    }

    pub fn set_region(&mut self, region: Option<TerrainRegionOverlay>) {
        self.region = region;
    }

    pub fn region(&self) -> Option<TerrainRegionOverlay> {
        self.region
    }

    pub fn advance(&mut self, dt: f32) {
        self.clock = (self.clock + dt.max(0.0)) % 3600.0;
    }

    pub fn clear(&mut self) {
        self.chunks.clear();
    }

    pub fn sync(&mut self, gfx: &Gfx, terrain: Option<&TerrainComponent>, eye: Vec3) -> bool {
        let Some(terrain) = terrain else {
            let had = !self.is_empty();
            if self.chunks.follows_ground() {
                self.clear();
            }
            return had;
        };
        self.previous_eye = if self.is_empty() { eye } else { self.eye };
        self.eye = eye;
        self.write_words(gfx, terrain.field.palette());
        let changed = self.chunks.sync(
            gfx,
            &terrain.field,
            eye,
            gfx.draw_distance(),
            bytemuck::cast_ref(&self.look.depths),
        );
        self.write_colors(terrain.field.palette());
        changed
    }

    pub(crate) fn draw_needs(&self) -> DrawNeeds {
        let words = bytemuck::cast_slice::<_, u32>(&self.look.materials.words);
        let mut materials: Vec<u32> = Vec::new();
        for index in self.chunks.materials() {
            let word = words[usize::from(index)];
            if !materials.contains(&word) {
                want_pictures(word as u8, 0);
                materials.push(word);
            }
        }
        DrawNeeds {
            materials,
            surface_maps: false,
            alpha_mask: false,
        }
    }

    fn write_words(&mut self, gfx: &Gfx, palette: &Palette) {
        let rows = gfx.material_rows.borrow();
        let words = bytemuck::cast_slice_mut::<_, u32>(&mut self.look.materials.words);
        let depths = bytemuck::cast_slice_mut::<_, f32>(&mut self.look.depths);
        let laid = TerrainMaterial::built_in().chain(palette.layers().map(|(layer, _)| layer));
        for material in laid {
            let index = usize::from(material.index());
            let wire = palette.wire(material);
            let mut word = packed_material(wire, 0);
            if let Some(name) = palette.variant(material) {
                word = material_variants::with_variant(
                    word,
                    material_variants::installed_variant_slot(name, wire),
                );
            }
            words[index] = word;
            depths[index] = rows.row(word).relief_depth().min(DEEPEST);
        }
    }

    fn write_colors(&mut self, palette: &Palette) {
        let library = crate::render::materials::material_library::installed_material_library();
        for index in self.chunks.materials() {
            let Some(material) = TerrainMaterial::from_index(index) else {
                continue;
            };
            let base = palette.base(material);
            let own = palette
                .entries
                .get(&index)
                .is_some_and(|entry| entry.color.is_some());
            let pictured = palette.variant(material).is_some()
                || library
                    .resolve("", palette.wire(material))
                    .is_some_and(|resolved| !resolved.definition().maps.is_empty());
            let (srgb, gain) = match base.swatch_color() {
                Some(swatch) if !own && !pictured => (swatch, 1.0),
                _ => (palette.color(material), albedo_gain(base)),
            };
            let color = color::srgb_to_linear(Vec3::from_array(srgb));
            self.look.materials.colors[usize::from(index)] = [color.x, color.y, color.z, gain];
        }
    }

    fn uniform(&self, relief: f32) -> TerrainLookUniform {
        let mut look = self.look;
        let reach = if relief > 0.0 { RELIEF_REACH } else { 0.0 };
        look.params = [self.clock, 0.0, reach, relief];
        look.eye = self.eye.extend(0.0).to_array();
        look.previous_eye = self.previous_eye.extend(0.0).to_array();
        if let Some(brush) = self.brush {
            look.brush_center = [brush.center.x, brush.center.y, brush.center.z, brush.radius];
            look.brush_color = [brush.color[0], brush.color[1], brush.color[2], 1.0];
            look.brush_shape = [
                brush.shape as f32,
                brush.falloff,
                brush.half_height,
                brush.strength,
            ];
            look.brush_extra = [brush.yaw, 0.0, 0.0, 0.0];
            look.params[1] = if brush.grid { 1.0 } else { 0.0 };
        }
        if let Some(region) = self.region {
            look.region_min = [region.min.x, region.min.y, region.min.z, 1.0];
            look.region_max = [region.max.x, region.max.y, region.max.z, 0.0];
            look.region_color = region.color;
        }
        look
    }
}

fn albedo_gain(material: TerrainMaterial) -> f32 {
    match material {
        TerrainMaterial::ROCK => 1.7,
        TerrainMaterial::BASALT => 1.5,
        TerrainMaterial::SLATE => 1.15,
        TerrainMaterial::ASPHALT => 1.3,
        TerrainMaterial::SANDSTONE => 1.25,
        TerrainMaterial::GROUND => 1.1,
        TerrainMaterial::ICE => 1.1,
        _ => 1.0,
    }
}

fn relief_side() -> f32 {
    crate::settings::current().profile().terrain_relief
}

impl Gfx {
    pub(crate) fn upload_terrain_look(&self, scene: &TerrainScene) {
        self.queue.write_buffer(
            &self.terrain.uniforms,
            0,
            bytemuck::bytes_of(&scene.uniform(relief_side())),
        );
        self.terrain.relief.forget();
    }

    pub(crate) fn list_terrain_relief(
        &self,
        encoder: &mut wgpu::CommandEncoder,
        scene: &TerrainScene,
        view_projection: Mat4,
    ) {
        if self.secondary_view.get() || relief_side() <= 0.0 {
            return;
        }
        let frustum = Frustum::from_view_projection(view_projection);
        let near = scene.chunks.near(scene.eye, RELIEF_REACH, |mut bounds| {
            bounds.radius += DEEPEST;
            frustum.intersects(bounds)
        });
        self.terrain.relief.list(
            &self.device,
            &self.queue,
            encoder,
            &self.terrain.bind_group,
            view_projection,
            &near,
        );
    }

    fn terrain_relief_of(&self, scene: &TerrainScene) -> Option<(Vec3, f32)> {
        (!self.secondary_view.get() && self.terrain.relief.listed())
            .then_some((scene.eye, RELIEF_REACH))
    }

    pub(crate) fn draw_terrain_prepass<'a>(
        &'a self,
        pass: &mut wgpu::RenderPass<'a>,
        scene: &'a TerrainScene,
        environment: usize,
        view_projection: Mat4,
        eye: Vec3,
        draw_distance: f32,
    ) {
        let raised = self.terrain_relief_of(scene);
        self.draw_terrain_chunks(
            pass,
            scene,
            &self.terrain.prepass,
            &self.camera_bgs[environment],
            view_projection,
            eye,
            draw_distance,
            raised,
        );
        if raised.is_some() {
            pass.set_pipeline(&self.terrain.relief_prepass);
            self.terrain.relief.draw(pass);
        }
    }

    #[allow(clippy::too_many_arguments)]
    pub(crate) fn draw_terrain_opaque<'a>(
        &'a self,
        pass: &mut wgpu::RenderPass<'a>,
        scene: &'a TerrainScene,
        variant: Option<&[wgpu::RenderPipeline; 2]>,
        no_lights: Option<(&[wgpu::RenderPipeline; 2], ([f32; 3], [f32; 3]))>,
        after_prepass: bool,
        environment: usize,
        view_projection: Mat4,
        eye: Vec3,
        draw_distance: f32,
    ) {
        let [ground, relief] = match variant {
            Some([ground, relief]) => [ground, relief],
            None if after_prepass => [
                &self.terrain.opaque_after_prepass,
                &self.terrain.relief_opaque_after_prepass,
            ],
            None => [&self.terrain.opaque, &self.terrain.relief_opaque],
        };
        let raised = self.terrain_relief_of(scene);
        if let Some(([ground_unlit, relief_unlit], (lo, hi))) = no_lights {
            let lo = Vec3::from_array(lo);
            let hi = Vec3::from_array(hi);
            let hits_lights = |bounds: crate::render::scene::BoundingSphere| {
                let nearest = bounds.center.clamp(lo, hi);
                nearest.distance_squared(bounds.center) <= bounds.radius * bounds.radius
            };
            if !scene.is_empty() {
                let frustum = Frustum::from_view_projection(view_projection);
                let visible = |bounds: crate::render::scene::BoundingSphere, in_relief: bool| {
                    frustum.intersects(bounds)
                        && bounds.center.distance(eye) - bounds.radius <= draw_distance
                        && !in_relief
                };
                pass.set_bind_group(0, &self.camera_bgs[environment], &[]);
                pass.set_bind_group(1, &self.static_model_bg, &[]);
                pass.set_bind_group(2, &self.terrain.bind_group, &[]);
                pass.set_pipeline(ground_unlit);
                scene.chunks.draw(pass, |chunk| {
                    visible(
                        chunk.bounds,
                        raised.is_some_and(|(re, rr)| chunk.is_within(re, rr)),
                    ) && !hits_lights(chunk.bounds)
                });
                pass.set_pipeline(ground);
                scene.chunks.draw(pass, |chunk| {
                    visible(
                        chunk.bounds,
                        raised.is_some_and(|(re, rr)| chunk.is_within(re, rr)),
                    ) && hits_lights(chunk.bounds)
                });
            }
            if let Some((re, rr)) = raised {
                let relief_sphere = crate::render::scene::BoundingSphere {
                    center: re,
                    radius: rr,
                };
                pass.set_pipeline(if hits_lights(relief_sphere) {
                    relief
                } else {
                    relief_unlit
                });
                self.terrain.relief.draw(pass);
            }
        } else {
            self.draw_terrain_chunks(
                pass,
                scene,
                ground,
                &self.camera_bgs[environment],
                view_projection,
                eye,
                draw_distance,
                raised,
            );
            if raised.is_some() {
                pass.set_pipeline(relief);
                self.terrain.relief.draw(pass);
            }
        }
    }

    pub(crate) fn draw_terrain_with<'a>(
        &'a self,
        pass: &mut wgpu::RenderPass<'a>,
        scene: &'a TerrainScene,
        pipeline: &wgpu::RenderPipeline,
        camera: &'a wgpu::BindGroup,
        view_projection: Mat4,
        eye: Vec3,
        draw_distance: f32,
    ) {
        self.draw_terrain_chunks(
            pass,
            scene,
            pipeline,
            camera,
            view_projection,
            eye,
            draw_distance,
            None,
        );
    }

    #[allow(clippy::too_many_arguments)]
    fn draw_terrain_chunks<'a>(
        &'a self,
        pass: &mut wgpu::RenderPass<'a>,
        scene: &'a TerrainScene,
        pipeline: &wgpu::RenderPipeline,
        camera: &'a wgpu::BindGroup,
        view_projection: Mat4,
        eye: Vec3,
        draw_distance: f32,
        beyond: Option<(Vec3, f32)>,
    ) {
        if scene.is_empty() {
            return;
        }
        let frustum = Frustum::from_view_projection(view_projection);
        pass.set_pipeline(pipeline);
        pass.set_bind_group(0, camera, &[]);
        pass.set_bind_group(1, &self.static_model_bg, &[]);
        pass.set_bind_group(2, &self.terrain.bind_group, &[]);
        scene.chunks.draw(pass, |chunk| {
            let bounds = chunk.bounds;
            frustum.intersects(bounds)
                && bounds.center.distance(eye) - bounds.radius <= draw_distance
                && beyond.is_none_or(|(eye, reach)| !chunk.is_within(eye, reach))
        });
    }

    #[cfg(feature = "render-shadows")]
    pub(crate) fn draw_terrain_shadow_with<'a>(
        &'a self,
        pass: &mut wgpu::RenderPass<'a>,
        scene: &'a TerrainScene,
        camera: &'a wgpu::BindGroup,
        matrix: Mat4,
    ) {
        if scene.is_empty() {
            return;
        }
        pass.set_pipeline(&self.terrain.shadow);
        pass.set_bind_group(0, camera, &[]);
        pass.set_bind_group(2, &self.terrain.bind_group, &[]);
        let light = (matrix.row(3) == Vec4::W).then(|| matrix.row(2).truncate());
        scene.chunks.draw(pass, |chunk| {
            let mut bounds = chunk.bounds;
            bounds.radius += 12.0;
            sphere_in_cascade(matrix, bounds) && !light.is_some_and(|light| chunk.is_lit(light))
        });
    }

    #[cfg(feature = "render-shadows")]
    pub(crate) fn draw_terrain_shadow<'a>(
        &'a self,
        pass: &mut wgpu::RenderPass<'a>,
        scene: &'a TerrainScene,
        cascade: usize,
        matrix: Mat4,
    ) {
        self.draw_terrain_shadow_with(pass, scene, &self.sun_shadows.camera_bgs[cascade], matrix);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn validate(source: &str, label: &str) {
        let module = naga::front::wgsl::parse_str(source)
            .unwrap_or_else(|error| panic!("{label}: {}", error.emit_to_string(source)));
        naga::valid::Validator::new(
            naga::valid::ValidationFlags::all(),
            naga::valid::Capabilities::all(),
        )
        .validate(&module)
        .unwrap_or_else(|error| panic!("{label}: {}", error.emit_to_string(source)));
    }

    #[cfg(feature = "render-shadows")]
    #[test]
    fn cast_key_tracks_camera_only_in_morph_region() {
        let _lease = crate::render::gpu_lease::GpuLease::acquire();
        let gfx = Gfx::new_offscreen(32, 32).expect("offscreen terrain GPU");
        let mut scene = TerrainScene::new();
        let terrain = TerrainComponent::default();
        let mut keys = |x: f32| {
            scene.sync(&gfx, Some(&terrain), Vec3::X * x);
            [(28.0, 0.014), (192.0, 0.094)].map(|(half, texel)| scene.cast_key(half, texel))
        };
        let (before, step, walk) = (keys(0.0), keys(0.1), keys(9.0));
        assert_eq!(step, before);
        assert_eq!(walk[0], before[0], "the finest level alone, still");
        assert_ne!(walk[1], before[1]);
    }

    #[cfg(feature = "render-shadows")]
    #[test]
    fn scene_without_terrain_keeps_cast_key() {
        let _lease = crate::render::gpu_lease::GpuLease::acquire();
        let gfx = Gfx::new_offscreen(32, 32).expect("offscreen terrain GPU");
        let mut scene = TerrainScene::new();
        let terrain = TerrainComponent::default();
        scene.sync(&gfx, Some(&terrain), Vec3::ZERO);
        let with = scene.cast_key(64.0, 0.03);
        scene.sync(&gfx, None, Vec3::ZERO);
        let without = scene.cast_key(64.0, 0.03);
        assert_ne!(without, with);
        scene.sync(&gfx, None, Vec3::ZERO);
        assert_eq!(scene.cast_key(64.0, 0.03), without);
    }

    #[test]
    fn terrain_shaders_validate() {
        validate(
            crate::render::shaders::WORLD_SHADER_SOURCE.get(),
            "world + terrain",
        );
        #[cfg(feature = "render-shadows")]
        validate(
            crate::render::shaders::TERRAIN_SHADOW_SHADER_SOURCE.get(),
            "terrain shadow",
        );
    }
}
