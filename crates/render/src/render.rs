#[macro_use]
mod shaders;
mod block_compression;
pub mod builtin_shaders;
pub mod compressed;
mod constants;
mod depth;
mod editor_gizmo;
pub mod effects;
mod frame;
mod frame_stream;
mod geometry;
mod gfx;
pub mod graph;
pub mod window_edge;
pub use frame_stream::{FrameSink, StreamedFrame};
pub use gfx::DeviceLost;
pub use gfx::device::current_adapter;

pub const FACE_OUTLINED: u8 = 0;
pub const FACE_NO_OUTLINES: u8 = 10;
pub mod bind;
pub mod buffers;
mod glyph;
pub mod gpu_lease;
mod graph_shaders;
mod gui;
pub mod gui_images;
pub mod gui_input;
pub mod layout;
mod lighting;
mod materials;
mod mip_cache;
pub use self::mip_cache::BlockCache;
#[cfg(any(test, feature = "test-support"))]
pub use self::mip_cache::TEST_DIRECTORY as TEST_TEXTURE_DIRECTORY;
pub mod mip_chain;
mod modules;
mod multisample;
mod overlay;
mod view_pass;
pub use self::view_pass::{ViewPassFrame, ViewPassGroup, ViewPassMesh};
mod particles;
mod pipelines;
mod post;
mod probe_dots;
#[cfg(feature = "render-reflections")]
mod ray_tracing;
mod scene;
mod scene_view;
pub mod schedule;
mod sky;
mod small_copies;
pub use self::small_copies::SmallCopies;
mod staged_texture;
mod terrain;
mod translucency;
mod ui_gfx;
mod uniforms;
pub mod video_frames;
mod world_variants;
pub mod world_views;

#[cfg(test)]
mod tests;

pub use editor_gizmo::GizmoVertex;
#[cfg(any(test, feature = "test-support"))]
pub use gui::render_gui_to_rgba;
pub use gui::world_surfaces::WorldSurface;
pub use gui::{
    GuiComposition, GuiFocusRing, GuiInteraction, GuiQuad, GuiRenderData, GuiSceneView, GuiSurface,
    WorldLayerCamera, collect_world_billboards, collect_world_layer_layouts,
    collect_world_surfaces, reduced_motion, set_gui_clock, set_reduced_motion,
};
pub use overlay::{OverlayGrid, OverlayVertex};
pub use scene::BoundingSphere;
#[cfg(feature = "particles")]
pub use scene::Frustum;

