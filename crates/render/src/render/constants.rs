pub(super) const SHADOW_CASCADES: usize = 6;
#[cfg(feature = "render-shadows")]
pub(crate) const FAR_CASCADE: usize = SHADOW_CASCADES - 1;

#[cfg(any(feature = "render-shadows", feature = "render-water"))]
pub(super) const CAMERA_NEAR: f32 = 0.014;
