use crate::instance::{
    ComponentClass, InstanceArena, InstanceComponent, InstanceId, JointComponent,
};

const NO_BINDING_SLOT: u32 = u32::MAX;

#[derive(Clone, Default)]
pub(crate) struct PhysicsBindings {
    joints: Vec<(InstanceId, JointComponent)>,
    constraint_ids: Vec<InstanceId>,
    ids: Vec<InstanceId>,
    parents: Vec<Option<InstanceId>>,
    revisions: Vec<u64>,
    joint_slot: Vec<u32>,
    changed_joints: Vec<usize>,
    rebuilt: bool,
    topology: u64,
    class_revision: u64,
    populated: bool,
}

impl PhysicsBindings {
    pub(crate) fn joints(&self) -> &[(InstanceId, JointComponent)] {
        &self.joints
    }

    pub(crate) fn constraint_ids(&self) -> &[InstanceId] {
        &self.constraint_ids
    }

    pub(crate) fn rebuilt(&self) -> bool {
        self.rebuilt
    }

    pub(crate) fn refresh(&mut self, instances: &InstanceArena) {
        let class = ComponentClass::PhysicsBinding;
        let topology = instances.topology_revision();
        let class_revision = instances.class_revision(class);
        self.changed_joints.clear();
        self.rebuilt = false;
        if self.populated && self.topology == topology && self.class_revision == class_revision {
            return;
        }
        self.class_revision = class_revision;
        let ids = instances.component_ids(class);
        let same_shape = self.populated
            && (self.topology == topology
                || (*ids == self.ids
                    && self.ids.iter().zip(&self.parents).all(|(id, parent)| {
                        instances
                            .get(*id)
                            .is_some_and(|node| node.parent == *parent)
                    })));
        if same_shape {
            self.topology = topology;
            self.refresh_in_place(instances);
            return;
        }
        self.topology = topology;
        self.populated = true;
        self.rebuilt = true;
        self.joints.clear();
        self.constraint_ids.clear();
        self.ids.clear();
        self.parents.clear();
        self.revisions.clear();
        self.joint_slot.clear();
        for index in 0..ids.len() {
            let id = ids[index];
            let Some(node) = instances.get(id) else {
                continue;
            };
            self.ids.push(id);
            self.parents.push(node.parent);
            self.revisions.push(node.mutation_revision());
            self.joint_slot.push(NO_BINDING_SLOT);
            let slot = self.ids.len() - 1;
            match &node.component {
                InstanceComponent::Joint(joint) if node.parent.is_some() => {
                    self.joint_slot[slot] = self.joints.len() as u32;
                    self.joints.push((node.id, joint.clone()));
                }
                InstanceComponent::Constraint(_) | InstanceComponent::PartLink(_) => {
                    self.constraint_ids.push(id);
                }
                _ => {}
            }
        }
    }

    fn refresh_in_place(&mut self, instances: &InstanceArena) {
        for index in 0..self.ids.len() {
            let Some(node) = instances.get(self.ids[index]) else {
                continue;
            };
            if node.mutation_revision() == self.revisions[index] {
                continue;
            }
            self.revisions[index] = node.mutation_revision();
            match &node.component {
                InstanceComponent::Joint(joint) if self.joint_slot[index] != NO_BINDING_SLOT => {
                    let slot = self.joint_slot[index] as usize;
                    if self.joints[slot].1 != *joint {
                        self.joints[slot].1 = joint.clone();
                        self.changed_joints.push(slot);
                    }
                }
                _ => {}
            }
        }
    }
}
