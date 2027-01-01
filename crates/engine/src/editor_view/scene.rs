mod curve_marks;
pub use curve_marks::Course;
mod drawing;
mod handles;
pub mod look;
mod marks;
mod rig_marks;
mod rig_view;
pub use rig_view::{composition_guides, rig_preview_layer};
#[cfg(feature = "particles")]
mod particles;
mod people;
mod picking;
mod screen_gui;
pub use marks::PersonMark;
pub use screen_gui::GuiDrop;
mod selection;

use std::collections::{BTreeMap, HashMap, HashSet};
use std::rc::Rc;

use anyhow::{Context, Result, anyhow};
use asterune_game_core::datamodel::RuntimeContext;
use asterune_game_core::enums::MATERIAL_AIR;
use asterune_game_core::instance::object::Shape;
use asterune_game_core::instance::placement::Placement;
use asterune_game_core::instance::{ClassId, InstanceArena, InstanceId, InstanceNode};
use asterune_game_core::serialize::load_astx_numbered;
use asterune_game_core::{World, assets};
use glam::{Mat4, Quat, Vec3};

pub(crate) use super::camera::MAX_CAMERA_DISTANCE;
use super::camera::{EditorCamera, EditorViewPreset};
use super::gizmo::paint::Guide;
use super::gizmo::{GizmoHandle, GizmoTool};
use super::mesh_edit;
use super::overlay::{self, OverlayStyle};
use crate::color::srgb_to_linear;
use crate::mesh::{TrussStyle, Vertex, decal_face, sphere};
use crate::render::effects::{LocalLight, PostProcess};
use crate::render::{
    CameraUniforms, DecalDescription, EnvironmentUniforms, Geometry, Gfx, GpuMesh, GuiInteraction,
    MAX_LOCAL_LIGHTS, MaterialVariantDescription, OverlayVertex, PlacePostEffects,
    ProbeVolumeDescription, RIBBON_PLAIN_TEXTURE, ReflectionProbeDescription, RibbonInput,
    SkyUniforms, SurfaceAppearanceDescription, TerrainScene, Tonemapper, WorldLayerCamera,
    WorldSurface, sun_direction,
};
use crate::{app, mesh, render, settings};

pub(crate) const MARKER_RADIUS: f32 = 13.0;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum EditorAxis {
    X,
    Y,
    Z,
}

impl EditorAxis {
    pub fn index(self) -> usize {
        match self {
            Self::X => 0,
            Self::Y => 1,
            Self::Z => 2,
        }
    }

    fn vector(self) -> Vec3 {
        match self {
            Self::X => Vec3::X,
            Self::Y => Vec3::Y,
            Self::Z => Vec3::Z,
        }
    }
}

#[derive(Clone, Copy, Debug)]
pub struct SurfaceHit {
    pub part: Option<InstanceId>,
    pub point: Vec3,
    pub normal: Vec3,
}

#[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
enum EditorGeometryKey {
    Block([u8; 3]),
    Truss([i32; 3]),
    Primitive(u8),
    Baked(u64),
    Lightmapped(usize, usize),
}

type SharedNode = std::sync::Arc<InstanceNode>;

#[derive(Clone, Debug, Default, PartialEq)]
struct PartPictures {
    texture: String,
    surface: Option<app::SurfaceMapsRequest>,
}

pub(crate) struct EditorPart<'a> {
    pub(crate) id: InstanceId,
    pub(crate) position: Vec3,
    pub(crate) rotation: Quat,
    pub(crate) size: Vec3,
    pub(crate) shape: Shape,
    pub(crate) color: [f32; 4],
    pub(crate) transparency: f32,
    pub(crate) reflectance: f32,
    pub(crate) material: u8,
    pub(crate) material_asset: &'a str,
    pub(crate) material_variant: &'a str,
    pub(crate) texture: &'a str,
    pub(crate) anchored: bool,
    pub(crate) geometry: Option<&'a asterune_game_core::instance::GeometryComponent>,
    pub(crate) asset: Option<&'a asterune_game_core::instance::object::MeshAsset>,
}

impl<'a> EditorPart<'a> {
    pub(crate) fn of(world: &'a World, part: asterune_game_core::Drawable<'a>) -> Self {
        let look = part.renderable;
        Self {
            id: part.id,
            position: part.world.position,
            rotation: part.world.rotation,
            size: part.size(),
            shape: part.shape(),
            color: [look.color[0], look.color[1], look.color[2], 1.0],
            transparency: look.transparency,
            reflectance: look.reflectance,
            material: look.material,
            material_asset: look.material_asset(),
            material_variant: look.material_variant(),
            texture: look.texture(),
            anchored: world.is_fixed(part.id),
            geometry: part.mesh(),
            asset: world
                .object(part.id)
                .and_then(|object| object.geometry.as_ref())
                .and_then(|geometry| match &geometry.source {
                    asterune_game_core::instance::object::GeometrySource::Asset(asset) => {
                        Some(&**asset)
                    }
                    _ => None,
                }),
        }
    }

    pub(crate) fn all(world: &'a World) -> impl Iterator<Item = EditorPart<'a>> + 'a {
        world
            .drawables()
            .filter(|part| part.renderable.transparency < 0.999)
            .map(move |part| EditorPart::of(world, part))
    }
}

