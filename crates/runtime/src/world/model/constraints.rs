use glam::{Quat, Vec3};

use crate::instance::object::Pose;

use crate::instance::{ComponentClass, InstanceComponent, InstanceId, PartLinkKind};
use crate::physics::{ConstraintBinding, ConstraintReading, PartLinkBinding};
use crate::world::model::World;

impl World {
    pub fn attachment_binding(&self, id: InstanceId) -> Option<(Option<InstanceId>, Vec3, Quat)> {
        self.object(id)?;
        let scene = self.physics_scene();
        Some(match scene.anchor(self.instances(), id) {
            Some((element, offset)) => (Some(element), offset.position, offset.rotation),
            None => {
                let world = self.world_pose(id)?;
                (None, world.position, world.rotation)
            }
        })
    }

    pub(crate) fn resolve_constraints(
        &self,
        binding_ids: &[InstanceId],
    ) -> (Vec<ConstraintBinding>, Vec<PartLinkBinding>) {
        let mut constraints = Vec::new();
        let mut links = Vec::new();
        self.resolve_constraints_into(binding_ids, &mut constraints, &mut links);
        (constraints, links)
    }

    pub(crate) fn resolve_constraints_into(
        &self,
        binding_ids: &[InstanceId],
        constraints: &mut Vec<ConstraintBinding>,
        links: &mut Vec<PartLinkBinding>,
    ) {
        constraints.clear();
        links.clear();
        for index in 0..binding_ids.len() {
            let Some(node) = self.node(binding_ids[index]) else {
                continue;
            };
            match &node.component {
                InstanceComponent::Constraint(component) => {
                    let resolve = |attachment: Option<InstanceId>| {
                        attachment
                            .and_then(|id| self.attachment_binding(id))
                            .map(|(part, position, rotation)| (part, (position, rotation)))
                            .unwrap_or((None, (Vec3::ZERO, Quat::IDENTITY)))
                    };
                    let (object0, frame0) = resolve(component.base.attachment0);
                    let (object1, frame1) = resolve(component.base.attachment1);
                    constraints.push(ConstraintBinding {
                        id: node.id,
                        component: *component,
                        object0,
                        object1,
                        frame0,
                        frame1,
                    });
                }
                InstanceComponent::PartLink(link) => {
                    if !link.enabled {
                        continue;
                    }
                    let (Some(object0), Some(object1)) = (link.object0, link.object1) else {
                        continue;
                    };
                    if object0 == object1 {
                        continue;
                    }
                    let (Some((Some(body0), at0, turn0)), Some((Some(body1), at1, turn1))) = (
                        self.attachment_binding(object0),
                        self.attachment_binding(object1),
                    ) else {
                        continue;
                    };
                    if body0 == body1 {
                        continue;
                    }
                    let (Some(first), Some(second)) =
                        (self.world_pose(object0), self.world_pose(object1))
                    else {
                        continue;
                    };
                    let captured = link
                        .captured
                        .map(Pose::from)
                        .unwrap_or_else(|| first.relative(second));
                    let offset0 = Pose::new(at0, turn0);
                    let offset1 = Pose::new(at1, turn1);
                    let offset = offset0.mul(captured).mul(offset1.inverse());
                    links.push(PartLinkBinding {
                        id: node.id,
                        kind: link.kind,
                        object0: body0,
                        object1: body1,
                        offset: offset.into(),
                        captured: captured.into(),
                    });
                }
                _ => {}
            }
        }
    }

    pub(super) fn capture_weld_offsets(&mut self, links: &[PartLinkBinding]) {
        for binding in links {
            if binding.kind != PartLinkKind::Weld {
                continue;
            }
            if let Some(node) = self.node_mut(binding.id)
                && let InstanceComponent::PartLink(link) = &mut node.component
                && link.captured.is_none()
            {
                link.captured = Some(binding.captured);
            }
        }
    }

    fn constraint_binding_ids(&self) -> Vec<InstanceId> {
        let bindings = self
            .instances()
            .component_ids(ComponentClass::PhysicsBinding);
        (0..bindings.len())
            .filter(|index| {
                self.node(bindings[*index]).is_some_and(|node| {
                    matches!(
                        &node.component,
                        InstanceComponent::Constraint(_) | InstanceComponent::PartLink(_)
                    )
                })
            })
            .map(|index| bindings[index])
            .collect()
    }

    pub fn constraint_reading(&self, id: InstanceId) -> Option<ConstraintReading> {
        let (constraints, _) = self.resolve_constraints(&self.constraint_binding_ids());
        let binding = constraints.iter().find(|binding| binding.id == id)?;
        self.physics.constraint_reading(binding)
    }

    pub fn constraint_active(&self, id: InstanceId) -> bool {
        let (constraints, _) = self.resolve_constraints(&self.constraint_binding_ids());
        constraints
            .iter()
            .any(|binding| binding.id == id && binding.active())
    }
}
