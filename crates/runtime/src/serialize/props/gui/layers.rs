use super::super::value::{
    get_bool, get_f32, get_i32, get_ref, get_u32, get_udim2, get_vector2, get_vector3, udim2_prop,
};
use super::super::{PropMap, PropVal};
use crate::instance::ClassId;
use crate::place::{Component, Record};

pub(in super::super) fn decode(class: ClassId, p: &PropMap) -> Component {
    use ClassId::*;
    match class {
        ScreenGui | BillboardGui | SurfaceGui => Component::GuiLayer {
            components: super::components::records_from_props(p),
            display_order: get_i32(p, "DisplayOrder").unwrap_or(0),
            ignore_gui_inset: get_bool(p, "IgnoreGuiInset").unwrap_or(false),
            z_index_behavior: get_u32(p, "ZIndexBehavior").unwrap_or(1).min(1) as u8,
            distance_lower_limit: get_f32(p, "DistanceLowerLimit").unwrap_or(0.0),
            distance_upper_limit: get_f32(p, "DistanceUpperLimit").unwrap_or(0.0),
            extents_offset_world_space: get_vector3(p, "ExtentsOffsetWorldSpace")
                .unwrap_or([0.0; 3]),
            world_offset: get_vector3(p, "WorldOffset").unwrap_or([0.0; 3]),
            player_to_hide_from: get_ref(p, "PlayerToHideFrom"),
            kind: match class {
                BillboardGui => 1,
                SurfaceGui => 2,
                _ => 0,
            },
            enabled: get_bool(p, "Enabled").unwrap_or(true),
            active: get_bool(p, "Active").unwrap_or(class == SurfaceGui),
            always_on_top: get_bool(p, "AlwaysOnTop").unwrap_or(false),
            adornee: get_ref(p, "Adornee"),
            size: get_udim2(p, "Size"),
            view_offset: get_vector3(p, "ViewOffset").unwrap_or([0.0; 3]),
            extents_offset: get_vector3(p, "ExtentsOffset").unwrap_or([0.0; 3]),
            size_offset: get_vector2(p, "SizeOffset").unwrap_or([0.0; 2]),
            canvas_size: get_vector2(p, "CanvasSize").unwrap_or([800.0, 600.0]),
            sizing_mode: get_u32(p, "SizingMode").unwrap_or(0).min(1) as u8,
            pixels_per_metre: get_f32(p, "PixelsPerMeter")
                .filter(|value| value.is_finite() && *value > 0.0)
                .unwrap_or(crate::gui::DEFAULT_PIXELS_PER_METRE),
            face: get_u32(p, "Face").unwrap_or(5) as u8,
            light_influence: get_f32(p, "LightInfluence").unwrap_or(0.0).clamp(0.0, 1.0),
            brightness: get_f32(p, "Brightness").unwrap_or(1.0).max(0.0),
        },
        _ => unreachable!("class routed to the gui::layers property codec"),
    }
}

pub(in super::super) fn encode(record: &Record, p: &mut PropMap) {
    match &record.component {
        Component::GuiLayer {
            components,
            kind: _,
            enabled,
            active,
            always_on_top,
            adornee,
            size,
            view_offset,
            extents_offset,
            size_offset,
            canvas_size,
            sizing_mode,
            pixels_per_metre,
            face,
            light_influence,
            brightness,
            display_order,
            ignore_gui_inset,
            z_index_behavior,
            distance_lower_limit,
            distance_upper_limit,
            extents_offset_world_space,
            world_offset,
            player_to_hide_from,
        } => {
            super::components::records_props(components, p);
            p.insert("Enabled", PropVal::Bool(*enabled));
            if record.class == "ScreenGui" {
                p.insert("DisplayOrder", PropVal::Int(*display_order));
                p.insert("IgnoreGuiInset", PropVal::Bool(*ignore_gui_inset));
                p.insert(
                    "ZIndexBehavior",
                    PropVal::Token(u32::from(*z_index_behavior)),
                );
            }
            if record.class == "BillboardGui" {
                p.insert("DistanceLowerLimit", PropVal::Float(*distance_lower_limit));
                p.insert("DistanceUpperLimit", PropVal::Float(*distance_upper_limit));
                p.insert(
                    "ExtentsOffsetWorldSpace",
                    PropVal::Vector3(*extents_offset_world_space),
                );
                p.insert("WorldOffset", PropVal::Vector3(*world_offset));
                p.insert("PlayerToHideFrom", PropVal::Ref(*player_to_hide_from));
                p.insert("Adornee", PropVal::Ref(*adornee));
                p.insert("Size", udim2_prop(size));
                p.insert("ViewOffset", PropVal::Vector3(*view_offset));
                p.insert("ExtentsOffset", PropVal::Vector3(*extents_offset));
                p.insert("SizeOffset", PropVal::Vector2(*size_offset));
                p.insert("AlwaysOnTop", PropVal::Bool(*always_on_top));
                p.insert("Active", PropVal::Bool(*active));
            } else if record.class == "SurfaceGui" {
                p.insert("Adornee", PropVal::Ref(*adornee));
                p.insert("Active", PropVal::Bool(*active));
                p.insert("CanvasSize", PropVal::Vector2(*canvas_size));
                p.insert("Face", PropVal::Token(*face as u32));
                if *always_on_top {
                    p.insert("AlwaysOnTop", PropVal::Bool(true));
                }
                if *light_influence != 0.0 {
                    p.insert("LightInfluence", PropVal::Float(*light_influence));
                }
                if *brightness != 1.0 {
                    p.insert("Brightness", PropVal::Float(*brightness));
                }
                if *sizing_mode != 0 {
                    p.insert("SizingMode", PropVal::Token(u32::from(*sizing_mode)));
                }
                if *pixels_per_metre != crate::gui::DEFAULT_PIXELS_PER_METRE {
                    p.insert("PixelsPerMeter", PropVal::Float(*pixels_per_metre));
                }
            }
        }
        _ => unreachable!("component routed to the gui::layers property codec"),
    }
}