impl PartPictures {
    fn of(world: &World, part: &EditorPart, baked: bool) -> Self {
        Self {
            texture: if baked {
                part.texture.trim().to_owned()
            } else {
                String::new()
            },
            surface: app::part_surface_appearance(world, part.id),
        }
    }

    fn is_empty(&self) -> bool {
        self.texture.is_empty() && self.surface.is_none()
    }
}

struct MeshSource {
    id: InstanceId,
    pose: (Vec3, Quat),
    key: EditorGeometryKey,
    node: Option<SharedNode>,
    pictures: PartPictures,
    dressed: Dressed,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(super) enum Dressed {
    Loading,
    SmallCopies,
    Whole,
}

impl Dressed {
    fn new(pictures: &PartPictures) -> Self {
        if pictures.is_empty() {
            Self::Whole
        } else {
            Self::Loading
        }
    }

    fn in_small_copies(mesh: &mut GpuMesh, gfx: &Gfx, copies: &mut render::SmallCopies) -> Self {
        if mesh.wear_small_copies(gfx, copies) {
            Self::SmallCopies
        } else {
            Self::Loading
        }
    }
}

struct Ghost {
    offset: i32,
    boxes: Vec<(Vec3, Quat, Vec3)>,
}

const MOVING_FOR: f32 = 0.75;

fn local_class(class: ClassId) -> bool {
    matches!(
        class,
        ClassId::World
            | ClassId::Selection
            | ClassId::Shared
            | ClassId::Client
            | ClassId::Server
            | ClassId::Storage
            | ClassId::Object
            | ClassId::Folder
            | ClassId::Script
            | ClassId::ModuleScript
            | ClassId::RemoteEvent
            | ClassId::RemoteFunction
            | ClassId::BindableEvent
            | ClassId::BindableFunction
            | ClassId::Sound
            | ClassId::PointLight
            | ClassId::SpotLight
            | ClassId::SurfaceLight
            | ClassId::AreaLight
            | ClassId::ParticleEmitter
    )
}

fn local_edit(old: &InstanceArena, new: &InstanceArena) -> Option<Vec<(InstanceId, bool)>> {
    let differences = new.differences(old);
    let count =
        differences.written.len() + differences.only_here.len() + differences.only_there.len();
    if count > (new.len() / 4).max(64) {
        return None;
    }
    let local = |arena: &InstanceArena, id: InstanceId| {
        arena.get(id).is_none_or(|node| local_class(node.class))
    };
    let same_terrain_look = |id: InstanceId| match (old.get(id), new.get(id)) {
        (Some(was), Some(now)) => match (&was.component, &now.component) {
            (
                asterune_game_core::instance::InstanceComponent::Terrain(was_terrain),
                asterune_game_core::instance::InstanceComponent::Terrain(now_terrain),
            ) => {
                was.parent == now.parent
                    && was.name == now.name
                    && was_terrain.field.palette() == now_terrain.field.palette()
            }
            _ => false,
        },
        _ => false,
    };
    let all_local = differences
        .written
        .iter()
        .all(|id| (local(new, *id) && local(old, *id)) || same_terrain_look(*id))
        && differences.only_here.iter().all(|id| local(new, *id))
        && differences.only_there.iter().all(|id| local(old, *id));
    all_local.then(|| {
        let mut changed: Vec<(InstanceId, bool)> = differences
            .written
            .into_iter()
            .map(|id| {
                let below = match (old.get(id), new.get(id)) {
                    (Some(was), Some(now)) => {
                        was.parent != now.parent || old.object(id) != new.object(id)
                    }
                    _ => true,
                };
                (id, below)
            })
            .collect();
        changed.extend(differences.only_here.into_iter().map(|id| (id, true)));
        changed.extend(differences.only_there.into_iter().map(|id| (id, true)));
        changed
    })
}

pub struct EditorScene {
    meshes: Vec<GpuMesh>,
    course: Option<curve_marks::Course>,
    mesh_sources: Vec<MeshSource>,
    geometries: HashMap<EditorGeometryKey, std::rc::Weak<Geometry>>,
    pictures: Option<app::PartTextureStore>,
    covered: bool,
    entity_surfaces: app::EntitySurfaces,
    entity_worn: Option<(Vec<render::EntityWorn>, bool)>,
    pictures_seen: assets::AssetWatch,
    sky: std::cell::RefCell<Option<(app::sky::SkyState, app::asset_loader::AssetLoader)>>,
    #[cfg(feature = "render-atmosphere")]
    fog_textures: std::cell::RefCell<
        Option<(
            crate::fog_textures::FogDensityTextures,
            app::asset_loader::AssetLoader,
        )>,
    >,
    #[cfg(feature = "render-atmosphere")]
    fog_textures_pending: std::cell::Cell<bool>,
    sky_settings: std::cell::Cell<(u16, bool)>,
    #[cfg(feature = "particles")]
    particles: std::cell::RefCell<particles::EditorParticles>,
    world: Option<World>,
    waters_shown: (usize, u64),
    lighting: asterune_game_core::Lighting,
    environment: EnvironmentUniforms,
    scene_lighting: asterune_game_core::Lighting,
    scene_environment: EnvironmentUniforms,
    look: look::EditorLook,
    #[cfg(feature = "render-atmosphere")]
    fog_volumes: Vec<crate::render::GpuFogVolume>,
    reflection_probes: Vec<ReflectionProbeDescription>,
    light_probe_volumes: Vec<ProbeVolumeDescription>,
    lightmaps: Option<std::sync::Arc<asterune_game_core::baked_lighting::ProbeGridOrCube>>,
    scenario_weights: asterune_game_core::baked_lighting::ScenarioWeights,
    decals: Vec<DecalDescription>,
    material_variants: Vec<MaterialVariantDescription>,
    surface_appearances: Vec<SurfaceAppearanceDescription>,
    local_lights: Vec<(LocalLight, f32)>,
    light_loader: Option<app::asset_loader::AssetLoader>,
    lights_waiting: u32,
    elapsed_time: f32,
    moving: HashMap<InstanceId, f32>,
    moving_clock: f32,
    camera: EditorCamera,
    scene_radius: f32,
    grid: bool,
    markers: bool,
    marker_cache: std::cell::RefCell<Option<(u64, Vec<super::markers::Marker>)>>,
    tinted: std::cell::Cell<bool>,
    pointed_tints: std::cell::RefCell<Vec<InstanceId>>,
    part_index: Option<HashMap<InstanceId, usize>>,
    scene_bounds: Option<(Vec3, Vec3)>,
    guis: bool,
    gui_zoom: f32,
    gui_grid: f32,
    frame_uniforms: std::cell::RefCell<Option<(CameraUniforms, SkyUniforms)>>,
    screen_guis: std::cell::RefCell<screen_gui::ScreenGuiCache>,
    colliders: bool,
    points: bool,
    shown: marks::Shown,
    tree_hover: Option<(
        InstanceId,
        Option<asterune_game_core::instance::object::ComponentKind>,
    )>,
    marked: (Vec<InstanceId>, Vec<InstanceId>),
    people: Vec<marks::PersonMark>,
    people_meshes: Vec<GpuMesh>,
    people_drawn: Vec<(people::AvatarPose, [f32; 4], bool, u8)>,
    avatar_shapes: Option<people::AvatarShapes>,
    component_focus: Vec<(
        InstanceId,
        asterune_game_core::instance::object::ComponentKind,
    )>,
    style: OverlayStyle,
    lines: std::cell::RefCell<(Vec<OverlayVertex>, Vec<OverlayVertex>)>,
    hovered: Option<InstanceId>,
    selected: Vec<InstanceId>,
    selected_lookup: std::cell::OnceCell<HashSet<InstanceId>>,
    selected_parts_lookup: std::cell::OnceCell<HashSet<InstanceId>>,
    pilot: Option<rig_view::Pilot>,
    selected_parts: Vec<Vec<InstanceId>>,
    hovered_parts: Vec<InstanceId>,
    ghosts: Vec<Ghost>,
    paths: Vec<asterune_game_core::DocumentPath>,
    mesh_selection: Option<mesh_edit::MeshSelection>,
    entity_mark: Option<(Vec3, Quat, Vec3)>,
    mesh_style: mesh_edit::MeshOverlayStyle,
    decal_meshes: BTreeMap<InstanceId, GpuMesh>,
    decal_sources: HashMap<InstanceId, String>,
    decal_geometries: HashMap<(u8, u8), Rc<Geometry>>,
    entity_geometries: std::cell::RefCell<HashMap<(u8, u8), Rc<Geometry>>>,
    failed_decals: HashSet<String>,
    decals_seen: assets::AssetWatch,
    #[cfg(feature = "render-terrain")]
    terrain: TerrainScene,
    gizmo: Option<GizmoShow>,
    gizmo_hovered: Option<GizmoHandle>,
    gizmo_guide: Option<Guide>,
    revision: u64,
    mesh_stats_held: std::cell::RefCell<Option<(u64, Option<lods::MeshStats>)>>,
    render_view: u32,
    lods: lods::EditorLods,
    light_grid: std::cell::RefCell<(
        crate::render::effects::LightOccluderCache,
        crate::render::effects::LegacyLightGridScheduler,
    )>,
    grading: std::cell::RefCell<(Option<String>, bool)>,
    player_view: bool,
    visual_only: std::cell::RefCell<Option<(u64, Rc<Vec<InstanceId>>)>>,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct GizmoShow {
    pub tool: GizmoTool,
    pub local_axes: bool,
    pub held: Option<GizmoHandle>,
}

#[derive(Clone, Copy, Debug)]
pub struct TerrainHit {
    pub point: Vec3,
    pub normal: Vec3,
    pub material: u8,
    pub distance: f32,
    pub ground: bool,
}

impl Default for EditorScene {
    fn default() -> Self {
        Self::new()
    }
}

impl EditorScene {
    pub fn new() -> Self {
        Self {
            meshes: Vec::new(),
            mesh_sources: Vec::new(),
            geometries: HashMap::new(),
            pictures: None,
            covered: false,
            entity_surfaces: Default::default(),
            entity_worn: None,
            pictures_seen: assets::AssetWatch::new(),
            sky: Default::default(),
            #[cfg(feature = "render-atmosphere")]
            fog_textures: Default::default(),
            #[cfg(feature = "render-atmosphere")]
            fog_textures_pending: Default::default(),
            sky_settings: std::cell::Cell::new((3000, true)),
            #[cfg(feature = "particles")]
            particles: Default::default(),
            world: None,
            waters_shown: (0, 0),
            lighting: Default::default(),
            environment: Default::default(),
            scene_lighting: Default::default(),
            scene_environment: Default::default(),
            look: Default::default(),
            #[cfg(feature = "render-atmosphere")]
            fog_volumes: Vec::new(),
            reflection_probes: Vec::new(),
            light_probe_volumes: Vec::new(),
            lightmaps: None,
            scenario_weights: Default::default(),
            decals: Vec::new(),
            material_variants: Vec::new(),
            surface_appearances: Vec::new(),
            local_lights: Vec::new(),
            light_loader: None,
            lights_waiting: 0,
            elapsed_time: 0.0,
            moving: HashMap::new(),
            moving_clock: 0.0,
            camera: EditorCamera::new(),
            scene_radius: 16.0,
            grid: true,
            markers: true,
            marker_cache: Default::default(),
            tinted: Default::default(),
            pointed_tints: Default::default(),
            part_index: None,
            scene_bounds: None,
            guis: true,
            gui_zoom: 1.0,
            gui_grid: 0.0,
            frame_uniforms: Default::default(),
            screen_guis: Default::default(),
            colliders: false,
            points: false,
            shown: marks::Shown::default(),
            tree_hover: None,
            marked: (Vec::new(), Vec::new()),
            people: Vec::new(),
            people_meshes: Vec::new(),
            people_drawn: Vec::new(),
            avatar_shapes: None,
            component_focus: Vec::new(),
            style: OverlayStyle::default(),
            lines: Default::default(),
            hovered: None,
            course: None,
            selected: Vec::new(),
            selected_lookup: Default::default(),
            selected_parts_lookup: Default::default(),
            selected_parts: Vec::new(),
            hovered_parts: Vec::new(),
            ghosts: Vec::new(),
            paths: Vec::new(),
            mesh_selection: None,
            entity_mark: None,
            mesh_style: mesh_edit::MeshOverlayStyle::default(),
            decal_meshes: BTreeMap::new(),
            decal_sources: HashMap::new(),
            decal_geometries: HashMap::new(),
            entity_geometries: Default::default(),
            failed_decals: HashSet::new(),
            decals_seen: assets::AssetWatch::new(),
            #[cfg(feature = "render-terrain")]
            terrain: TerrainScene::new(),
            gizmo: None,
            gizmo_hovered: None,
            gizmo_guide: None,
            revision: 0,
            mesh_stats_held: std::cell::RefCell::new(None),
            render_view: 0,
            lods: Default::default(),
            light_grid: Default::default(),
            grading: Default::default(),
            player_view: false,
            pilot: None,
            visual_only: Default::default(),
        }
    }

