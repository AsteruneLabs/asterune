use std::collections::{BTreeMap, BTreeSet};

use parry3d::math::Isometry;
use parry3d::shape::SharedShape;

use super::frame_events::EventLog;
use crate::instance::InstanceId;
use crate::instance::object::{ComponentKind, Shape};
use crate::world::PrimitiveCollider;
use crate::world::model::World;

const ENTER_DEPTH: f32 = 0.02;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct TriggerChange {
    pub trigger: InstanceId,
    pub object: InstanceId,
    pub entered: bool,
}

#[derive(Debug, Default)]
pub(crate) struct Triggers {
    changes: EventLog<TriggerChange>,
    inside: BTreeMap<InstanceId, BTreeSet<InstanceId>>,
}

impl Triggers {
    pub(super) fn begin_frame(&mut self) {
        self.changes.begin_frame();
    }
}

enum Region {
    Below(f32),
    Solid(PrimitiveCollider),
}

fn reaches(region: &PrimitiveCollider, thing: &PrimitiveCollider, was_inside: bool) -> bool {
    if !region.bounds.overlaps_or_touches(&thing.bounds) {
        return false;
    }
    let (shape, at): (SharedShape, Isometry<f32>) = thing.rapier_shape_and_transform();
    if !region.intersects(&shape, &at) {
        return false;
    }
    if was_inside {
        return true;
    }
    let (own, own_at) = region.rapier_shape_and_transform();
    parry3d::query::contact(&own_at, own.as_ref(), &at, shape.as_ref(), 0.0)
        .ok()
        .flatten()
        .is_none_or(|contact| contact.dist <= -ENTER_DEPTH)
}

impl World {
    #[doc(hidden)]
    pub fn step_triggers(&mut self) {
        let ids = self.instances().builtin_ids(ComponentKind::Trigger);
        if ids.is_empty() && self.triggers.inside.is_empty() {
            return;
        }
        let movers = if ids.is_empty() {
            Vec::new()
        } else {
            self.trigger_movers()
        };
        let regions: Vec<(InstanceId, Region)> = ids
            .iter()
            .filter_map(|&id| Some((id, self.trigger_region(id)?)))
            .collect();
        let fallen = self.fallen_bodies(&regions);
        let mut now = BTreeMap::new();
        for (trigger, region) in regions {
            let before = self.triggers.inside.get(&trigger);
            let inside = self.things_inside(trigger, &region, &movers, &fallen, before);
            if !inside.is_empty() {
                now.insert(trigger, inside);
            }
        }
        let before = std::mem::replace(&mut self.triggers.inside, now);
        let now = &self.triggers.inside;
        let changes = &mut self.triggers.changes;
        let gone = |here: &BTreeMap<InstanceId, BTreeSet<InstanceId>>, trigger, object| {
            !here
                .get(trigger)
                .is_some_and(|inside: &BTreeSet<InstanceId>| inside.contains(object))
        };
        for (from, to, entered) in [(&before, now, false), (now, &before, true)] {
            for (trigger, objects) in from {
                for object in objects {
                    if gone(to, trigger, object) {
                        changes.push(TriggerChange {
                            trigger: *trigger,
                            object: *object,
                            entered,
                        });
                    }
                }
            }
        }
    }

    pub fn trigger_changes(&self) -> &EventLog<TriggerChange> {
        &self.triggers.changes
    }

    pub fn inside_trigger(&self, trigger: InstanceId) -> impl Iterator<Item = InstanceId> + '_ {
        self.triggers
            .inside
            .get(&trigger)
            .into_iter()
            .flatten()
            .copied()
    }

    pub(crate) fn trigger_contents(&self) -> Vec<(InstanceId, InstanceId)> {
        let inside = self.triggers.inside.iter();
        inside
            .flat_map(|(trigger, objects)| objects.iter().map(|object| (*trigger, *object)))
            .collect()
    }

    pub(crate) fn restore_trigger_contents(&mut self, contents: &[(InstanceId, InstanceId)]) {
        self.triggers.inside.clear();
        for (trigger, object) in contents {
            self.triggers
                .inside
                .entry(*trigger)
                .or_default()
                .insert(*object);
        }
    }

    fn trigger_region(&self, id: InstanceId) -> Option<Region> {
        let object = self.world_object(id)?;
        let trigger = object.trigger().filter(|trigger| trigger.enabled)?;
        let pose = self.world_pose(id)?;
        if trigger.below {
            return Some(Region::Below(pose.position.y + object.size().y * 0.5));
        }
        let region = self.collider_for(id).or_else(|| {
            let size = object.size();
            (size.min_element() > 0.0).then(|| {
                PrimitiveCollider::new(None, pose.position, pose.rotation, size, Shape::Block, None)
            })
        })?;
        Some(Region::Solid(region))
    }

    fn trigger_movers(&self) -> Vec<(InstanceId, PrimitiveCollider)> {
        let ids = self.instances().builtin_ids(ComponentKind::Movement);
        ids.iter()
            .filter_map(|&id| {
                self.world_object(id)?;
                self.controller(id).filter(|movement| movement.enabled)?;
                Some((id, self.movement_box(id)?))
            })
            .collect()
    }

    fn fallen_bodies(&self, regions: &[(InstanceId, Region)]) -> Vec<(InstanceId, f32)> {
        let tops = regions.iter().filter_map(|(_, region)| match region {
            Region::Below(top) => Some(*top),
            Region::Solid(_) => None,
        });
        let Some(highest) = tops.reduce(f32::max) else {
            return Vec::new();
        };
        let bodies = self.instances().builtin_ids(ComponentKind::RigidBody);
        bodies
            .iter()
            .filter_map(|&id| Some((id, self.world_pose(id)?.position.y)))
            .filter(|&(id, height)| height <= highest && self.is_thing_of_its_own(id))
            .collect()
    }

    fn is_thing_of_its_own(&self, id: InstanceId) -> bool {
        self.world_object(id)
            .and_then(|object| object.body.as_deref())
            .is_some_and(|body| !body.rig_driven())
            && self.controller(id).is_none_or(|movement| !movement.enabled)
    }

    fn things_inside(
        &self,
        trigger: InstanceId,
        region: &Region,
        movers: &[(InstanceId, PrimitiveCollider)],
        fallen: &[(InstanceId, f32)],
        before: Option<&BTreeSet<InstanceId>>,
    ) -> BTreeSet<InstanceId> {
        let was_inside = |id: &InstanceId| before.is_some_and(|before| before.contains(id));
        let carries =
            |id: InstanceId| id == trigger || self.instances().is_descendant_of(trigger, id);
        let mut inside: BTreeSet<InstanceId> = movers
            .iter()
            .filter(|(id, body)| match region {
                Region::Below(top) => body.position.y <= *top,
                Region::Solid(region) => reaches(region, body, was_inside(id)),
            })
            .map(|(id, _)| *id)
            .collect();
        match region {
            Region::Below(top) => {
                let below = fallen.iter().filter(|(_, height)| height <= top);
                inside.extend(below.map(|(id, _)| *id));
            }
            Region::Solid(region) => {
                let scene = self.physics_scene();
                for id in self.query_index().candidates_in(&region.bounds, true) {
                    let Some(collider) = scene.collider(id) else {
                        continue;
                    };
                    let Some(body) = collider.body else { continue };
                    if collider.solid
                        && collider.can_touch
                        && !inside.contains(&body)
                        && self.is_thing_of_its_own(body)
                        && reaches(region, &collider.primitive(), was_inside(&body))
                    {
                        inside.insert(body);
                    }
                }
            }
        }
        inside.retain(|id| !carries(*id));
        inside
    }
}
