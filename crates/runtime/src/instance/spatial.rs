use glam::Vec3;

use super::object::{ColliderSource, GeometrySource, ObjectComponent, Pose};
use super::{InstanceArena, InstanceComponent, InstanceId};

fn own_extent(object: &ObjectComponent) -> Option<Vec3> {
    if let Some(geometry) = &object.geometry {
        return Some(geometry.size);
    }
    match object.collider.as_ref()?.source {
        ColliderSource::Primitive { size, .. } => Some(size),
        ColliderSource::FromGeometry { .. } => None,
    }
}

impl InstanceArena {
    pub fn object_bounding_box(&self, id: InstanceId) -> Option<(Pose, Vec3)> {
        let pivot = self.world_pose(id)?;
        let inverse = pivot.inverse();
        let mut min = Vec3::splat(f32::INFINITY);
        let mut max = Vec3::splat(f32::NEG_INFINITY);
        let mut found = false;
        for each in std::iter::once(id).chain(self.walk_descendants(id)) {
            let Some(extent) = self.object(each).and_then(own_extent) else {
                continue;
            };
            let Some(world) = self.world_pose(each) else {
                continue;
            };
            let half = extent * 0.5;
            for corner in 0..8 {
                let local = Vec3::new(
                    if corner & 1 == 0 { -half.x } else { half.x },
                    if corner & 2 == 0 { -half.y } else { half.y },
                    if corner & 4 == 0 { -half.z } else { half.z },
                );
                let in_pivot = inverse.transform_point(world.transform_point(local));
                min = min.min(in_pivot);
                max = max.max(in_pivot);
                found = true;
            }
        }
        if !found {
            return None;
        }
        let center = pivot.transform_point((min + max) * 0.5);
        Some((Pose::new(center, pivot.rotation), max - min))
    }

    pub fn object_bounds(&self, id: InstanceId) -> Option<(Vec3, Vec3)> {
        let mut min = Vec3::splat(f32::INFINITY);
        let mut max = Vec3::splat(f32::NEG_INFINITY);
        let mut found = false;
        for each in std::iter::once(id).chain(self.walk_descendants(id)) {
            let Some(extent) = self.object(each).and_then(own_extent) else {
                continue;
            };
            let Some(world) = self.world_pose(each) else {
                continue;
            };
            let half = extent * 0.5;
            let rotation = glam::Mat3::from_quat(world.rotation);
            let reach = rotation.x_axis.abs() * half.x
                + rotation.y_axis.abs() * half.y
                + rotation.z_axis.abs() * half.z;
            min = min.min(world.position - reach);
            max = max.max(world.position + reach);
            found = true;
        }
        found.then_some(((min + max) * 0.5, max - min))
    }

    pub fn object_scale(&self, id: InstanceId) -> Option<f32> {
        let object = self.object(id)?;
        Some(if object.scale.is_finite() && object.scale > 0.0 {
            object.scale
        } else {
            1.0
        })
    }

    pub fn scale_object_to(&mut self, id: InstanceId, scale: f32) -> bool {
        if !scale.is_finite() {
            return false;
        }
        let scale = scale.max(0.001);
        let Some(current) = self.object_scale(id) else {
            return false;
        };
        let factor = scale / current.max(0.001);
        if (factor - 1.0).abs() < 1e-6 {
            return true;
        }
        let Some(pivot) = self.world_pose(id) else {
            return false;
        };
        let below: Vec<InstanceId> = self.walk_descendants(id).collect();
        for each in std::iter::once(id).chain(below.iter().copied()) {
            let is_root = each == id;
            let local = (!is_root).then(|| self.local_frame(each)).flatten();
            let Some(node) = self.get_mut(each) else {
                continue;
            };
            match &mut node.component {
                InstanceComponent::Object(object) => {
                    scale_components(object, factor);
                    if is_root {
                        object.scale = scale;
                    } else if object.world_authoritative() {
                        let from_pivot = pivot.relative(object.frame);
                        object.frame =
                            pivot.mul(Pose::new(from_pivot.position * factor, from_pivot.rotation));
                    } else if let Some(local) = local {
                        object.frame = Pose::new(local.position * factor, local.rotation);
                    }
                }
                InstanceComponent::Joint(joint) => {
                    joint.c0_position *= factor;
                    joint.c1_position *= factor;
                    joint.transform_position *= factor;
                }
                _ => {}
            }
        }
        for each in std::iter::once(id).chain(below) {
            self.mark_pose(each);
        }
        true
    }

