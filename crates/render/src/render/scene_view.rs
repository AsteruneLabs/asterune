use std::collections::HashMap;
use std::rc::Rc;

use asterune_core_types::enums::{SCENE_RENDER_ALWAYS, SCENE_RENDER_MANUAL};
use asterune_runtime::instance::object::Shape as PartShape;
use glam::{Mat4, Vec3};

use crate::mesh;
use crate::mesh::{BALL_RINGS, BALL_SEGMENTS, CYLINDER_SEGMENTS, TrussStyle, Vertex};
use crate::render::depth::{DEPTH_CLEAR, DEPTH_FORMAT};
use crate::render::effects::BlendMode;
use crate::render::gfx::assemble::{CameraBindResources, create_camera_bind_groups};
use crate::render::gfx::pipeline_cache;
use crate::render::gui::GuiSceneView;
use crate::render::layout::{self, Shape};
#[cfg(feature = "render-reflections")]
use crate::render::post::screen_space::SCREEN_REFLECTION_FORMAT;
use crate::render::post::screen_space::SCREEN_SURFACE_FORMAT;
use crate::render::post::temporal;
use crate::render::post::temporal::MOTION_FORMAT;
use crate::render::post::tonemap::{DisplayTables, HDR_FORMAT};
use crate::render::{CameraUniforms, Geometry, Gfx, GpuMesh, bind, buffers, multisample};

const ATLAS_FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::Rgba8Unorm;

const ATLAS_MIN_SIDE: u32 = 512;
const ATLAS_MAX_SIDE: u32 = 4096;
const MAX_SCENES_PER_FRAME: u32 = 128;

const SCRATCH_SIDE: u32 = 512;
/// The largest scratch, and so the largest a single scene may be on a side.
/// Must match `MAX_SCENE_SIDE` in `gui/render_data.rs`, which is what clamps
/// a scene's requested pixels. A scene too large to supersample within it is
/// drawn at its own size.
const SCRATCH_MAX_SIDE: u32 = 2048;
fn supersample() -> u32 {
    if multisample::scene_multisampled() {
        1
    } else {
        2
    }
}

const TILE_GAP: u32 = 2;

#[derive(Clone, Copy, Debug)]
struct Tile {
    x: u32,
    y: u32,
    w: u32,
    h: u32,
    drawn: Option<u64>,
    redraw_request: u32,
}

struct Scratch {
    side: u32,
    msaa: wgpu::TextureView,
    traced: Option<Vec<wgpu::TextureView>>,
    depth: wgpu::TextureView,
    hdr: wgpu::TextureView,
}

struct Resolve {
    pipeline: wgpu::RenderPipeline,
    bind_group: wgpu::BindGroup,
    uniform: wgpu::Buffer,
    stride: u32,
    slots: u32,
}

#[repr(C)]
#[derive(Clone, Copy, bytemuck::Pod, bytemuck::Zeroable)]
struct ResolveUniform {
    params: [f32; 4],
}

struct SceneCamera {
    buffer: wgpu::Buffer,
    temporal_view: wgpu::Buffer,
    bind_group: wgpu::BindGroup,
}

impl SceneCamera {
    fn new(
        device: &wgpu::Device,
        layout: &wgpu::BindGroupLayout,
        legacy_light_grid: &wgpu::Buffer,
        local_lights: &wgpu::Buffer,
        light_tree: &wgpu::Buffer,
        resources: &CameraBindResources,
    ) -> Self {
        let buffer = buffers::uniform(
            device,
            "scene_camera_uniform",
            std::mem::size_of::<CameraUniforms>() as u64,
        );
        let temporal_view = temporal::create_temporal_view_buffer(device);
        let bind_group = Self::bind(
            device,
            layout,
            &buffer,
            &temporal_view,
            legacy_light_grid,
            local_lights,
            light_tree,
            resources,
        );
        Self {
            buffer,
            temporal_view,
            bind_group,
        }
    }

    fn bind(
        device: &wgpu::Device,
        layout: &wgpu::BindGroupLayout,
        buffer: &wgpu::Buffer,
        temporal_view: &wgpu::Buffer,
        legacy_light_grid: &wgpu::Buffer,
        local_lights: &wgpu::Buffer,
        light_tree: &wgpu::Buffer,
        resources: &CameraBindResources,
    ) -> wgpu::BindGroup {
        let [first, _] = create_camera_bind_groups(
            device,
            layout,
            buffer,
            temporal_view,
            legacy_light_grid,
            local_lights,
            light_tree,
            resources,
        );
        first
    }
}

struct SceneMeshes {
    signature: u64,
    meshes: Vec<GpuMesh>,
}

pub(super) struct SceneViews {
    #[allow(dead_code)]
    atlas: wgpu::Texture,
    atlas_view: wgpu::TextureView,
    side: u32,
    atlas_replaced: bool,
    scratch: Scratch,
    resolve: Resolve,
    cameras: Vec<SceneCamera>,
    tiles: HashMap<u64, Tile>,
    packed_from: Vec<(u64, u32, u32)>,
    geometry: HashMap<GeometryKey, Rc<Geometry>>,
    meshes: HashMap<u64, SceneMeshes>,
    always_cursor: usize,
    tonemapper: super::Tonemapper,
    world_blit: Option<WorldBlit>,
    world_copied: HashMap<u64, (wgpu::Texture, u64, [u32; 4])>,
    #[cfg(test)]
    draws: usize,
}

