use glam::{Quat, Vec3};

use super::object::{ComponentKind, ObjectComponent};
use super::{InstanceArena, InstanceId};

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Region {
    pub position: Vec3,
    pub rotation: Quat,
    pub size: Vec3,
}

impl Region {
    pub fn at_least(self, side: f32) -> Self {
        Self {
            size: self.size.max(Vec3::splat(side)),
            ..self
        }
    }

    pub fn local(&self, point: Vec3) -> Vec3 {
        self.rotation.inverse() * (point - self.position)
    }
}

impl InstanceArena {
    pub fn region(&self, id: InstanceId) -> Option<Region> {
        let pose = self.world_pose(id)?;
        Some(Region {
            position: pose.position,
            rotation: pose.rotation.normalize(),
            size: self.object(id)?.size(),
        })
    }

    pub fn regions(
        &self,
        kind: ComponentKind,
    ) -> impl Iterator<Item = (InstanceId, &ObjectComponent, Region)> + '_ {
        let ids = self.builtin_ids(kind);
        (0..ids.len()).filter_map(move |index| {
            let id = ids[index];
            let object = self.object(id).filter(|object| object.in_world)?;
            Some((id, object, self.region(id)?))
        })
    }
}