    pub fn upload_again(&mut self, gfx: &Gfx) {
        self.meshes.clear();
        self.mesh_sources.clear();
        self.geometries.clear();
        self.pictures = None;
        self.pictures_seen = assets::AssetWatch::new();
        *self.sky.get_mut() = None;
        #[cfg(feature = "particles")]
        {
            *self.particles.get_mut() = Default::default();
        }
        self.light_loader = None;
        self.lights_waiting = 0;
        #[cfg(feature = "render-atmosphere")]
        {
            self.fog_textures = Default::default();
            self.fog_textures_pending.set(false);
        }
        self.people_meshes.clear();
        self.people_drawn.clear();
        self.avatar_shapes = None;
        self.decal_meshes.clear();
        self.decal_sources.clear();
        self.decal_geometries.clear();
        self.entity_geometries.get_mut().clear();
        self.failed_decals.clear();
        self.decals_seen = assets::AssetWatch::new();
        #[cfg(feature = "render-terrain")]
        self.terrain.clear();
        self.lods = Default::default();
        *self.screen_guis.get_mut() = Default::default();
        *self.frame_uniforms.get_mut() = None;
        *self.light_grid.get_mut() = Default::default();
        *self.grading.get_mut() = Default::default();
        self.tinted.set(false);
        self.pointed_tints.get_mut().clear();
        self.mesh_stats_held.get_mut().take();
        if let Some(world) = self.world.take() {
            self.rebuild_from_world(gfx, &world);
            self.world = Some(world);
        }
        self.revision += 1;
    }