#[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
struct GeometryKey {
    shape: u8,
    size: [i32; 3],
}

check_on_demand!(|gfx| {
    SceneViews::new(gfx);
    WorldBlit::new(&gfx.device);
});

impl SceneViews {
    pub(super) fn new(gfx: &Gfx) -> Self {
        let (atlas, atlas_view) = create_atlas(&gfx.device, ATLAS_MIN_SIDE);
        let scratch = Scratch::new(&gfx.device, scratch_side());
        let resolve = Resolve::new(&gfx.device, &scratch.hdr, &gfx.tonemap.tables);
        let mut views = Self {
            atlas,
            atlas_view,
            side: ATLAS_MIN_SIDE,
            atlas_replaced: true,
            scratch,
            resolve,
            cameras: Vec::new(),
            tiles: HashMap::new(),
            packed_from: Vec::new(),
            geometry: HashMap::new(),
            meshes: HashMap::new(),
            always_cursor: 0,
            tonemapper: gfx.tonemapper.get(),
            world_blit: None,
            world_copied: HashMap::new(),
            #[cfg(test)]
            draws: 0,
        };
        views.ensure_camera(gfx, 0);
        views
    }

    fn ensure_camera(&mut self, gfx: &Gfx, slot: u32) {
        while self.cameras.len() <= slot as usize {
            self.cameras.push(SceneCamera::new(
                &gfx.device,
                &gfx.camera_bgl,
                &gfx.legacy_light_grid_buf,
                &gfx.local_light_buf,
                &gfx.light_tree_buf,
                &gfx.camera_resources,
            ));
        }
    }

    #[cfg(test)]
    pub(super) fn draws(&self) -> usize {
        self.draws
    }

    #[cfg(test)]
    pub(super) fn geometry_count(&self) -> usize {
        self.geometry.len()
    }

    pub(super) fn rebind_camera(
        &mut self,
        device: &wgpu::Device,
        layout: &wgpu::BindGroupLayout,
        legacy_light_grid: &wgpu::Buffer,
        local_lights: &wgpu::Buffer,
        light_tree: &wgpu::Buffer,
        resources: &CameraBindResources,
    ) {
        for camera in &mut self.cameras {
            camera.bind_group = SceneCamera::bind(
                device,
                layout,
                &camera.buffer,
                &camera.temporal_view,
                legacy_light_grid,
                local_lights,
                light_tree,
                resources,
            );
        }
        for tile in self.tiles.values_mut() {
            tile.drawn = None;
        }
    }

    pub(super) fn atlas_view(&self) -> &wgpu::TextureView {
        &self.atlas_view
    }

    pub(super) fn take_atlas_replaced(&mut self) -> bool {
        std::mem::take(&mut self.atlas_replaced)
    }

    pub fn render(
        &mut self,
        gfx: &Gfx,
        encoder: &mut wgpu::CommandEncoder,
        views: &[GuiSceneView],
    ) -> Vec<[f32; 4]> {
        self.repack(&gfx.device, views);
        if self.tonemapper != gfx.tonemapper.get() {
            self.tonemapper = gfx.tonemapper.get();
            for tile in self.tiles.values_mut() {
                tile.drawn = None;
            }
        }
        let live: std::collections::HashSet<u64> =
            views.iter().map(|view| view.instance_id).collect();
        self.tiles.retain(|id, _| live.contains(id));
        self.meshes.retain(|id, _| live.contains(id));

        self.world_copied.retain(|id, _| live.contains(id));
        for view in views.iter().filter(|view| view.world.is_some()) {
            let (Some(tile), Some((texture, revision))) = (
                self.tiles.get(&view.instance_id).copied(),
                gfx.world_view_version(view.instance_id),
            ) else {
                continue;
            };
            let place = [tile.x, tile.y, tile.w, tile.h];
            if self.world_copied.get(&view.instance_id).is_some_and(
                |(copied, copied_revision, copied_place)| {
                    *copied == texture && *copied_revision == revision && *copied_place == place
                },
            ) {
                continue;
            }
            let blit = self
                .world_blit
                .get_or_insert_with(|| WorldBlit::new(&gfx.device));
            blit.copy(&gfx.device, encoder, &texture, &self.atlas_view, tile);
            self.world_copied
                .insert(view.instance_id, (texture, revision, place));
        }

        let owed: Vec<(usize, bool)> = views
            .iter()
            .enumerate()
            .filter(|(_, view)| view.world.is_none())
            .filter_map(|(index, view)| {
                let tile = self.tiles.get(&view.instance_id)?;
                self.needs_draw(view, tile).then(|| {
                    let routine = tile.drawn.is_some() && view.render_mode == SCENE_RENDER_ALWAYS;
                    (index, !routine)
                })
            })
            .collect();
        let (chosen, cursor) =
            schedule_draws(&owed, self.resolve.slots as usize, self.always_cursor);
        self.always_cursor = cursor;
        for (slot, index) in (0_u32..).zip(chosen) {
            let view = &views[index];
            let Some(tile) = self.tiles.get(&view.instance_id).copied() else {
                continue;
            };
            self.sync_meshes(gfx, view);
            self.ensure_camera(gfx, slot);
            self.ensure_scratch(gfx, tile);
            self.draw_tile(gfx, encoder, view, tile, slot);
            #[cfg(test)]
            {
                self.draws += 1;
            }
            if let Some(tile) = self.tiles.get_mut(&view.instance_id) {
                tile.drawn = Some(view.signature);
                tile.redraw_request = view.redraw_request;
            }
        }
        let uvs = views
            .iter()
            .map(|view| match self.tiles.get(&view.instance_id) {
                Some(tile) => self.tile_uv(*tile),
                None => [0.0, 0.0, 1.0, 1.0],
            })
            .collect();
        self.geometry
            .retain(|_, geometry| Rc::strong_count(geometry) > 1);
        uvs
    }

