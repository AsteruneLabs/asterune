use super::value::{get_blob, get_bool, get_f32, get_i32, get_string, get_transform, get_u32};
use super::{PropMap, PropVal};
use crate::instance::ClassId;
use crate::place::{Component, Record};

pub(super) fn decode(class: ClassId, p: &PropMap) -> Component {
    use ClassId::*;
    match class {
        Terrain => {
            let field = crate::instance::terrain::TerrainBytes(
                get_blob(p, "Ground")
                    .map(<[u8]>::to_vec)
                    .unwrap_or_default(),
            );
            Component::Terrain(crate::instance::TerrainRecord {
                field,
                palette: get_string(p, "Palette")
                    .and_then(|json| serde_json::from_str(&json).ok())
                    .unwrap_or_default(),
            })
        }
        Camera => {
            let (position, rotation) =
                get_transform(p, "Transform").unwrap_or(([0.0, 5.0, -12.0], [0.0, 0.0, 0.0, 1.0]));
            let (focus_position, focus_rotation) =
                get_transform(p, "Focus").unwrap_or(([0.0; 3], [0.0, 0.0, 0.0, 1.0]));
            Component::Camera(crate::instance::CameraComponent {
                position: position.into(),
                rotation: glam::Quat::from_array(rotation),
                focus_position: focus_position.into(),
                focus_rotation: glam::Quat::from_array(focus_rotation),
                field_of_view: get_f32(p, "FieldOfView").unwrap_or(70.0).clamp(1.0, 120.0),
                head_locked: get_bool(p, "HeadLocked").unwrap_or(true),
                view_distance: get_f32(p, "ViewDistance")
                    .filter(|value| value.is_finite() && *value > 0.0)
                    .unwrap_or(crate::instance::DEFAULT_VIEW_DISTANCE)
                    .clamp(
                        *crate::instance::VIEW_DISTANCE_RANGE.start(),
                        *crate::instance::VIEW_DISTANCE_RANGE.end(),
                    ),
                interpolation: None,
                projection_type: get_u32(p, "ProjectionType").unwrap_or(0).min(1) as u8,
                orthographic_size: get_f32(p, "OrthographicSize")
                    .filter(|size| size.is_finite() && *size > 0.0)
                    .unwrap_or(14.0),
                near_clip: get_f32(p, "NearClip")
                    .filter(|near| near.is_finite() && *near > 0.0)
                    .unwrap_or(crate::instance::DEFAULT_NEAR_CLIP),
                culling_mask: get_i32(p, "CullingMask").map_or(u32::MAX, |mask| mask as u32),
                channel_mask: get_i32(p, "ChannelMask").map_or(u32::MAX, |mask| mask as u32),
                default_blend_time: get_f32(p, "DefaultBlendTime")
                    .filter(|time| time.is_finite() && *time >= 0.0)
                    .unwrap_or(0.5),
                default_blend_style: get_u32(p, "DefaultBlendStyle")
                    .filter(|style| (1..=3).contains(style))
                    .unwrap_or(2) as u8,
                custom_projection: None,
                components: super::environment::components_from_props(p),
            })
        }
        _ => unreachable!("class routed to the scene property codec"),
    }
}

pub(super) fn encode(record: &Record, p: &mut PropMap) {
    match &record.component {
        Component::Terrain(t) => {
            p.insert("Ground", PropVal::Blob(t.field.0.as_slice().into()));
            if !t.palette.is_plain()
                && let Ok(json) = serde_json::to_string(&t.palette)
            {
                p.insert("Palette", PropVal::String(json));
            }
        }
        Component::Camera(v) => {
            super::environment::components_props(&v.components, p);
            p.insert(
                "Transform",
                PropVal::Transform {
                    position: v.position.to_array(),
                    rotation: v.rotation.to_array(),
                },
            );
            p.insert(
                "Focus",
                PropVal::Transform {
                    position: v.focus_position.to_array(),
                    rotation: v.focus_rotation.to_array(),
                },
            );
            p.insert("FieldOfView", PropVal::Float(v.field_of_view));
            p.insert("HeadLocked", PropVal::Bool(v.head_locked));
            p.insert("ViewDistance", PropVal::Float(v.view_distance));
            p.insert(
                "ProjectionType",
                PropVal::Token(u32::from(v.projection_type)),
            );
            p.insert("OrthographicSize", PropVal::Float(v.orthographic_size));
            p.insert("NearClip", PropVal::Float(v.near_clip));
            p.insert("CullingMask", PropVal::Int(v.culling_mask as i32));
            p.insert("ChannelMask", PropVal::Int(v.channel_mask as i32));
            p.insert("DefaultBlendTime", PropVal::Float(v.default_blend_time));
            p.insert(
                "DefaultBlendStyle",
                PropVal::Token(u32::from(v.default_blend_style)),
            );
        }
        _ => unreachable!("component routed to the scene property codec"),
    }
}
