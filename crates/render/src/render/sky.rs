pub(super) mod atmosphere;
#[cfg(feature = "render-atmosphere")]
pub(super) mod clouds;
pub(crate) mod fog_layer;
#[cfg(feature = "render-atmosphere")]
pub(super) mod volumetric_fog;