    fn tile_uv(&self, tile: Tile) -> [f32; 4] {
        let side = self.side as f32;
        let half = 0.5 / side;
        [
            tile.x as f32 / side + half,
            tile.y as f32 / side + half,
            (tile.w as f32 / side - 2.0 * half).max(0.0),
            (tile.h as f32 / side - 2.0 * half).max(0.0),
        ]
    }

    fn needs_draw(&self, view: &GuiSceneView, tile: &Tile) -> bool {
        match tile.drawn {
            None => true,
            Some(drawn) => match view.render_mode {
                SCENE_RENDER_ALWAYS => true,
                SCENE_RENDER_MANUAL => tile.redraw_request != view.redraw_request,
                _ => drawn != view.signature,
            },
        }
    }

    fn repack(&mut self, device: &wgpu::Device, views: &[GuiSceneView]) {
        let wanted: Vec<(u64, u32, u32)> = views
            .iter()
            .map(|view| (view.instance_id, view.pixels.0, view.pixels.1))
            .collect();
        if wanted == self.packed_from {
            return;
        }
        self.packed_from = wanted.clone();

        let mut side = ATLAS_MIN_SIDE;
        let placement = loop {
            if let Some(placement) = pack(side, &wanted) {
                break placement;
            }
            if side >= ATLAS_MAX_SIDE {
                break pack_partial(side, &wanted);
            }
            side *= 2;
        };

        if side != self.side {
            let (atlas, view) = create_atlas(device, side);
            self.atlas = atlas;
            self.atlas_view = view;
            self.world_copied.clear();
            self.side = side;
            self.atlas_replaced = true;
        }
        self.tiles = placement
            .into_iter()
            .map(|(id, (x, y, w, h))| {
                (
                    id,
                    Tile {
                        x,
                        y,
                        w,
                        h,
                        drawn: None,
                        redraw_request: 0,
                    },
                )
            })
            .collect();
    }

    fn sync_meshes(&mut self, gfx: &Gfx, view: &GuiSceneView) {
        if self
            .meshes
            .get(&view.instance_id)
            .is_some_and(|cached| cached.signature == view.signature)
        {
            return;
        }
        let mut meshes = Vec::with_capacity(view.parts.len());
        for part in &view.parts {
            let shape = PartShape::from_wire_id(part.shape);
            let part_size = Vec3::from_array(part.size);
            let key = GeometryKey {
                shape: part.shape,
                size: match shape {
                    PartShape::Truss => mesh::truss_size_key(part_size),
                    PartShape::Block => mesh::block_subdivisions(part_size).map(i32::from),
                    _ => [0; 3],
                },
            };
            let geometry = Rc::clone(self.geometry.entry(key).or_insert_with(|| {
                let (vertices, indices) = match shape {
                    PartShape::Truss => mesh::truss_mesh(part_size, TrussStyle::default()),
                    PartShape::Block => {
                        mesh::subdivided_cuboid(mesh::block_subdivisions(part_size))
                    }
                    _ => shape_geometry(shape),
                };
                Geometry::new(gfx, &vertices, &indices)
            }));
            let mut mesh = GpuMesh::new(gfx, geometry, None, part.color, part.uv_scale, false, 1);
            mesh.set_material_slot(part.material, part.material_asset);
            mesh.set_reflectance(part.reflectance);
            mesh.set_surface_types(part.surface_types);
            mesh.write_model(gfx, Mat4::from_cols_array_2d(&part.model));
            meshes.push(mesh);
        }
        self.meshes.insert(
            view.instance_id,
            SceneMeshes {
                signature: view.signature,
                meshes,
            },
        );
    }

    fn ensure_scratch(&mut self, gfx: &Gfx, tile: Tile) {
        let needed = tile.w.max(tile.h) * tile_supersample(tile);
        if needed <= self.scratch.side {
            return;
        }
        let side = needed
            .next_power_of_two()
            .clamp(scratch_side(), SCRATCH_MAX_SIDE);
        self.scratch = Scratch::new(&gfx.device, side);
        self.resolve = Resolve::new(&gfx.device, &self.scratch.hdr, &gfx.tonemap.tables);
    }