    pub fn set_covered(&mut self, gfx: &mut Gfx, covered: bool) {
        if std::mem::replace(&mut self.covered, covered) == covered || !covered {
            return;
        }
        let mut copies = render::SmallCopies::new(gfx);
        for (source, mesh) in self.mesh_sources.iter_mut().zip(&mut self.meshes) {
            if !source.pictures.is_empty() {
                source.dressed = Dressed::in_small_copies(mesh, gfx, &mut copies);
            }
        }
        self.lods.wear_small_copies(gfx, &mut copies);
        copies.submit(gfx);
        self.entity_worn = None;
        gfx.dress_entity_meshes(&[]);
        self.pictures = None;
        gfx.forget_mesh_textures();
    }

    pub fn set_player_view(&mut self, on: bool) {
        self.player_view = on;
        self.follow_place_camera();
    }

    pub fn player_view(&self) -> bool {
        self.player_view
    }

    fn follow_place_camera(&mut self) {
        let degrees = self.player_view.then(|| self.place_field_of_view());
        self.camera.set_field_of_view_override(degrees);
    }

    fn place_camera(&self) -> Option<&asterune_game_core::instance::CameraComponent> {
        let world = self.world.as_ref()?;
        let camera = world.current_camera()?;
        match &world.node(camera)?.component {
            asterune_game_core::instance::InstanceComponent::Camera(camera) => Some(camera),
            _ => None,
        }
    }

