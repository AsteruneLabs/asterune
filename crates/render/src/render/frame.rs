pub(super) mod draw;
pub(crate) mod held_world;
#[cfg(feature = "render-post")]
mod lens;
pub(crate) mod passes;
#[cfg(feature = "render-shadows")]
mod shadows;
pub(crate) mod submitter;
pub(super) mod targets;
pub(crate) mod viewmodel_depth;
#[cfg(all(feature = "xr", not(target_os = "android")))]
pub(super) mod visibility;

#[cfg(not(all(feature = "xr", not(target_os = "android"))))]
impl crate::render::Gfx {
    pub(crate) fn has_hidden_area(&self) -> bool {
        false
    }

    pub(super) fn draw_hidden_area(&self, _encoder: &mut wgpu::CommandEncoder) {}
}