    fn draw_tile(
        &self,
        gfx: &Gfx,
        encoder: &mut wgpu::CommandEncoder,
        view: &GuiSceneView,
        tile: Tile,
        slot: u32,
    ) {
        let camera = &self.cameras[slot as usize];
        gfx.queue.write_buffer(
            &camera.buffer,
            0,
            bytemuck::bytes_of(&scene_camera_uniforms(gfx, view)),
        );
        let empty: &[GpuMesh] = &[];
        let meshes = self
            .meshes
            .get(&view.instance_id)
            .map_or(empty, |cached| cached.meshes.as_slice());
        let eye = Vec3::from_array(view.eye);
        let mut opaque: Vec<&GpuMesh> = Vec::new();
        let mut transparent: Vec<&GpuMesh> = Vec::new();
        for mesh in meshes {
            if mesh.base_color[3] >= 0.999 {
                opaque.push(mesh);
            } else if mesh.base_color[3] > 0.001 {
                transparent.push(mesh);
            }
        }
        transparent.sort_by(|a, b| {
            b.center
                .get()
                .distance_squared(eye)
                .total_cmp(&a.center.get().distance_squared(eye))
        });

        let width = tile.w as f32;
        let height = tile.h as f32;
        let samples = tile_supersample(tile) as f32;
        let (draw_width, draw_height) = (width * samples, height * samples);
        {
            let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("scene_opaque_pass"),
                color_attachments: &[
                    Some(wgpu::RenderPassColorAttachment {
                        depth_slice: None,
                        view: &self.scratch.msaa,
                        resolve_target: None,
                        ops: wgpu::Operations {
                            load: wgpu::LoadOp::Clear(wgpu::Color::TRANSPARENT),
                            store: wgpu::StoreOp::Store,
                        },
                    }),
                    self.scratch
                        .traced
                        .as_ref()
                        .map(|views| discarded(&views[0])),
                    self.scratch
                        .traced
                        .as_ref()
                        .map(|views| discarded(&views[1])),
                    self.scratch
                        .traced
                        .as_ref()
                        .and_then(|views| views.get(2))
                        .map(discarded),
                ][..temporal::opaque_color_formats().len()],
                depth_stencil_attachment: Some(wgpu::RenderPassDepthStencilAttachment {
                    view: &self.scratch.depth,
                    depth_ops: Some(wgpu::Operations {
                        load: wgpu::LoadOp::Clear(DEPTH_CLEAR),
                        store: wgpu::StoreOp::Store,
                    }),
                    stencil_ops: None,
                }),
                timestamp_writes: crate::render::gpu_scopes::render("scene_opaque_pass"),
                ..Default::default()
            });
            pass.set_viewport(0.0, 0.0, draw_width, draw_height, 0.0, 1.0);
            pass.set_pipeline(gfx.pipelines.scene_world());
            pass.set_bind_group(0, &camera.bind_group, &[]);
            for mesh in &opaque {
                pass.set_bind_group(1, mesh.bind_group(), &[]);
                pass.set_vertex_buffer(0, Some(mesh.geometry.vbuf.slice(..)));
                pass.set_index_buffer(mesh.geometry.ibuf.slice(..), wgpu::IndexFormat::Uint32);
                pass.draw_indexed(0..mesh.geometry.index_count, 0, 0..1);
            }
        }
        {
            let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("scene_transparent_pass"),
                color_attachments: &[
                    Some(wgpu::RenderPassColorAttachment {
                        depth_slice: None,
                        view: &self.scratch.msaa,
                        resolve_target: multisample::scene_resolve_target(&self.scratch.hdr),
                        ops: wgpu::Operations {
                            load: wgpu::LoadOp::Load,
                            store: if multisample::scene_multisampled() {
                                wgpu::StoreOp::Discard
                            } else {
                                wgpu::StoreOp::Store
                            },
                        },
                    }),
                    None,
                ],
                depth_stencil_attachment: Some(wgpu::RenderPassDepthStencilAttachment {
                    view: &self.scratch.depth,
                    depth_ops: Some(wgpu::Operations {
                        load: wgpu::LoadOp::Load,
                        store: wgpu::StoreOp::Discard,
                    }),
                    stencil_ops: None,
                }),
                timestamp_writes: crate::render::gpu_scopes::render("scene_transparent_pass"),
                ..Default::default()
            });
            pass.set_viewport(0.0, 0.0, draw_width, draw_height, 0.0, 1.0);
            pass.set_bind_group(0, &camera.bind_group, &[]);
            for (blend, pipeline) in [
                (BlendMode::Alpha, &gfx.pipelines.transparent),
                (BlendMode::Multiply, &gfx.pipelines.multiply),
                (BlendMode::Additive, &gfx.pipelines.additive),
            ] {
                pass.set_pipeline(pipeline);
                for mesh in transparent.iter().filter(|mesh| mesh.blend() == blend) {
                    pass.set_bind_group(1, mesh.bind_group(), &[]);
                    pass.set_vertex_buffer(0, Some(mesh.geometry.vbuf.slice(..)));
                    pass.set_index_buffer(mesh.geometry.ibuf.slice(..), wgpu::IndexFormat::Uint32);
                    pass.draw_indexed(0..mesh.geometry.index_count, 0, 0..1);
                }
            }
        }
        let resolve_offset = u64::from(self.resolve.stride) * u64::from(slot);
        gfx.queue.write_buffer(
            &self.resolve.uniform,
            resolve_offset,
            bytemuck::bytes_of(&ResolveUniform {
                params: [
                    draw_width / self.scratch.side as f32,
                    draw_height / self.scratch.side as f32,
                    1.0,
                    gfx.tonemapper.get().shader_index(),
                ],
            }),
        );
        {
            let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("scene_resolve_pass"),
                color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                    depth_slice: None,
                    view: &self.atlas_view,
                    resolve_target: None,
                    ops: wgpu::Operations {
                        load: wgpu::LoadOp::Load,
                        store: wgpu::StoreOp::Store,
                    },
                })],
                depth_stencil_attachment: None,
                timestamp_writes: crate::render::gpu_scopes::render("scene_resolve_pass"),
                ..Default::default()
            });
            pass.set_viewport(tile.x as f32, tile.y as f32, width, height, 0.0, 1.0);
            pass.set_pipeline(&self.resolve.pipeline);
            pass.set_bind_group(0, &self.resolve.bind_group, &[resolve_offset as u32]);
            pass.draw(0..3, 0..1);
        }
    }
}

