use glam::Vec3;

use crate::app::static_batch::{PartRenderState, effective_part_alpha};
use crate::render::GpuMesh;

pub(super) fn apply_part_render_state(
    mesh: &mut GpuMesh,
    snapshot: &PartRenderState,
    tint: [f32; 3],
    surfaces: [u8; 6],
) {
    let alpha = effective_part_alpha(
        snapshot.material,
        snapshot.transparency,
        snapshot.reflectance,
    );
    mesh.set_color([tint[0], tint[1], tint[2], alpha]);
    mesh.set_material(snapshot.material, &snapshot.material_asset);
    mesh.set_material_variant(&snapshot.material_variant, snapshot.material);
    if let Some(surface) = &snapshot.surface {
        mesh.set_surface_appearance_slot(surface.material_slot);
    }
    mesh.set_cast_shadow(snapshot.cast_shadow);
    mesh.set_outside_gi(snapshot.body);
    mesh.static_shadow = casts_stationary_shadow(snapshot);
    mesh.set_render_layer(snapshot.render_layer);
    mesh.set_visibility_mask(snapshot.visibility_mask);
    mesh.set_reflectance(snapshot.reflectance);
    mesh.set_surface_types(surfaces);
}

pub(crate) fn casts_stationary_shadow(snapshot: &PartRenderState) -> bool {
    snapshot.anchored && snapshot.batchable && snapshot.posed.is_none()
}

pub(crate) fn decal_face_dimensions(face: u8, size: Vec3) -> Vec3 {
    match face {
        0 | 3 => Vec3::new(size.z, size.y, 1.0),
        1 | 4 => Vec3::new(size.x, size.z, 1.0),
        _ => Vec3::new(size.x, size.y, 1.0),
    }
}