    fn place_field_of_view(&self) -> f32 {
        self.place_camera()
            .map(|camera| camera.field_of_view)
            .filter(|degrees| degrees.is_finite())
            .map_or(70.0, |degrees| {
                let range = crate::camera::FIELD_OF_VIEW_DEGREES;
                degrees.clamp(*range.start(), *range.end())
            })
    }

    pub(crate) fn view_distance(&self) -> f32 {
        let editor = self
            .camera
            .feel()
            .far
            .unwrap_or(crate::editor_view::camera::EDITOR_VIEW_DISTANCE);
        if !self.player_view {
            return editor;
        }
        self.place_camera()
            .map(|camera| camera.view_distance)
            .filter(|distance| distance.is_finite() && *distance > 1.0)
            .unwrap_or(editor)
    }

    pub fn size(&self) -> (u32, u32) {
        self.camera.size()
    }

    pub fn set_size(&mut self, width: u32, height: u32) {
        self.camera.set_size(width, height);
    }

    pub fn camera_mut(&mut self) -> &mut EditorCamera {
        &mut self.camera
    }

    pub fn camera_ref(&self) -> &EditorCamera {
        &self.camera
    }

    pub fn has_document(&self) -> bool {
        self.world.is_some()
    }

    pub fn set_astx(&mut self, gfx: &Gfx, bytes: &[u8], ids: &[InstanceId]) -> Result<()> {
        let arena = load_astx_numbered(bytes, ids).map_err(|error| anyhow!(error))?;
        self.set_arena(gfx, arena)
    }

    pub fn set_scene(&mut self, gfx: &Gfx, scene: asterune_game_core::DocumentScene) -> Result<()> {
        self.set_arena(gfx, scene.arena)
    }

    fn set_arena(&mut self, gfx: &Gfx, arena: InstanceArena) -> Result<()> {
        let world = World::from_instance_arena(RuntimeContext::Studio, arena)
            .context("failed to create Studio edit world")?;
        self.set_world(gfx, world);
        Ok(())
    }

    #[cfg(test)]
    pub(crate) fn put_world(&mut self, world: World) {
        self.world = Some(world);
    }

    pub fn set_world(&mut self, gfx: &Gfx, world: World) {
        let changed = self.world.as_ref().and_then(|old| {
            let same_bake = match (old.lightmap_bake(), world.lightmap_bake()) {
                (Some(a), Some(b)) => std::sync::Arc::ptr_eq(&a, &b),
                (None, None) => true,
                _ => false,
            };
            same_bake
                .then(|| local_edit(old.instances(), world.instances()))
                .flatten()
        });
        self.put_world_changed(gfx, world, changed);
    }

    fn put_world_changed(
        &mut self,
        gfx: &Gfx,
        mut world: World,
        changed: Option<Vec<(InstanceId, bool)>>,
    ) {
        let moving = std::mem::take(&mut self.moving);
        if let Some(mut old) = self.world.take() {
            if let (Some(kept), Some(fresh)) = (old.terrain_mut(), world.terrain_mut()) {
                let mut field = std::mem::take(&mut kept.field);
                field.adopt(&fresh.field);
                fresh.field = field;
                world.adopt_ground(&mut old);
            }
            world.adopt_physics_scene(&mut old);
            if let Some(changed) = &changed {
                self.light_grid
                    .get_mut()
                    .0
                    .carry_over(&old, &world, changed);
            }
            std::mem::swap(world.entities_mut(), old.entities_mut());
            world.entities_mut().adopt_tree();
        }
        world.run_entity_phase(
            asterune_game_core::system_phase::SystemPhase::BeforeSimulation,
            0.0,
        );
        self.marker_cache.get_mut().take();
        self.visual_only.get_mut().take();
        self.revision += 1;
        match changed {
            Some(changed) => self.rebuild_changed(gfx, &world, &changed),
            None => {
                world.instances().prepare_viewport_meshes();
                self.rebuild_from_world(gfx, &world)
            }
        }
        self.selected.retain(|id| world.node(*id).is_some());
        self.selected_lookup.take();
        self.world = Some(world);
        self.refresh_members();
        self.follow_place_camera();
        self.moving = moving;
        self.mark_moving();
    }

    pub fn set_ghosts(&mut self, ghosts: Vec<asterune_game_core::DocumentGhost>) {
        if ghosts.is_empty() && self.ghosts.is_empty() {
            return;
        }
        self.ghosts = ghosts
            .into_iter()
            .map(|ghost| Ghost {
                offset: ghost.offset,
                boxes: ghost
                    .parts
                    .into_iter()
                    .map(|part| (part.position, part.rotation, part.size))
                    .collect(),
            })
            .collect();
    }

    pub fn set_paths(&mut self, paths: Vec<asterune_game_core::DocumentPath>) {
        self.paths = paths;
    }

    #[cfg_attr(not(test), allow(dead_code))]
    pub fn ghost_counts(&self) -> (usize, usize) {
        (
            self.ghosts.len(),
            self.ghosts.iter().map(|ghost| ghost.boxes.len()).sum(),
        )
    }

