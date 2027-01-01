use super::{PropMap, PropVal};
use crate::instance::InstanceId;
use crate::place::GuiUDim;

pub(super) fn get_blob<'a>(p: &'a PropMap, key: &str) -> Option<&'a [u8]> {
    match p.get(key)? {
        PropVal::Blob(bytes) => Some(&bytes[..]),
        _ => None,
    }
}

pub(super) fn get_string(p: &PropMap, key: &str) -> Option<String> {
    match p.get(key) {
        Some(PropVal::String(v)) => Some(v.clone()),
        Some(PropVal::Content(v)) => Some(v.clone()),
        _ => None,
    }
}

pub(super) fn get_content(p: &PropMap, key: &str) -> Option<String> {
    get_string(p, key)
}

pub(super) fn get_bool(p: &PropMap, key: &str) -> Option<bool> {
    match p.get(key) {
        Some(PropVal::Bool(v)) => Some(*v),
        _ => None,
    }
}

pub(super) fn get_i32(p: &PropMap, key: &str) -> Option<i32> {
    match p.get(key) {
        Some(PropVal::Int(v)) => Some(*v),
        _ => None,
    }
}

pub(super) fn clamped_token(p: &PropMap, key: &str, items: &[(&str, u32)]) -> u8 {
    let highest = items.iter().map(|(_, value)| *value).max().unwrap_or(0);
    get_u32(p, key).unwrap_or(0).min(highest) as u8
}

pub(super) fn get_u32(p: &PropMap, key: &str) -> Option<u32> {
    match p.get(key) {
        Some(PropVal::Token(v)) => Some(*v),
        Some(PropVal::Int(v)) => Some(*v as u32),
        _ => None,
    }
}

pub(super) fn get_f32(p: &PropMap, key: &str) -> Option<f32> {
    match p.get(key) {
        Some(PropVal::Float(v)) => Some(*v),
        Some(PropVal::Double(v)) => Some(*v as f32),
        Some(PropVal::Int(v)) => Some(*v as f32),
        _ => None,
    }
}

pub(super) fn get_f64(p: &PropMap, key: &str) -> Option<f64> {
    match p.get(key) {
        Some(PropVal::Double(v)) => Some(*v),
        Some(PropVal::Float(v)) => Some(*v as f64),
        Some(PropVal::Int(v)) => Some(f64::from(*v)),
        _ => None,
    }
}

pub(super) fn get_vector2(p: &PropMap, key: &str) -> Option<[f32; 2]> {
    match p.get(key) {
        Some(PropVal::Vector2(v)) => Some(*v),
        _ => None,
    }
}

pub(super) fn get_vector3(p: &PropMap, key: &str) -> Option<[f32; 3]> {
    match p.get(key) {
        Some(PropVal::Vector3(v) | PropVal::Color(v)) => Some(*v),
        _ => None,
    }
}

pub(super) fn get_color(p: &PropMap, key: &str) -> Option<[f32; 3]> {
    match p.get(key) {
        Some(PropVal::Color(v) | PropVal::Vector3(v)) => Some(*v),
        _ => None,
    }
}

pub(super) fn get_transform(p: &PropMap, key: &str) -> Option<([f32; 3], [f32; 4])> {
    match p.get(key) {
        Some(PropVal::Transform { position, rotation }) => Some((*position, *rotation)),
        _ => None,
    }
}

pub(super) fn get_ref(p: &PropMap, key: &str) -> Option<InstanceId> {
    match p.get(key) {
        Some(PropVal::Ref(v)) => *v,
        _ => None,
    }
}

pub(super) fn get_physical_properties(p: &PropMap, key: &str) -> Option<[f32; 5]> {
    match p.get(key) {
        Some(PropVal::PhysicalProperties(v)) => *v,
        _ => None,
    }
}

pub(super) fn udim2_prop(v: &[GuiUDim; 2]) -> PropVal {
    PropVal::UDim2 {
        x: (v[0].scale, v[0].offset),
        y: (v[1].scale, v[1].offset),
    }
}

pub(super) fn get_udim2(p: &PropMap, key: &str) -> [GuiUDim; 2] {
    match p.get(key) {
        Some(PropVal::UDim2 { x, y }) => [
            GuiUDim {
                scale: x.0,
                offset: x.1,
            },
            GuiUDim {
                scale: y.0,
                offset: y.1,
            },
        ],
        _ => {
            [GuiUDim {
                scale: 0.0,
                offset: 0,
            }; 2]
        }
    }
}