fn discarded(view: &wgpu::TextureView) -> wgpu::RenderPassColorAttachment<'_> {
    wgpu::RenderPassColorAttachment {
        depth_slice: None,
        view,
        resolve_target: None,
        ops: wgpu::Operations {
            load: wgpu::LoadOp::Clear(wgpu::Color::TRANSPARENT),
            store: wgpu::StoreOp::Discard,
        },
    }
}

fn scene_camera_uniforms(gfx: &Gfx, view: &GuiSceneView) -> CameraUniforms {
    let ambient = Vec3::from_array(view.ambient);
    let key = Vec3::from_array(view.light_color) * view.brightness;
    let sun = -Vec3::from_array(view.light_direction).normalize_or(Vec3::Y);
    let environment = if view.environment { 1.0 } else { 0.0 };
    CameraUniforms {
        view_proj: view.view_proj,
        cascade_view_proj: CameraUniforms::single_shadow_map(Mat4::IDENTITY),
        cascade_blend: Default::default(),
        camera_pos: Vec3::from_array(view.eye)
            .extend(gfx.shadow_resolution())
            .to_array(),
        sun_dir: sun.extend(view.brightness).to_array(),
        ambient: ambient.extend(0.0).to_array(),
        indoor_ambient: ambient.extend(1.0).to_array(),
        fog_color: [0.0, 0.0, 0.0, 1.0],
        fog_params: [1.0e9, 2.0e9, 1.0e-9, 0.0],
        atmosphere_color: [0.0; 4],
        atmosphere_decay: [0.0; 4],
        atmosphere_params: [0.0; 4],
        auto_exposure: [0.0; 4],
        projection: [0.0; 4],
        viewport: [0.0; 4],
        screen_space: [0.0; 4],
        distance: [0.0; 4],
        weather: [0.0; 4],
        effects: [0.0; 4],
        clip_plane: [0.0; 4],
        local_shadow_matrices: Default::default(),
        local_meta: [0.0, 0.0, 0.0, crate::render::debug_shader_mode() as f32],
        key_color: key.extend(1.0).to_array(),
        fill_color: [0.0; 4],
        lighting_params: [1.0, 0.5, environment, environment],
        light_grid_origin: [0.0; 4],
        light_grid_size: [0.0; 4],
        light_grid_border: [0.0; 4],
        submerged_water: [0.0; 4],
    }
}

fn shape_geometry(shape: PartShape) -> (Vec<Vertex>, Vec<u32>) {
    use crate::mesh::{
        corner_wedge, cuboid, cylinder, pyramid, ramp, sphere, triangular_prism, wedge,
    };
    match shape {
        PartShape::Ball => sphere(BALL_SEGMENTS, BALL_RINGS),
        PartShape::Block => cuboid(Vec3::ONE),
        PartShape::Cylinder => cylinder(CYLINDER_SEGMENTS),
        PartShape::Wedge => wedge(),
        PartShape::CornerWedge => corner_wedge(),
        PartShape::Truss => mesh::truss(),
        PartShape::Prism => triangular_prism(),
        PartShape::Pyramid => pyramid(),
        PartShape::Ramp => ramp(false),
        PartShape::InvertedRamp => ramp(true),
    }
}

fn create_atlas(device: &wgpu::Device, side: u32) -> (wgpu::Texture, wgpu::TextureView) {
    let texture = device.create_texture(&wgpu::TextureDescriptor {
        label: Some("scene_atlas"),
        size: wgpu::Extent3d {
            width: side,
            height: side,
            depth_or_array_layers: 1,
        },
        mip_level_count: 1,
        sample_count: 1,
        dimension: wgpu::TextureDimension::D2,
        format: ATLAS_FORMAT,
        usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::TEXTURE_BINDING,
        view_formats: &[],
        texture_binding_view_dimension: None,
    });
    let view = texture.create_view(&Default::default());
    (texture, view)
}

fn scratch_side() -> u32 {
    SCRATCH_SIDE * supersample()
}

