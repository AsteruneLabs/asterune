mod anti_aliasing;
mod bundle;
mod energy;
mod faint_translucency;
#[cfg(all(feature = "particles", feature = "render-gi"))]
mod first_frames;
#[cfg(feature = "render-post")]
mod fog_layer;
mod glow;
mod held_world;
mod highlight_on_top;
mod interface_only;
mod lightmaps;
mod materials;
#[cfg(feature = "render-water")]
mod ocean;
pub(super) mod render_graph;
#[cfg(feature = "render-post")]
mod screen_occlusion;
#[cfg(all(feature = "render-water", feature = "render-atmosphere"))]
mod seen_through;
#[cfg(feature = "shader-check")]
pub(super) mod shader_check;
mod shader_overrides;
#[cfg(feature = "render-shadows")]
mod shadows;
mod skinning;
#[cfg(all(feature = "render-gi", feature = "render-post"))]
mod smooth_gi;
mod still_meshes;
mod surface_shader;
mod temporal;
#[cfg(feature = "render-terrain")]
mod terrain;
mod view_picture;
#[cfg(feature = "render-atmosphere")]
mod volumetric_fog;

mod imported_material;
#[cfg(feature = "render-shadows")]
mod imported_scene;

pub(super) fn released_with(device: &wgpu::Device) -> std::sync::mpsc::Receiver<()> {
    let (held, released) = std::sync::mpsc::channel::<()>();
    device.set_device_lost_callback(move |_, _| {
        let _ = &held;
    });
    released
}
