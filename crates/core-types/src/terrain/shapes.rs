use glam::{Quat, Vec3};

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Shape {
    Ball {
        center: Vec3,
        radius: f32,
    },
    Block {
        position: Vec3,
        rotation: Quat,
        size: Vec3,
    },
    Cylinder {
        position: Vec3,
        rotation: Quat,
        height: f32,
        radius: f32,
    },
    Wedge {
        position: Vec3,
        rotation: Quat,
        size: Vec3,
    },
    Capsule {
        from: Vec3,
        to: Vec3,
        radius: f32,
    },
}

fn box_distance(local: Vec3, half: Vec3) -> f32 {
    let q = local.abs() - half;
    q.max(Vec3::ZERO).length() + q.x.max(q.y).max(q.z).min(0.0)
}

impl Shape {
    pub fn distance(&self, point: Vec3) -> f32 {
        match *self {
            Self::Ball { center, radius } => point.distance(center) - radius,
            Self::Block {
                position,
                rotation,
                size,
            } => box_distance(rotation.inverse() * (point - position), size.abs() * 0.5),
            Self::Cylinder {
                position,
                rotation,
                height,
                radius,
            } => {
                let local = rotation.inverse() * (point - position);
                let d = glam::Vec2::new(
                    glam::Vec2::new(local.x, local.z).length() - radius,
                    local.y.abs() - height.abs() * 0.5,
                );
                d.max(glam::Vec2::ZERO).length() + d.x.max(d.y).min(0.0)
            }
            Self::Wedge {
                position,
                rotation,
                size,
            } => {
                let local = rotation.inverse() * (point - position);
                let half = size.abs() * 0.5;
                let slab = box_distance(local, half);
                let normal = Vec3::new(0.0, half.z * 2.0, -half.y * 2.0).normalize_or_zero();
                let slope = (local - Vec3::new(0.0, -half.y, -half.z)).dot(normal);
                slab.max(slope)
            }
            Self::Capsule { from, to, radius } => {
                let along = to - from;
                let t = if along.length_squared() > 1e-8 {
                    ((point - from).dot(along) / along.length_squared()).clamp(0.0, 1.0)
                } else {
                    0.0
                };
                point.distance(from + along * t) - radius
            }
        }
    }

    pub fn bounds(&self) -> (Vec3, Vec3) {
        let oriented = |position: Vec3, rotation: Quat, size: Vec3| {
            let half = size.abs() * 0.5;
            let rows = glam::Mat3::from_quat(rotation).transpose();
            let extent = Vec3::new(
                rows.x_axis.abs().dot(half),
                rows.y_axis.abs().dot(half),
                rows.z_axis.abs().dot(half),
            );
            (position - extent, position + extent)
        };
        match *self {
            Self::Ball { center, radius } => {
                (center - Vec3::splat(radius), center + Vec3::splat(radius))
            }
            Self::Block {
                position,
                rotation,
                size,
            }
            | Self::Wedge {
                position,
                rotation,
                size,
            } => oriented(position, rotation, size),
            Self::Cylinder {
                position,
                rotation,
                height,
                radius,
            } => oriented(
                position,
                rotation,
                Vec3::new(radius * 2.0, height, radius * 2.0),
            ),
            Self::Capsule { from, to, radius } => (
                from.min(to) - Vec3::splat(radius),
                from.max(to) + Vec3::splat(radius),
            ),
        }
    }
}