    pub fn move_object_to(&mut self, id: InstanceId, position: Vec3) -> bool {
        let Some(current) = self.world_pose(id) else {
            return false;
        };
        if !self.pivot_to(id, Pose::new(position, current.rotation)) {
            return false;
        }
        if let Some(lift) = self.obstruction_lift(id) {
            self.pivot_to(id, Pose::new(position + Vec3::Y * lift, current.rotation));
        }
        true
    }

    fn obstruction_lift(&self, id: InstanceId) -> Option<f32> {
        const MAX_STEPS: usize = 8;
        let (center, size) = self.object_bounds(id)?;
        let half = size * 0.5;
        let mut min = center - half;
        let mut max = center + half;
        let own: std::collections::HashSet<InstanceId> = std::iter::once(id)
            .chain(self.walk_descendants(id))
            .collect();
        let mut column: Vec<(f32, f32)> = Vec::new();
        for &other in self
            .builtin_ids(super::object::ComponentKind::Collider)
            .iter()
        {
            if own.contains(&other) {
                continue;
            }
            let Some(object) = self.object(other) else {
                continue;
            };
            if !object.in_world || !object.collider.as_ref().is_some_and(|c| c.is_solid()) {
                continue;
            }
            let Some((center, size)) = self.object_bounds_own(other) else {
                continue;
            };
            let (low, high) = (center - size * 0.5, center + size * 0.5);
            if low.x < max.x && high.x > min.x && low.z < max.z && high.z > min.z {
                column.push((low.y, high.y));
            }
        }
        if column.is_empty() {
            return None;
        }
        let mut lift = 0.0f32;
        for _ in 0..MAX_STEPS {
            let top = column
                .iter()
                .filter(|(low, high)| *low < max.y && *high > min.y)
                .map(|(_, high)| *high)
                .fold(f32::NEG_INFINITY, f32::max);
            if !top.is_finite() {
                break;
            }
            let step = top - min.y;
            if step <= 0.0 {
                break;
            }
            lift += step;
            min.y += step;
            max.y += step;
        }
        (lift > 0.0).then_some(lift)
    }

    fn object_bounds_own(&self, id: InstanceId) -> Option<(Vec3, Vec3)> {
        let extent = own_extent(self.object(id)?)?;
        let world = self.world_pose(id)?;
        let half = extent * 0.5;
        let rotation = glam::Mat3::from_quat(world.rotation);
        let reach = rotation.x_axis.abs() * half.x
            + rotation.y_axis.abs() * half.y
            + rotation.z_axis.abs() * half.z;
        Some((world.position, reach * 2.0))
    }
}

fn scale_components(object: &mut ObjectComponent, factor: f32) {
    if let Some(geometry) = &mut object.geometry {
        geometry.size *= factor;
        match &mut geometry.source {
            GeometrySource::Asset(asset) => {
                asset.offset *= factor;
                asset.scale *= factor;
            }
            GeometrySource::Mesh(mesh) => {
                for operand in &mut mesh.operands {
                    operand.scale_lengths(factor);
                }
            }
            GeometrySource::Primitive(_) => {}
        }
    }
    if let Some(collider) = &mut object.collider
        && let ColliderSource::Primitive { size, .. } = &mut collider.source
    {
        *size *= factor;
    }
    if let Some(body) = &mut object.body {
        body.parent_offset.position *= factor;
        body.linear_velocity *= factor;
    }
}