fn tile_supersample(tile: Tile) -> u32 {
    let samples = supersample();
    if tile.w.max(tile.h) * samples <= SCRATCH_MAX_SIDE {
        samples
    } else {
        1
    }
}

impl Scratch {
    fn new(device: &wgpu::Device, side: u32) -> Self {
        let size = wgpu::Extent3d {
            width: side,
            height: side,
            depth_or_array_layers: 1,
        };
        let target = |label, format, samples, usage| {
            device
                .create_texture(&wgpu::TextureDescriptor {
                    label: Some(label),
                    size,
                    mip_level_count: 1,
                    sample_count: samples,
                    dimension: wgpu::TextureDimension::D2,
                    format,
                    usage,
                    view_formats: &[],
                    texture_binding_view_dimension: None,
                })
                .create_view(&Default::default())
        };
        let hdr = target(
            "scene_scratch_hdr",
            HDR_FORMAT,
            1,
            wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::TEXTURE_BINDING,
        );
        Self {
            side,
            msaa: if multisample::scene_multisampled() {
                target(
                    "scene_scratch_msaa",
                    HDR_FORMAT,
                    multisample::sample_count(),
                    wgpu::TextureUsages::RENDER_ATTACHMENT,
                )
            } else {
                hdr.clone()
            },
            traced: (!multisample::scene_multisampled()).then(|| {
                [
                    ("scene_scratch_surface", SCREEN_SURFACE_FORMAT),
                    ("scene_scratch_motion", MOTION_FORMAT),
                    #[cfg(feature = "render-reflections")]
                    ("scene_scratch_reflection", SCREEN_REFLECTION_FORMAT),
                ]
                .into_iter()
                .map(|(label, format)| {
                    target(label, format, 1, wgpu::TextureUsages::RENDER_ATTACHMENT)
                })
                .collect()
            }),
            depth: target(
                "scene_scratch_depth",
                DEPTH_FORMAT,
                multisample::sample_count(),
                wgpu::TextureUsages::RENDER_ATTACHMENT,
            ),
            hdr,
        }
    }
}

impl Resolve {
    fn new(device: &wgpu::Device, source: &wgpu::TextureView, tables: &DisplayTables) -> Self {
        let [table_entry, table_sampler_entry] = DisplayTables::layout_entries();
        let layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("scene_resolve_bgl"),
            entries: &[
                layout::texture(0, wgpu::ShaderStages::FRAGMENT),
                layout::sampler(1, wgpu::ShaderStages::FRAGMENT),
                layout::uniform(2, wgpu::ShaderStages::VERTEX_FRAGMENT)
                    .dynamic_offset()
                    .min_size(wgpu::BufferSize::new(
                        std::mem::size_of::<ResolveUniform>() as u64
                    )),
                table_entry,
                table_sampler_entry,
            ],
        });
        let [table, table_sampler] = tables.entries();
        let sampler = device.create_sampler(&wgpu::SamplerDescriptor {
            label: Some("scene_resolve_sampler"),
            address_mode_u: wgpu::AddressMode::ClampToEdge,
            address_mode_v: wgpu::AddressMode::ClampToEdge,
            mag_filter: wgpu::FilterMode::Linear,
            min_filter: wgpu::FilterMode::Linear,
            ..Default::default()
        });
        let stride = device
            .limits()
            .min_uniform_buffer_offset_alignment
            .max(std::mem::size_of::<ResolveUniform>() as u32);
        let slots = MAX_SCENES_PER_FRAME;
        let uniform = buffers::uniform(
            device,
            "scene_resolve_uniform",
            u64::from(stride) * u64::from(slots),
        );
        let bind_group = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("scene_resolve_bg"),
            layout: &layout,
            entries: &[
                bind::view(0, source),
                bind::sampler(1, &sampler),
                wgpu::BindGroupEntry {
                    binding: 2,
                    resource: wgpu::BindingResource::Buffer(wgpu::BufferBinding {
                        buffer: &uniform,
                        offset: 0,
                        size: wgpu::BufferSize::new(std::mem::size_of::<ResolveUniform>() as u64),
                    }),
                },
                table,
                table_sampler,
            ],
        });
        let shader = crate::render::builtin_shaders::module(
            device,
            "scene_resolve_shader",
            wgsl_join!(wgsl!("post/tonemap_curve"), wgsl!("scene_resolve")),
        );
        let pipeline_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("scene_resolve_layout"),
            bind_group_layouts: &[Some(&layout)],
            immediate_size: 0,
        });
        let pipeline = device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label: Some("scene_resolve_pipeline"),
            layout: Some(&pipeline_layout),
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
                targets: &[Some(wgpu::ColorTargetState {
                    format: ATLAS_FORMAT,
                    blend: Some(wgpu::BlendState::REPLACE),
                    write_mask: wgpu::ColorWrites::ALL,
                })],
            }),
            primitive: wgpu::PrimitiveState::default(),
            depth_stencil: None,
            multisample: wgpu::MultisampleState::default(),
            multiview_mask: None,
            cache: pipeline_cache::current().as_ref(),
        });
        Self {
            pipeline,
            bind_group,
            uniform,
            stride,
            slots,
        }
    }
}