    pub fn update_transforms(
        &mut self,
        gfx: &Gfx,
        transforms: Vec<asterune_game_core::DocumentTransform>,
    ) {
        if transforms.is_empty() {
            return;
        }
        let Some(mut world) = self.world.take() else {
            return;
        };
        let still_at = self.moving_clock + MOVING_FOR;
        let changed: Vec<(InstanceId, bool)> = transforms
            .iter()
            .map(|transform| (transform.id, true))
            .collect();
        for transform in transforms {
            if let Some(node) = world.node_mut(transform.id) {
                if let Some(component) = transform.component {
                    node.component = component;
                    continue;
                }
                asterune_game_core::instance::placement::set_stored_placement(
                    &mut node.component,
                    &Placement {
                        position: transform.position,
                        rotation: transform.rotation,
                        size: Some(transform.size),
                    },
                );
                self.moving.insert(transform.id, still_at);
            }
        }
        let local = changed.iter().all(|(id, _)| {
            world
                .instances()
                .get(*id)
                .is_none_or(|node| local_class(node.class))
        });
        self.put_world_changed(gfx, world, local.then_some(changed));
        self.mark_moving();
    }

    fn mark_moving(&mut self) {
        if self.moving.is_empty() {
            return;
        }
        for (source, mesh) in self.mesh_sources.iter().zip(self.meshes.iter_mut()) {
            if self.moving.contains_key(&source.id) {
                mesh.static_shadow = false;
            }
        }
    }

    fn settle_moving(&mut self) -> bool {
        if self.moving.is_empty() {
            return false;
        }
        let now = self.moving_clock;
        let before = self.moving.len();
        self.moving.retain(|_, until| *until > now);
        if self.moving.len() == before {
            return false;
        }
        let Some(world) = self.world.as_ref() else {
            self.moving.clear();
            return true;
        };
        for (source, mesh) in self.mesh_sources.iter().zip(self.meshes.iter_mut()) {
            if !self.moving.contains_key(&source.id) && !mesh.static_shadow {
                mesh.static_shadow = world.is_fixed(source.id);
            }
        }
        true
    }

    pub fn light_probe_volumes(&self) -> &[ProbeVolumeDescription] {
        &self.light_probe_volumes
    }

    pub fn reflection_probes(&self) -> &[ReflectionProbeDescription] {
        &self.reflection_probes
    }

    pub fn sync_entities(&self, gfx: &mut Gfx) {
        let Some(world) = self.world.as_ref() else {
            return;
        };
        let entities = world.entities();
        let mut cache = self.entity_geometries.borrow_mut();
        for (_, asset) in entities.meshes().iter() {
            for (shape, _) in asset.part_shapes() {
                for lod in 0..if shape == Shape::Ball { 2u8 } else { 1 } {
                    cache.entry((shape as u8, lod)).or_insert_with(|| {
                        let (vertices, indices) = match (shape, lod) {
                            (Shape::Ball, 1) => sphere(8, 6),
                            _ => shape_geometry(shape),
                        };
                        Geometry::new(gfx, &vertices, &indices)
                    });
                }
            }
        }
        let wanted = gfx.entity_meshes_stale(entities);
        let meshes: HashMap<(u64, bool), Vec<crate::render::EntityLevel>> = entities
            .meshes()
            .iter()
            .take(if wanted { usize::MAX } else { 0 })
            .flat_map(|(_, asset)| {
                (0..asset.part_shapes().len()).filter_map(|index| {
                    let pictured = asset.part_worn(index).is_some();
                    Some((asset.part_geometry(index)?.clone(), pictured))
                })
            })
            .map(|(mesh, pictured)| {
                (
                    (mesh.baked.key, pictured),
                    crate::render::entity_mesh_levels(gfx, &mesh.baked, pictured),
                )
            })
            .collect();
        gfx.sync_entity_meshes(entities, None, |asset, part| {
            if let Some(mesh) = asset.part_geometry(part)
                && let Some(levels) = meshes.get(&(mesh.baked.key, asset.part_worn(part).is_some()))
            {
                return levels.clone();
            }
            let shape = asset.part_shapes()[part].0;
            let levels = if shape == Shape::Ball { 2 } else { 1 };
            (0..levels)
                .map(|lod| Rc::clone(&cache[&(shape as u8, lod)]).into())
                .collect()
        });
        if let Some((worn, _)) = &self.entity_worn {
            gfx.dress_entity_meshes(worn);
        }
    }

    pub fn world(&self) -> Option<&World> {
        self.world.as_ref()
    }

    pub fn set_render_view(&mut self, view: u32) {
        self.render_view = view;
    }

    pub fn view_mode(&self) -> u32 {
        if self.render_view != 0 {
            self.render_view
        } else {
            render::debug_view_mode()
        }
    }

    pub fn revision(&self) -> u64 {
        self.revision
    }

    pub fn terrain(&self) -> Option<&TerrainScene> {
        #[cfg(feature = "render-terrain")]
        {
            Some(&self.terrain)
        }
        #[cfg(not(feature = "render-terrain"))]
        None
    }

    pub fn terrain_mut(&mut self) -> Option<&mut TerrainScene> {
        #[cfg(feature = "render-terrain")]
        {
            Some(&mut self.terrain)
        }
        #[cfg(not(feature = "render-terrain"))]
        None
    }

    pub fn terrain_meshing(&self) -> bool {
        #[cfg(feature = "render-terrain")]
        {
            self.terrain.meshing()
        }
        #[cfg(not(feature = "render-terrain"))]
        false
    }

