#[cfg(feature = "render-water")]
use std::sync::Arc;

#[cfg(feature = "render-water")]
use asterune_core_types::terrain::water::WaterSurface;
#[cfg(feature = "render-water")]
use asterune_game_protocol::WaterLook;
#[cfg(feature = "render-water")]
use asterune_runtime::World;
#[cfg(feature = "render-water")]
use asterune_runtime::instance::object::{ComponentKind, WaterForm};

#[cfg(feature = "render-water")]
pub(crate) fn pool_looks(world: &World) -> impl Iterator<Item = (u64, WaterLook)> {
    let arena = world.instances();
    let ids = arena.builtin_ids(ComponentKind::Water);
    let ids: Vec<u64> = ids.iter().copied().collect();
    ids.into_iter().filter_map(move |id| {
        let water = arena.object(id)?.water()?;
        (water.enabled && water.form == WaterForm::Pool).then_some((id, water.look))
    })
}

#[cfg(feature = "render-water")]
pub(crate) type SheetId = (u64, bool);

#[cfg(feature = "render-water")]
pub(crate) struct WaterSheet<'a> {
    pub id: SheetId,
    pub version: u64,
    pub surface: &'a Arc<WaterSurface>,
    pub look: WaterLook,
}

const CAUSTIC_STRENGTH: f32 = 1.0;

#[cfg(feature = "render-water")]
pub(crate) const WATER_FLOW_SHARE: f32 = 0.2;
#[cfg(feature = "render-water")]
pub(crate) const WATER_FLOW_CYCLE: f32 = 6.0;

pub fn caustic_strength(density: f32) -> f32 {
    CAUSTIC_STRENGTH * (1.0 - density.clamp(0.0, 1.0)).sqrt()
}

pub fn surface_height(center: glam::Vec3, rotation: glam::Quat, size: glam::Vec3) -> f32 {
    let axes = glam::Mat3::from_quat(rotation);
    let half = size.abs() * 0.5;
    center.y
        + axes.x_axis.y.abs() * half.x
        + axes.y_axis.y.abs() * half.y
        + axes.z_axis.y.abs() * half.z
}

pub fn point_submerged(
    eye: glam::Vec3,
    center: glam::Vec3,
    rotation: glam::Quat,
    size: glam::Vec3,
    wave_margin: f32,
) -> bool {
    let local = rotation.inverse() * (eye - center);
    let half = size * 0.5;
    local.x.abs() <= half.x
        && local.z.abs() <= half.z
        && local.y >= -half.y
        && local.y <= half.y + wave_margin.max(0.0)
}