struct WorldBlit {
    pipeline: wgpu::RenderPipeline,
    layout: wgpu::BindGroupLayout,
    sampler: wgpu::Sampler,
}

const WORLD_BLIT_SHADER: &str = r#"
@group(0) @binding(0) var t_source: texture_2d<f32>;
@group(0) @binding(1) var s_source: sampler;
@group(0) @binding(2) var<uniform> params: vec4<f32>;

struct Out {
    @builtin(position) position: vec4<f32>,
    @location(0) uv: vec2<f32>,
}

@vertex
fn vs_main(@builtin(vertex_index) index: u32) -> Out {
    var positions = array<vec2<f32>, 3>(vec2<f32>(-1.0, -3.0), vec2<f32>(3.0, 1.0), vec2<f32>(-1.0, 1.0));
    var out: Out;
    out.position = vec4<f32>(positions[index], 0.0, 1.0);
    out.uv = out.position.xy * vec2<f32>(0.5, -0.5) + vec2<f32>(0.5);
    return out;
}

fn encode(linear: vec3<f32>) -> vec3<f32> {
    let low = linear * 12.92;
    let high = 1.055 * pow(max(linear, vec3<f32>(0.0)), vec3<f32>(1.0 / 2.4)) - 0.055;
    return select(high, low, linear <= vec3<f32>(0.0031308));
}

@fragment
fn fs_main(in: Out) -> @location(0) vec4<f32> {
    let color = textureSample(t_source, s_source, in.uv);
    let rgb = select(color.rgb, encode(color.rgb), params.x > 0.5);
    return vec4<f32>(rgb, 1.0);
}
"#;

impl WorldBlit {
    fn new(device: &wgpu::Device) -> Self {
        let layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("world_blit_layout"),
            entries: &[
                layout::texture(0, wgpu::ShaderStages::FRAGMENT),
                layout::sampler(1, wgpu::ShaderStages::FRAGMENT),
                layout::uniform(2, wgpu::ShaderStages::FRAGMENT),
            ],
        });
        let shader =
            crate::render::builtin_shaders::module(device, "world_blit_shader", WORLD_BLIT_SHADER);
        let pipeline_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("world_blit_pipeline_layout"),
            bind_group_layouts: &[Some(&layout)],
            immediate_size: 0,
        });
        let pipeline = device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label: Some("world_blit_pipeline"),
            layout: Some(&pipeline_layout),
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
                targets: &[Some(wgpu::ColorTargetState {
                    format: ATLAS_FORMAT,
                    blend: Some(wgpu::BlendState::REPLACE),
                    write_mask: wgpu::ColorWrites::ALL,
                })],
            }),
            primitive: wgpu::PrimitiveState::default(),
            depth_stencil: None,
            multisample: wgpu::MultisampleState::default(),
            multiview_mask: None,
            cache: pipeline_cache::current().as_ref(),
        });
        let sampler = device.create_sampler(&wgpu::SamplerDescriptor {
            label: Some("world_blit_sampler"),
            mag_filter: wgpu::FilterMode::Linear,
            min_filter: wgpu::FilterMode::Linear,
            ..Default::default()
        });
        Self {
            pipeline,
            layout,
            sampler,
        }
    }

    fn copy(
        &self,
        device: &wgpu::Device,
        encoder: &mut wgpu::CommandEncoder,
        source: &wgpu::Texture,
        atlas: &wgpu::TextureView,
        tile: Tile,
    ) {
        use wgpu::util::DeviceExt;
        let encode = if source.format().has_srgb_suffix() {
            1.0f32
        } else {
            0.0
        };
        let params = device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
            label: Some("world_blit_params"),
            contents: bytemuck::cast_slice(&[encode, 0.0, 0.0, 0.0]),
            usage: wgpu::BufferUsages::UNIFORM,
        });
        let view = source.create_view(&wgpu::TextureViewDescriptor::default());
        let bind_group = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("world_blit_bind_group"),
            layout: &self.layout,
            entries: &[
                bind::view(0, &view),
                bind::sampler(1, &self.sampler),
                bind::buffer(2, &params),
            ],
        });
        let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
            label: Some("world_blit_pass"),
            color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                depth_slice: None,
                view: atlas,
                resolve_target: None,
                ops: wgpu::Operations {
                    load: wgpu::LoadOp::Load,
                    store: wgpu::StoreOp::Store,
                },
            })],
            depth_stencil_attachment: None,
            timestamp_writes: crate::render::gpu_scopes::render("world_blit_pass"),
            ..Default::default()
        });
        pass.set_viewport(
            tile.x as f32,
            tile.y as f32,
            tile.w as f32,
            tile.h as f32,
            0.0,
            1.0,
        );
        pass.set_pipeline(&self.pipeline);
        pass.set_bind_group(0, &bind_group, &[]);
        pass.draw(0..3, 0..1);
    }
}