    fn sync_waters(&mut self) -> bool {
        let Some(world) = self.world.as_mut() else {
            return false;
        };
        world.sync_waters(world.clock(), f32::INFINITY);
        let waters = world.waters();
        let newest = waters.bodies().map(|body| body.version).max();
        let shown = (waters.bodies().count(), newest.unwrap_or(0));
        let settling = waters.is_settling();
        std::mem::replace(&mut self.waters_shown, shown) != shown || settling
    }

    #[cfg_attr(not(feature = "render-terrain"), allow(unused_variables))]
    pub fn sync_terrain(&mut self, gfx: &Gfx, dt: f32) -> bool {
        let waters = self.sync_waters();
        #[cfg(feature = "render-terrain")]
        {
            self.terrain.advance(dt);
            let eye = self.camera.eye();
            let terrain = self.world.as_ref().and_then(World::terrain);
            self.terrain.sync(gfx, terrain, eye) || waters
        }
        #[cfg(not(feature = "render-terrain"))]
        waters
    }

    pub fn apply_terrain(&mut self, delta: asterune_game_core::DocumentTerrain) {
        let Some(terrain) = self.world.as_mut().and_then(World::terrain_mut) else {
            return;
        };
        terrain.field.follow(&delta.field, &delta.changes);
    }

    pub fn meshes(&self) -> impl Iterator<Item = &GpuMesh> {
        self.meshes
            .iter()
            .chain(self.far_meshes())
            .chain(self.decal_meshes.values())
            .chain(self.people_meshes.iter())
    }

    pub fn orbit(&mut self, delta_x: f32, delta_y: f32) {
        self.camera.orbit(delta_x, delta_y);
    }

    pub fn look(&mut self, delta_x: f32, delta_y: f32) {
        self.camera.look(delta_x, delta_y);
    }

    pub fn pan(&mut self, delta_x: f32, delta_y: f32) {
        self.camera.pan(delta_x, delta_y);
    }

    pub fn zoom(&mut self, wheel_delta: f32) {
        self.camera.zoom(wheel_delta);
    }

    pub fn zoom_at(&mut self, wheel_delta: f32, x: f32, y: f32) {
        if !self.camera.feel().zoom_to_pointer {
            self.camera.zoom(wheel_delta);
            return;
        }
        match self
            .surface_point(x, y)
            .or_else(|| self.camera.focus_plane_point(x, y))
        {
            Some(anchor) => self.camera.zoom_towards(wheel_delta, anchor),
            None => self.camera.zoom(wheel_delta),
        }
    }

    pub fn advance(&mut self, dt: f32) -> bool {
        self.moving_clock += dt;
        let settled = self.settle_moving();
        self.camera.advance(dt) | settled | !self.moving.is_empty()
    }

    pub fn look_at(&mut self, eye: Vec3, focus: Vec3) {
        self.camera.look_at(eye, focus, true);
    }

    pub fn frame_selected(&mut self) -> bool {
        if self.world.is_none() {
            return false;
        }
        let Some([minimum, maximum]) = self.selection_bounds() else {
            const NEAR: f32 = 2.0;
            let Some(at) = self.primary_anchor() else {
                return false;
            };
            self.camera.frame_sphere(at, NEAR);
            self.rise_from_ground(at);
            return true;
        };
        let radius = ((maximum - minimum) * 0.5).length().max(0.1);
        let centre = (minimum + maximum) * 0.5;
        self.camera.frame_sphere(centre, radius);
        self.rise_from_ground(centre.with_y(maximum.y));
        true
    }

    fn rise_from_ground(&mut self, top: Vec3) {
        const CLEAR: f32 = 0.3;
        let Some(ground) = self.world.as_ref().and_then(World::ground) else {
            return;
        };
        let over = |at: Vec3| !ground.floors(at.x, at.z, at.y, f32::MAX).is_empty();
        if !over(top + Vec3::Y * CLEAR) {
            self.camera.rise(|eye| over(eye - Vec3::Y * CLEAR));
        }
    }

    pub fn frame_all(&mut self) -> bool {
        let Some(world) = self.world.as_ref() else {
            return false;
        };
        let mut minimum = Vec3::splat(f32::INFINITY);
        let mut maximum = Vec3::splat(f32::NEG_INFINITY);
        for part in world.drawables() {
            let half = part.size().abs() * 0.5;
            minimum = minimum.min(part.world.position - half);
            maximum = maximum.max(part.world.position + half);
        }
        if let Some((low, high)) = world.ground().and_then(|ground| ground.extents()) {
            minimum = minimum.min(low);
            maximum = maximum.max(high);
        }
        if !minimum.is_finite() || !maximum.is_finite() {
            return false;
        }
        let radius = ((maximum - minimum) * 0.5).length().max(0.1);
        self.camera.frame_sphere((minimum + maximum) * 0.5, radius);
        true
    }

