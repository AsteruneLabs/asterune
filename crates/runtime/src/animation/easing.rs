pub use crate::enums::{POSE_EASING_DIRECTIONS, POSE_EASING_STYLES};

pub const MAX_POSE_EASING_STYLE: u8 = 4;
pub const MAX_POSE_EASING_DIRECTION: u8 = 2;

pub fn pose_easing_style_name(value: u8) -> &'static str {
    POSE_EASING_STYLES
        .iter()
        .find(|(_, candidate)| *candidate == u32::from(value))
        .map_or("Linear", |(name, _)| *name)
}

pub fn pose_easing_direction_name(value: u8) -> &'static str {
    POSE_EASING_DIRECTIONS
        .iter()
        .find(|(_, candidate)| *candidate == u32::from(value))
        .map_or("Out", |(name, _)| *name)
}

pub fn pose_easing_style_value(name: &str) -> Option<u8> {
    POSE_EASING_STYLES
        .iter()
        .find(|(candidate, _)| candidate.eq_ignore_ascii_case(name))
        .map(|(_, value)| *value as u8)
}

pub fn pose_easing_direction_value(name: &str) -> Option<u8> {
    POSE_EASING_DIRECTIONS
        .iter()
        .find(|(candidate, _)| candidate.eq_ignore_ascii_case(name))
        .map(|(_, value)| *value as u8)
}

pub(crate) fn bounce_out(t: f32) -> f32 {
    if t < 1.0 / 2.75 {
        7.5625 * t * t
    } else if t < 2.0 / 2.75 {
        let t = t - 1.5 / 2.75;
        7.5625 * t * t + 0.75
    } else if t < 2.5 / 2.75 {
        let t = t - 2.25 / 2.75;
        7.5625 * t * t + 0.9375
    } else {
        let t = t - 2.625 / 2.75;
        7.5625 * t * t + 0.984375
    }
}

fn elastic_out(t: f32) -> f32 {
    if t <= 0.0 {
        return 0.0;
    }
    if t >= 1.0 {
        return 1.0;
    }
    let period = 0.3_f32;
    let two_pi = std::f32::consts::TAU;
    2.0_f32.powf(-10.0 * t) * ((t - period / 4.0) * two_pi / period).sin() + 1.0
}

fn elastic_in(t: f32) -> f32 {
    1.0 - elastic_out(1.0 - t)
}

fn out_shape(style: u8, t: f32) -> f32 {
    match style {
        1 => f32::from(t >= 1.0),
        2 => elastic_out(t),
        3 => 1.0 - (1.0 - t).powi(3),
        4 => bounce_out(t),
        _ => t,
    }
}

fn in_shape(style: u8, t: f32) -> f32 {
    match style {
        1 => f32::from(t >= 1.0),
        2 => elastic_in(t),
        3 => t * t * t,
        4 => 1.0 - bounce_out(1.0 - t),
        _ => t,
    }
}

pub fn pose_alpha(style: u8, direction: u8, alpha: f32) -> f32 {
    let t = alpha.clamp(0.0, 1.0);
    if style == 1 {
        return f32::from(t >= 1.0);
    }
    match direction {
        0 => out_shape(style, t),
        1 => {
            if t < 0.5 {
                in_shape(style, t * 2.0) * 0.5
            } else {
                out_shape(style, t * 2.0 - 1.0) * 0.5 + 0.5
            }
        }
        _ => in_shape(style, t),
    }
}
