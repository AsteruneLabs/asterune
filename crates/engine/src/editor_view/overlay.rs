use glam::{Quat, Vec3};

use crate::render::{OverlayGrid, OverlayVertex};

#[derive(Clone)]
pub struct OverlayStyle {
    pub grid: [f32; 4],
    pub grid_major: [f32; 4],
    pub axis_x: [f32; 4],
    pub axis_z: [f32; 4],
    pub selected: [f32; 4],
    pub primary: [f32; 4],
    pub hovered: [f32; 4],
    pub ghost_past: [f32; 4],
    pub ghost_future: [f32; 4],
    pub collider: [f32; 4],
    pub sensor: [f32; 4],
    pub stale: [f32; 4],
    pub derived: [f32; 4],
}

impl Default for OverlayStyle {
    fn default() -> Self {
        Self {
            grid: [0.30, 0.32, 0.36, 0.18],
            grid_major: [0.22, 0.24, 0.29, 0.30],
            axis_x: [0.74, 0.20, 0.22, 0.42],
            axis_z: [0.18, 0.38, 0.82, 0.42],
            selected: [0.80, 0.82, 0.88, 0.85],
            primary: [1.0, 1.0, 1.0, 1.0],
            hovered: [0.86, 0.88, 0.94, 0.45],
            ghost_past: [0.92, 0.45, 0.38, 0.40],
            ghost_future: [0.40, 0.62, 0.95, 0.40],
            collider: [0.36, 0.86, 0.52, 0.70],
            sensor: [0.95, 0.78, 0.30, 0.45],
            stale: [0.98, 0.66, 0.18, 0.95],
            derived: [0.55, 0.66, 0.86, 0.55],
        }
    }
}

pub const GRID_REACH_PER_HEIGHT: f32 = 40.0;
pub const GRID_REACH_MIN: f32 = 67.2;

pub fn grid(eye: Vec3, style: &OverlayStyle, hole: Option<([f32; 2], [f32; 2])>) -> OverlayGrid {
    OverlayGrid {
        eye,
        reach: (eye.y.abs() * GRID_REACH_PER_HEIGHT).max(GRID_REACH_MIN),
        minor: style.grid,
        major: style.grid_major,
        axis_x: style.axis_x,
        axis_z: style.axis_z,
        hole,
    }
}

pub fn segment(a: Vec3, b: Vec3, colour: [f32; 4], out: &mut Vec<OverlayVertex>) {
    out.push(OverlayVertex::new(a, colour));
    out.push(OverlayVertex::new(b, colour));
}

pub fn box_edges(
    position: Vec3,
    rotation: Quat,
    size: Vec3,
    colour: [f32; 4],
    out: &mut Vec<OverlayVertex>,
) {
    let half = size.abs() * 0.5;
    let corner = |x: f32, y: f32, z: f32| position + rotation * (half * Vec3::new(x, y, z));
    let corners: [Vec3; 8] = std::array::from_fn(|index| {
        let sign = |bit: usize| if index & (1 << bit) == 0 { -1.0 } else { 1.0 };
        corner(sign(0), sign(1), sign(2))
    });
    for index in 0..8usize {
        for bit in 0..3usize {
            let neighbour = index | (1 << bit);
            if neighbour == index {
                continue;
            }
            out.push(OverlayVertex::new(corners[index], colour));
            out.push(OverlayVertex::new(corners[neighbour], colour));
        }
    }
}

pub fn ring(
    centre: Vec3,
    (u, v): (Vec3, Vec3),
    radius: f32,
    colour: [f32; 4],
    dash: bool,
    out: &mut Vec<OverlayVertex>,
) {
    const SEGMENTS: usize = 72;
    let at = |index: usize| {
        let angle = index as f32 / SEGMENTS as f32 * std::f32::consts::TAU;
        centre + (u * angle.cos() + v * angle.sin()) * radius
    };
    for index in 0..SEGMENTS {
        if dash && index % 2 == 1 {
            continue;
        }
        out.push(OverlayVertex::new(at(index), colour));
        out.push(OverlayVertex::new(at(index + 1), colour));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn grid_extent_increases_with_altitude() {
        let style = OverlayStyle::default();
        let low = grid(Vec3::new(1.4, 0.56, -0.84), &style, None);
        let high = grid(Vec3::new(1.4, 112.0, -0.84), &style, None);
        assert_eq!(
            low.reach, GRID_REACH_MIN,
            "close to the floor it still reaches a way"
        );
        assert!(high.reach > low.reach);
        let below = grid(Vec3::new(1.4, -112.0, -0.84), &style, None);
        assert_eq!(
            below.reach, high.reach,
            "as far from under the floor as above it"
        );
    }
}