    pub fn frame_opened(&mut self) {
        const SPAWN_POINT: &str = "SpawnPoint";
        const DISTANCE: f32 = 24.0;
        const CLEAR: f32 = 2.0;
        let land = self.world.as_ref().and_then(|world| {
            let ground = world.ground()?;
            ground.extents()?;
            Some((world, ground))
        });
        let Some((world, ground)) = land else {
            self.frame_all();
            return;
        };
        let arena = world.instances();
        let start = arena
            .component_key(SPAWN_POINT)
            .into_iter()
            .flat_map(|key| arena.component_instances(key))
            .find_map(|point| world.stand_on(point));
        let (focus, yaw) = start.map_or((Vec3::Y * 0.5, self.camera.yaw()), |(feet, yaw)| {
            (feet, yaw + std::f32::consts::PI)
        });
        self.camera.place(focus, DISTANCE, yaw, 0.3);
        self.camera.rise(|eye| {
            let foot = eye.y - CLEAR;
            !ground.floors(eye.x, eye.z, foot, f32::MAX).is_empty()
        });
    }

    pub fn frame_terrain(&mut self, minimum: Vec3, maximum: Vec3, sides: [f32; 2]) {
        const LOOKS: usize = 32;
        let ground = self.world.as_ref().and_then(World::ground);
        let top = |x: f32, z: f32| {
            let floors = ground.as_ref()?.floors(x, z, minimum.y, maximum.y + 1.0);
            Some(floors.last()?.height)
        };
        let within = |inner: Vec3, outer: Vec3| inner.x < outer.x + 1.0 && inner.z < outer.z + 1.0;
        let whole = ground
            .as_ref()
            .and_then(|ground| ground.extents())
            .is_some_and(|(low, high)| within(minimum, low) && within(high, maximum));
        let highest = if whole { minimum.y } else { maximum.y };
        let mut places = Vec::new();
        for x in [minimum.x, maximum.x] {
            for z in [minimum.z, maximum.z] {
                places.extend([minimum.y, highest].map(|y| Vec3::new(x, y, z)));
            }
        }
        if whole {
            let step = (maximum - minimum) / LOOKS as f32;
            for at in 0..(LOOKS + 1) * (LOOKS + 1) {
                let (across, along) = (at % (LOOKS + 1), at / (LOOKS + 1));
                let x = minimum.x + step.x * across as f32;
                let z = minimum.z + step.z * along as f32;
                places.extend(top(x, z).map(|height| Vec3::new(x, height, z)));
            }
        }
        let centre = (minimum + maximum) * 0.5;
        let height = top(centre.x, centre.z).unwrap_or(centre.y);
        self.camera
            .frame_land(&places, centre.with_y(height), sides);
    }

    /// Looks down at one spot of the land.
    pub fn frame_spot(&mut self, x: f32, z: f32) {
        let ground = self.world.as_ref().and_then(World::ground);
        let height = ground
            .and_then(|ground| {
                let floors = ground.floors(x, z, f32::MIN, f32::MAX);
                floors.last().map(|floor| floor.height)
            })
            .unwrap_or(self.camera.focus().y);
        self.camera.frame_spot(Vec3::new(x, height, z));
    }

    pub fn set_view_preset(&mut self, preset: EditorViewPreset) {
        self.camera.set_view_preset(preset);
    }
}
fn box_entry(origin: Vec3, direction: Vec3, minimum: Vec3, maximum: Vec3) -> Option<f32> {
    const TOUCHING: f32 = 2.8e-5;
    let mut enter = f32::NEG_INFINITY;
    let mut exit = f32::INFINITY;
    for axis in 0..3 {
        let along = direction[axis];
        if along.abs() < 1e-6 {
            if origin[axis] < minimum[axis] || origin[axis] > maximum[axis] {
                return None;
            }
            continue;
        }
        let first = (minimum[axis] - origin[axis]) / along;
        let second = (maximum[axis] - origin[axis]) / along;
        enter = enter.max(first.min(second));
        exit = exit.min(first.max(second));
        if enter > exit {
            return None;
        }
    }
    if exit < 0.0 || enter < -TOUCHING {
        return None;
    }
    Some(enter.max(0.0))
}

fn axis_drag_metres(screen_axis: [f32; 2], pointer_delta: [f32; 2]) -> Option<f32> {
    let screen_axis = Vec3::new(screen_axis[0], screen_axis[1], 0.0);
    let pixels_per_metre = screen_axis.length();
    if pixels_per_metre <= 0.001 {
        return None;
    }
    let pointer = Vec3::new(pointer_delta[0], pointer_delta[1], 0.0);
    Some(pointer.dot(screen_axis / pixels_per_metre) / pixels_per_metre)
}

fn shape_geometry(shape: Shape) -> (Vec<Vertex>, Vec<u32>) {
    crate::lightmaps::shape_mesh(shape)
}

fn effective_part_alpha(material: u8, transparency: f32, reflectance: f32) -> f32 {
    let reflected = reflectance.clamp(0.0, 1.0) * 0.8;
    let effective_transparency = if material == 0 {
        transparency * (1.0 - reflected)
    } else {
        transparency
    };
    1.0 - effective_transparency
}

fn shadow_view_projection(center: Vec3, radius: f32, sun: Vec3) -> Mat4 {
    let extent = radius.max(32.0);
    let light_eye = center + sun.normalize_or(Vec3::Y) * extent * 2.0;
    glam::camera::rh::proj::directx::orthographic(
        -extent,
        extent,
        -extent,
        extent,
        0.1,
        extent * 6.0,
    ) * glam::camera::rh::view::look_at_mat4(light_eye, center, Vec3::Y)
}

mod lods;
#[cfg(test)]
mod lods_tests;
#[cfg(test)]
mod tests;
#[cfg(test)]
mod view_mode_tests;
#[cfg(test)]
mod viewport_menu_tests;