pub use self::depth::{
    orthographic_reverse_z, perspective_infinite_reverse_z, perspective_reverse_z, unproject_ray,
};
pub use self::geometry::bundle::{
    STATIC_CELL_SIZE, StaticBatchGroup, StaticCellInput, StaticInstance, WorldRenderBundle,
};
pub use self::geometry::entity_meshes::EntityWorn;
pub use self::geometry::impostors::{ENTITY_IMPOSTOR_SLOTS, ImpostorInstance, impostor_extent};
pub use self::geometry::mesh::{
    Geometry, GpuMesh, MeshFigures, SURFACE_APPEARANCE, SURFACE_EMISSIVE, SURFACE_EMISSIVE_COLOR,
    SURFACE_EMISSIVE_MISSING, SURFACE_FILTER_CUTOUT, SURFACE_METALNESS, SURFACE_NORMAL,
    SURFACE_NORMAL_RG, SURFACE_OCCLUSION, SURFACE_ROUGHNESS, SurfaceBinding, local_bounding_sphere,
    texture_bytes,
};
pub use self::geometry::mesh_lod::{
    EntityLevel, LodIndices, LodLevel, LodState, MeshLods, RangeFade, entity_mesh_levels,
    lod_indices, lod_level, lod_reach, range_fade,
};
pub use self::geometry::skinning::{GpuSkinning, SkinnedMesh};
pub use self::gfx::Gfx;
pub use self::gfx::GpuResources;
pub use self::gfx::budgets::BudgetWatch;
#[cfg(all(feature = "xr", not(target_os = "android")))]
pub use self::gfx::device::device_request;
pub use self::gfx::gpu_scopes;
pub use self::gfx::gpu_timer::GpuPassTimings;
#[cfg(target_family = "wasm")]
pub use self::gfx::page_pipelines;
pub use self::gfx::pipeline_cache::{lower_priority, while_waiting};
pub use self::lighting::environment::{EnvironmentUniforms, environment_uniforms};
pub use self::lighting::environment_maps::environment_cube;
pub use self::lighting::light_probes::{
    ReflectionProbeDescription, UPDATE_BAKED as REFLECTION_UPDATE_BAKED, reflection_probes,
};
#[cfg(feature = "render-water")]
pub use self::terrain::ripples::{MOST_STIRS, STIR_REACH, Stir};
#[cfg(not(target_family = "wasm"))]
pub use self::ui_gfx::open_device_early;
#[cfg(target_family = "wasm")]
pub use self::ui_gfx::open_page_device;
pub use self::ui_gfx::{FullRenderer, UiGfx};
pub mod shader_reports;
pub use self::lighting::light_textures::{IesProfile, builtin_cookie, builtin_ies};
pub use self::lighting::light_tree::MAX_LOCAL_LIGHTS;
pub use self::lighting::local_lights::face_tangents;
pub use self::lighting::local_lights::{
    LightTextureKind, LightView, collect_local_lights, pack_local_lights,
};
pub use self::lighting::probes::bake::{BakeOutcome, BakeTargetKind, bake_request};
pub use self::lighting::probes::{ProbeVolumeDescription, light_probe_volumes};
pub use self::lighting::scenarios::ScenarioFader;
pub use self::lighting::scene::SceneLight;
pub use self::materials::decals::{
    DecalDescription, DecalImages, bundled_decal_layers, decal_layers_for, decal_projectors,
};
pub use self::materials::material_library::{
    MaterialPictures, installed_material_library, material_pictures,
};
pub use self::materials::material_variants::{
    MaterialVariantDescription, SurfaceAppearanceDescription, entity_surface, material_variants,
    surface_appearance_slot, surface_appearances,
};
pub use self::multisample::{
    ForgottenSampling, forget_sampling, restore_sampling, sample_count as scene_sample_count,
    sampling_is_current, scene_sampled_shader_for,
};
#[cfg(feature = "particles")]
pub use self::particles::gpu_particles::{
    GpuAttractor, GpuEmitterBook, GpuEmitterInput, GpuEmitterKey, GpuEmitterStyle,
    GpuParticleCollider, GpuParticleMesh, MAX_PARTICLE_COLLIDERS,
    SURFACE_POINTS as PARTICLE_SURFACE_POINTS, builtin_particle_texture, preset_style,
};
#[cfg(feature = "particles")]
pub use self::particles::operators::operator_index as particle_operator_index;
pub use self::particles::particle_batch::ParticleBatcher;
pub use self::particles::ribbons::{
    MAX_RIBBON_POINTS, RIBBON_PLAIN_TEXTURE, RibbonAnchor, RibbonFrame, RibbonInput, RibbonPoint,
    TrailSample, beam_in, beam_points, beam_points_along, trail_points,
};
pub use self::pipelines::{SKYBOX_MAX_SIZE, upload_mip_chain};
pub use self::post::color_lut::{ColorLut, builtin_lut};
pub use self::post::custom_effects::CustomEffectSpec;
pub use self::post::place_post::{PlacePostEffects, place_post_effects, project_sun_rays};
#[cfg(feature = "render-reflections")]
pub use self::post::planar_reflection::{MIRROR_REFLECTANCE, PlanarMirror};
pub use self::post::tonemap::Tonemapper;
pub use self::sky::atmosphere::sun_direction;
#[cfg(feature = "render-atmosphere")]
pub use self::sky::volumetric_fog::{
    GpuFogVolume, density_texture_key, fog_density_sources, fog_volumes,
};
pub use self::staged_texture::StagedTexture;
pub use self::terrain::overlays::{TerrainBrushOverlay, TerrainRegionOverlay};
pub use self::terrain::surface::TerrainScene;
pub use self::terrain::water_look::{caustic_strength, point_submerged, surface_height};
pub use self::uniforms::far_cascade_off;
pub use self::uniforms::{CameraUniforms, SkyUniforms, sky_ray_matrix};
pub fn material_library() -> asterune_core_types::materials::MaterialLibrary {
    crate::render::materials::material_library::discover_library()
}

pub fn debug_view_mode() -> u32 {
    use std::sync::OnceLock;
    static MODE: OnceLock<u32> = OnceLock::new();
    asterune_runtime::devtools::debug_view()
        .unwrap_or_else(|| *MODE.get_or_init(|| asterune_env::DEBUG_VIEW.parse().unwrap_or(0)))
}

pub fn debug_shader_mode() -> u32 {
    asterune_runtime::devtools::shader_view(debug_view_mode())
}
