use crate::instance::ClassId;
use crate::reflection::registry::descriptors::{MemberDescriptor, declared};

pub(super) fn add_members_world(id: ClassId, members: &mut Vec<MemberDescriptor>) {
    use ClassId::*;
    if id == Camera {
        let view = crate::world_api::camera_view_reflection(id);
        let control = crate::world_api::camera_control_reflection(id);
        let queries = crate::world_api::camera_queries_reflection(id);
        let placement = crate::world_api::camera_placement_reflection(id);
        let projection = crate::world_api::camera_projection_reflection(id);
        let projection_queries = crate::world_api::camera_projection_queries_reflection(id);
        members.extend([
            declared(&placement, "Transform"),
            declared(&view, "Focus"),
            declared(&view, "FieldOfView"),
            declared(&view, "HeadLocked"),
            declared(&view, "ViewDistance"),
            declared(&projection_queries, "ViewportSize"),
            declared(&projection, "ProjectionType"),
            declared(&projection, "OrthographicSize"),
            declared(&projection, "NearClip"),
            declared(&projection, "CullingMask"),
            declared(&queries, "GetRenderTransform"),
            declared(&projection_queries, "WorldToViewportPoint"),
            declared(&projection_queries, "WorldToScreenPoint"),
            declared(&projection_queries, "ViewportPointToRay"),
            declared(&projection, "SetProjectionMatrix"),
            declared(&projection_queries, "GetProjectionMatrix"),
            declared(&projection_queries, "ScreenPointToRay"),
            declared(&control, "SetRoll"),
            declared(&control, "ChannelMask"),
            declared(&control, "DefaultBlendTime"),
            declared(&control, "DefaultBlendStyle"),
            declared(&projection_queries, "LiveRig"),
            declared(&queries, "GetRoll"),
            declared(&control, "Interpolate"),
            declared(&control, "StopInterpolation"),
            declared(&control, "GenerateImpulse"),
            declared(
                &crate::world_api::camera_signals_reflection(id),
                "InterpolationFinished",
            ),
        ]);
    }
    if id == Object {
        members.extend(crate::world_api::object_frame_reflection(id));
        members.extend(crate::world_api::object_group_reflection(id));
        members.extend(crate::world_api::object_extent_reflection(id));
        members.extend(crate::world_api::object_contact_reflection(id));
        members.extend(crate::world_api::object_rig_reflection(id));
        members.extend(crate::world_api::object_curve_reflection(id));
        members.extend(crate::world_api::object_curve_edit_reflection(id));
        members.extend(crate::world_api::object_destructible_reflection(id));
    }
    if id.is_a("FaceInstance") {
        let look = crate::world_api::face_instance_look_reflection(id);
        let face = crate::world_api::decal_face_reflection(id);
        let tiling = crate::world_api::decal_tiling_reflection(id);
        members.extend([
            declared(&look, "Texture"),
            declared(&face, "Face"),
            declared(&look, "Transparency"),
            declared(&tiling, "Tiled"),
            declared(&tiling, "MetersPerTileU"),
            declared(&tiling, "MetersPerTileV"),
        ]);
    }
    if id == MaterialVariant {
        let look = crate::world_api::material_variant_look_reflection(id);
        let shader = crate::world_api::material_variant_shader_reflection(id);
        let state = crate::world_api::material_variant_shader_state_reflection(id);
        members.extend([
            declared(&look, "BaseMaterial"),
            declared(&look, "MaterialAsset"),
            declared(&look, "MetersPerTile"),
            declared(&shader, "Shader"),
            declared(&shader, "SurfaceShader"),
            declared(&state, "SurfaceShaderError"),
            declared(&state, "ShaderParameters"),
            declared(&shader, "SetShaderParameter"),
            declared(&state, "GetShaderParameter"),
            declared(&look, "ParallaxDepth"),
            declared(&look, "TilingBreak"),
        ]);
        members.extend(crate::world_api::material_variant_channels_reflection(id));
    }
}
