use std::collections::HashMap;
use std::hash::{Hash, Hasher};
use std::sync::Arc;

use glam::{Mat4, Quat, Vec3};

use crate::instance::geometry::deform::{SkinBone, SkinPose};
use crate::instance::{GeometryComponent, InstanceComponent};
use crate::world::World;

impl World {
    fn held_mesh(&self, id: u64) -> Option<(&GeometryComponent, Vec3)> {
        let geometry = self.object(id)?.geometry.as_ref()?;
        Some((geometry.source.mesh()?, geometry.size))
    }

    fn child_frames(&self, id: u64) -> impl Iterator<Item = (&str, BonePose)> + '_ {
        let instances = self.instances();
        instances.child_ids(id).iter().filter_map(move |child| {
            let node = instances.get(*child)?;
            let object = instances
                .object(*child)
                .filter(|object| !object.world_authoritative())?;
            let (position, rotation) = object.frame.into();
            Some((node.name.as_str(), (position, rotation, object.pose_scale)))
        })
    }

    fn bone_poses(&self, part: u64, bones: &[SkinBone]) -> HashMap<String, BonePose> {
        let instances = self.instances();
        let mut poses: HashMap<String, BonePose> = self
            .child_frames(part)
            .map(|(name, frame)| (name.to_owned(), frame))
            .collect();
        if bones.iter().all(|bone| poses.contains_key(&bone.name)) {
            return poses;
        }
        let (Some(model), Some(mesh)) = (self.skin_rig(part), self.world_pose(part)) else {
            return poses;
        };
        let inverse = mesh.rotation.inverse();
        for id in instances.descendants(model) {
            if id == part {
                continue;
            }
            let Some(node) = instances.get(id) else {
                continue;
            };
            if poses.contains_key(&node.name) || !bones.iter().any(|bone| bone.name == node.name) {
                continue;
            }
            let Some(bone) = self.world_pose(id) else {
                continue;
            };
            poses.insert(
                node.name.clone(),
                (
                    inverse * (bone.position - mesh.position),
                    (inverse * bone.rotation).normalize(),
                    pose_scale(instances, id),
                ),
            );
        }
        poses
    }

    pub fn skin_follows_parts(&self, id: u64) -> bool {
        let Some(deformation) = self.held_mesh(id).and_then(|(mesh, _)| mesh.deformation()) else {
            return false;
        };
        if deformation.bones.is_empty() {
            return false;
        }
        let attached: Vec<&str> = self.child_frames(id).map(|(name, _)| name).collect();
        deformation
            .bones
            .iter()
            .any(|bone| !attached.contains(&bone.name.as_str()))
    }

    pub fn skin_rig(&self, part: u64) -> Option<u64> {
        let instances = self.instances();
        let mut at = instances.parent_object(part);
        while let Some(id) = at {
            if instances
                .object(id)
                .is_some_and(|object| object.animator().is_some())
            {
                return Some(id);
            }
            at = instances.parent_object(id);
        }
        None
    }

    pub(super) fn drives_visible_skin(&self, id: u64) -> bool {
        let (Some(rig), Some(node)) = (self.skin_rig(id), self.node(id)) else {
            return false;
        };
        self.instances().walk_descendants(rig).any(|part| {
            let Some((mesh, _)) = self.held_mesh(part) else {
                return false;
            };
            mesh.deformation()
                .is_some_and(|skin| skin.bones.iter().any(|bone| bone.name == node.name))
                && self
                    .object(part)
                    .and_then(|part| part.renderable.as_ref())
                    .is_some_and(|look| look.visible && look.transparency < 1.0)
                && self.skin_rig(part) == Some(rig)
        })
    }

    pub fn posed_geometry(&self, id: u64) -> Option<Arc<Vec<asterune_geometry::RenderVertex>>> {
        let (geometry, size) = self.held_mesh(id)?;
        let deformation = geometry.deformation()?;
        if !deformation.is_active() {
            return None;
        }
        let poses = if deformation.bones.is_empty() {
            HashMap::new()
        } else {
            self.bone_poses(id, &deformation.bones)
        };
        let mut skin = deformation.scaled_skin_matrices(|name| poses.get(name).copied());
        for (index, matrix) in self.hidden_bones(id, |name| deformation.bone_index(name)) {
            skin[index] = matrix;
        }
        let scale = geometry.scale_for(size);
        let mut hasher = std::collections::hash_map::DefaultHasher::new();
        geometry.baked().key.hash(&mut hasher);
        scale.to_array().map(f32::to_bits).hash(&mut hasher);
        for matrix in &skin {
            matrix.to_cols_array().map(f32::to_bits).hash(&mut hasher);
        }
        for morph in &deformation.morphs {
            morph.weight.to_bits().hash(&mut hasher);
        }
        Some(geometry.posed(hasher.finish(), || {
            deformation.deform(geometry.baked(), scale, &skin)
        }))
    }

    pub fn skin_pose(&self, id: u64) -> Option<SkinPose> {
        let (geometry, size) = self.held_mesh(id)?;
        let deformation = geometry.deformation()?;
        if deformation.bones.is_empty()
            || deformation.morphs.iter().any(|morph| morph.weight != 0.0)
        {
            return None;
        }
        let binding = geometry.skin_binding()?;
        let poses = self.bone_poses_by_index(id, deformation.bones.len(), &binding.names);
        let mut skin =
            deformation.scaled_skin_matrices_by_index(|index| poses[binding.named[index]]);
        for (index, matrix) in self.hidden_bones(id, |name| binding.names.get(name).copied()) {
            skin[index] = matrix;
        }
        Some(SkinPose {
            skin,
            binding,
            scale: geometry.scale_for(size).max(Vec3::splat(1e-6)),
        })
    }

    fn bone_poses_by_index(
        &self,
        part: u64,
        count: usize,
        names: &HashMap<String, usize>,
    ) -> Vec<Option<BonePose>> {
        let instances = self.instances();
        let mut poses: Vec<Option<BonePose>> = vec![None; count];
        let mut missing = count;
        for (name, frame) in self.child_frames(part) {
            if let Some(&index) = names.get(name) {
                missing -= usize::from(poses[index].is_none());
                poses[index] = Some(frame);
            }
        }
        if missing == 0 {
            return poses;
        }
        let (Some(model), Some(mesh)) = (self.skin_rig(part), self.world_pose(part)) else {
            return poses;
        };
        let inverse = mesh.rotation.inverse();
        for id in instances.walk_descendants(model) {
            if id == part {
                continue;
            }
            let Some(node) = instances.get(id) else {
                continue;
            };
            let Some(bone) = self.world_pose(id) else {
                continue;
            };
            let Some(&index) = names.get(&node.name) else {
                continue;
            };
            if poses[index].is_some() {
                continue;
            }
            poses[index] = Some((
                inverse * (bone.position - mesh.position),
                (inverse * bone.rotation).normalize(),
                pose_scale(instances, id),
            ));
            missing -= 1;
            if missing == 0 {
                break;
            }
        }
        poses
    }

    fn hidden_bones(&self, part: u64, index: impl Fn(&str) -> Option<usize>) -> Vec<(usize, Mat4)> {
        let Some(look) = self
            .object(part)
            .and_then(|object| object.renderable.as_ref())
            .filter(|look| look.hidden_bones.is_some())
        else {
            return Vec::new();
        };
        let Some(mesh) = self.world_pose(part) else {
            return Vec::new();
        };
        let wanted: Vec<&str> = look.hidden_bones().collect();
        let instances = self.instances();
        let mut tops = Vec::new();
        let mut joints = Vec::new();
        for id in instances.walk_descendants(self.skin_rig(part).unwrap_or(part)) {
            let Some(node) = instances.get(id) else {
                continue;
            };
            if let InstanceComponent::Joint(joint) = &node.component {
                if let (Some(above), Some(below)) = (joint.object0, joint.object1) {
                    joints.push((above, below, joint.c1_position));
                }
            } else if id != part && wanted.contains(&node.name.as_str()) {
                tops.push(id);
            }
        }
        let mut hidden = Vec::new();
        let mut seen = std::collections::HashSet::new();
        for top in tops {
            let Some(pose) = self.world_pose(top) else {
                continue;
            };
            let pivot = joints
                .iter()
                .find(|(_, below, _)| *below == top)
                .map_or(Vec3::ZERO, |(_, _, pivot)| *pivot);
            let at = pose.position + pose.rotation * (pivot * pose_scale(instances, top));
            let point = mesh.rotation.inverse() * (at - mesh.position);
            let collapsed = Mat4::from_cols(
                glam::Vec4::ZERO,
                glam::Vec4::ZERO,
                glam::Vec4::ZERO,
                point.extend(1.0),
            );
            let mut stack = vec![top];
            while let Some(id) = stack.pop() {
                if id == part || !seen.insert(id) {
                    continue;
                }
                let Some(node) = instances.get(id) else {
                    continue;
                };
                if instances.object(id).is_some()
                    && let Some(index) = index(&node.name)
                {
                    hidden.push((index, collapsed));
                }
                stack.extend(instances.child_ids(id));
                stack.extend(
                    joints
                        .iter()
                        .filter(|(above, _, _)| *above == id)
                        .map(|(_, below, _)| *below),
                );
            }
        }
        hidden
    }

    pub fn posed_vertex(&self, id: u64, slot: usize) -> Option<Vec3> {
        let (geometry, size) = self.held_mesh(id)?;
        let position = *geometry.mesh().positions.get(slot)?;
        let Some(deformation) = geometry.deformation() else {
            return Some(position);
        };
        let poses = self.bone_poses(id, &deformation.bones);
        let skin = deformation.scaled_skin_matrices(|name| poses.get(name).copied());
        Some(deformation.deform_point(
            slot,
            position,
            geometry.scale_for(size).max(Vec3::splat(1e-6)),
            &skin,
        ))
    }
}

type BonePose = (Vec3, Quat, Vec3);

fn pose_scale(instances: &crate::instance::InstanceArena, id: u64) -> Vec3 {
    instances
        .object(id)
        .map_or(Vec3::ONE, |object| object.pose_scale)
}