fn pack(side: u32, wanted: &[(u64, u32, u32)]) -> Option<HashMap<u64, (u32, u32, u32, u32)>> {
    let mut order: Vec<_> = wanted.iter().copied().enumerate().collect();
    order.sort_by(|(a_index, a), (b_index, b)| b.2.cmp(&a.2).then_with(|| a_index.cmp(b_index)));
    let mut placed = HashMap::with_capacity(wanted.len());
    let (mut x, mut y, mut shelf) = (0_u32, 0_u32, 0_u32);
    for (_, (id, w, h)) in order {
        if w > side || h > side {
            return None;
        }
        if x + w > side {
            x = 0;
            y += shelf + TILE_GAP;
            shelf = 0;
        }
        if y + h > side {
            return None;
        }
        placed.insert(id, (x, y, w, h));
        x += w + TILE_GAP;
        shelf = shelf.max(h);
    }
    Some(placed)
}

fn pack_partial(side: u32, wanted: &[(u64, u32, u32)]) -> HashMap<u64, (u32, u32, u32, u32)> {
    let mut order: Vec<_> = wanted.iter().copied().enumerate().collect();
    order.sort_by(|(a_index, a), (b_index, b)| b.2.cmp(&a.2).then_with(|| a_index.cmp(b_index)));
    let mut placed = HashMap::with_capacity(wanted.len());
    let (mut x, mut y, mut shelf) = (0_u32, 0_u32, 0_u32);
    for (_, (id, w, h)) in order {
        if w > side || h > side {
            continue;
        }
        if x + w > side {
            x = 0;
            y += shelf + TILE_GAP;
            shelf = 0;
        }
        if y + h > side {
            break;
        }
        placed.insert(id, (x, y, w, h));
        x += w + TILE_GAP;
        shelf = shelf.max(h);
    }
    placed
}

fn schedule_draws(owed: &[(usize, bool)], budget: usize, cursor: usize) -> (Vec<usize>, usize) {
    let mut chosen: Vec<usize> = owed
        .iter()
        .filter(|(_, urgent)| *urgent)
        .map(|(index, _)| *index)
        .take(budget)
        .collect();
    let routine: Vec<usize> = owed
        .iter()
        .filter(|(_, urgent)| !*urgent)
        .map(|(index, _)| *index)
        .collect();
    let start = routine
        .iter()
        .position(|index| *index >= cursor)
        .unwrap_or(0);
    let mut next = cursor;
    for step in 0..routine.len() {
        if chosen.len() >= budget {
            break;
        }
        let index = routine[(start + step) % routine.len()];
        chosen.push(index);
        next = index + 1;
    }
    (chosen, next)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn scene_view_redraw_scheduling() {
        let budget = 4;
        let owed: Vec<(usize, bool)> = (0..10).map(|index| (index, false)).collect();
        let mut cursor = 0;
        let mut drawn = vec![0_u32; 10];
        for _ in 0..5 {
            let (chosen, next) = schedule_draws(&owed, budget, cursor);
            assert_eq!(chosen.len(), budget);
            for index in chosen {
                drawn[index] += 1;
            }
            cursor = next;
        }
        assert_eq!(drawn, vec![2; 10]);

        let mut owed: Vec<(usize, bool)> = (0..10).map(|index| (index, false)).collect();
        owed.push((10, true));
        let (chosen, next) = schedule_draws(&owed, 3, 7);
        assert_eq!(chosen, vec![10, 7, 8]);
        assert_eq!(next, 9);
        let (chosen, _) = schedule_draws(&owed[..10], 3, 9);
        assert_eq!(chosen, vec![9, 0, 1]);
        let urgent: Vec<(usize, bool)> = (0..6).map(|index| (index, true)).collect();
        let (chosen, _) = schedule_draws(&urgent, 4, 0);
        assert_eq!(chosen, vec![0, 1, 2, 3]);
    }

    fn overlaps(a: (u32, u32, u32, u32), b: (u32, u32, u32, u32)) -> bool {
        a.0 < b.0 + b.2 && b.0 < a.0 + a.2 && a.1 < b.1 + b.3 && b.1 < a.1 + a.3
    }

    #[test]
    fn packed_tiles_disjoint() {
        let wanted: Vec<_> = (0..36).map(|id| (id as u64, 108, 108)).collect();
        let placed = pack(1024, &wanted).expect("thirty-six 108px tiles fit a 1024 atlas");
        assert_eq!(placed.len(), 36);
        let rects: Vec<_> = placed.values().copied().collect();
        for (index, a) in rects.iter().enumerate() {
            assert!(
                a.0 + a.2 <= 1024 && a.1 + a.3 <= 1024,
                "{a:?} leaves the atlas"
            );
            for b in &rects[index + 1..] {
                assert!(!overlaps(*a, *b), "{a:?} and {b:?} share texels");
            }
        }
    }

    #[test]
    fn pack_overflow_returns_none() {
        let wanted: Vec<_> = (0..36).map(|id| (id as u64, 108, 108)).collect();
        assert!(pack(512, &wanted).is_none());
        assert!(pack(512, &[(1, 600, 32)]).is_none());
    }

    #[test]
    fn pack_places_tall_tiles_first() {
        let mixed = pack(256, &[(1, 100, 20), (2, 100, 200), (3, 100, 20)]).expect("fits");
        assert_eq!(mixed.len(), 3);
        let tall = mixed[&2];
        assert_eq!(
            (tall.0, tall.1),
            (0, 0),
            "the tallest starts the first shelf"
        );
    }
}
