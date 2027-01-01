use std::sync::Arc;

use glam::Vec3;

use super::character::{HumanBone, Side, classify};
use super::controls::{ControlSpec, FootSpec, GroundProbe, IkSolver, chain_between};
use super::pose::RigLayout;
use super::retarget::RetargetProfileDef;
use crate::instance::placement::world_placement;
use crate::instance::{
    ClassId, ComponentClass, InstanceArena, InstanceComponent, InstanceId, InstanceNode,
    RigControlComponent, RigControlKind,
};
use crate::world::{World, WorldQueryFilter};

pub fn retarget_profile(
    arena: &InstanceArena,
    model: InstanceId,
) -> Option<(InstanceId, Arc<RetargetProfileDef>)> {
    arena
        .descendants(model)
        .into_iter()
        .find_map(|id| match &arena.get(id)?.component {
            InstanceComponent::RetargetProfile(profile) => Some((id, Arc::clone(&profile.profile))),
            _ => None,
        })
}

pub fn control_rig(arena: &InstanceArena, control: InstanceId) -> Option<InstanceId> {
    let mut at = arena.get(control)?.parent;
    while let Some(id) = at {
        if arena
            .object(id)
            .is_some_and(|object| object.animator().is_some())
        {
            return Some(id);
        }
        at = arena.get(id)?.parent;
    }
    None
}

pub fn controls_in(
    arena: &InstanceArena,
    model: InstanceId,
) -> Vec<(InstanceId, RigControlComponent)> {
    let mut found: Vec<(InstanceId, RigControlComponent)> = arena
        .descendants(model)
        .into_iter()
        .filter_map(|id| match &arena.get(id)?.component {
            InstanceComponent::RigControl(control) if control.enabled && control.weight > 0.0 => {
                Some((id, control.clone()))
            }
            _ => None,
        })
        .collect();
    found.sort_by_key(|(_, control)| control.priority);
    found
}

pub fn controlled_rigs(arena: &InstanceArena) -> Vec<InstanceId> {
    let world_root = arena
        .iter()
        .find(|node| node.class == ClassId::World)
        .map(|node| node.id);
    let mut rigs: Vec<InstanceId> = arena
        .component_ids(ComponentClass::RigControl)
        .iter()
        .filter(|id| {
            arena.get(**id).is_some_and(|node| {
                matches!(&node.component, InstanceComponent::RigControl(control) if control.enabled && control.weight > 0.0)
            })
        })
        .filter(|id| world_root.is_some_and(|world_root| arena.is_descendant_of(**id, world_root)))
        .filter_map(|id| control_rig(arena, *id))
        .collect();
    rigs.sort_unstable();
    rigs.dedup();
    rigs
}

fn position_of(arena: &InstanceArena, id: Option<InstanceId>) -> Option<Vec3> {
    world_placement(arena, id?).map(|placement| placement.position)
}

fn part_size(arena: &InstanceArena, id: InstanceId) -> Vec3 {
    arena.object(id).map_or(Vec3::ONE, |object| object.size())
}

fn bone_joint(bones: &[Option<HumanBone>], wanted: &[HumanBone]) -> Option<usize> {
    wanted
        .iter()
        .find_map(|bone| bones.iter().position(|candidate| *candidate == Some(*bone)))
}

pub fn control_spec(
    arena: &InstanceArena,
    layout: &RigLayout,
    control: &RigControlComponent,
) -> Option<ControlSpec> {
    let target_or = |fallback: Vec3| position_of(arena, control.target).unwrap_or(fallback);
    match control.kind {
        RigControlKind::Ik => {
            let end = control.end_effector?;
            let chain = chain_between(
                layout,
                control.chain_root,
                end,
                control.chain_length as usize,
            );
            if chain.is_empty() {
                return None;
            }
            let rotation = if control.align_rotation {
                control
                    .target
                    .and_then(|target| world_placement(arena, target))
                    .map(|placement| placement.rotation)
            } else {
                None
            };
            Some(ControlSpec::Ik {
                chain,
                end_offset: control.end_effector_offset,
                target: target_or(control.target_position),
                rotation,
                pole: position_of(arena, control.pole),
                solver: IkSolver::from_value(control.solver),
            })
        }
        RigControlKind::LookAt => {
            let end = match control.end_effector {
                Some(end) => layout.index_of_part(end)?,
                None => {
                    let bones = classify(layout);
                    bone_joint(&bones, &[HumanBone::Head, HumanBone::Neck])?
                }
            };
            let end_part = layout.joints[end].object1;
            let chain = chain_between(
                layout,
                control.chain_root,
                end_part,
                control.chain_length as usize,
            );
            if chain.is_empty() {
                return None;
            }
            Some(ControlSpec::LookAt {
                chain,
                axis: control.axis,
                target: target_or(control.target_position),
                max_yaw: control.max_yaw.to_radians(),
                max_pitch: control.max_pitch.to_radians(),
            })
        }
        RigControlKind::FootPlacement => {
            let bones = classify(layout);
            let mut feet = Vec::new();
            for (part, side) in [
                (control.left_foot, Side::Left),
                (control.right_foot, Side::Right),
            ] {
                let foot = match part {
                    Some(part) => layout.index_of_part(part),
                    None => bone_joint(
                        &bones,
                        &[
                            HumanBone::Foot(side),
                            HumanBone::LowerLeg(side),
                            HumanBone::UpperLeg(side),
                        ],
                    ),
                };
                let Some(foot) = foot else {
                    continue;
                };
                if let Some(spec) = foot_spec(arena, layout, foot, control.chain_length as usize) {
                    feet.push(spec);
                }
            }
            if feet.is_empty() {
                return None;
            }
            Some(ControlSpec::Feet {
                feet,
                height: control.step_height,
                align: control.align_to_ground,
                pelvis: control.adjust_pelvis,
            })
        }
        RigControlKind::Spring => {
            let end = control.end_effector?;
            let chain = chain_between(
                layout,
                control.chain_root,
                end,
                control.chain_length as usize,
            );
            if chain.is_empty() {
                return None;
            }
            Some(ControlSpec::Spring {
                chain,
                stiffness: control.stiffness,
                damping: control.damping,
                gravity: control.gravity,
            })
        }
    }
}

fn foot_spec(
    arena: &InstanceArena,
    layout: &RigLayout,
    foot: usize,
    length: usize,
) -> Option<FootSpec> {
    let above: Vec<usize> = layout
        .ancestry(foot)
        .into_iter()
        .skip(1)
        .filter(|index| layout.joints[*index].up.is_some())
        .take(length.max(1))
        .collect();
    let size = part_size(arena, layout.joints[foot].object1);
    let sole = Vec3::new(0.0, -size.y * 0.5, 0.0);
    if above.is_empty() {
        return Some(FootSpec {
            chain: vec![foot],
            foot: None,
            sole,
        });
    }
    let mut chain = above;
    chain.reverse();
    Some(FootSpec {
        chain,
        foot: Some(foot),
        sole,
    })
}

pub struct WorldGround<'a> {
    pub world: &'a World,
    pub filter: WorldQueryFilter,
}

impl<'a> WorldGround<'a> {
    pub fn new(world: &'a World, rig: InstanceId) -> Self {
        Self {
            world,
            filter: WorldQueryFilter {
                filter_descendants: vec![rig],
                respect_can_collide: true,
                ..WorldQueryFilter::default()
            },
        }
    }
}

impl GroundProbe for WorldGround<'_> {
    fn cast(&mut self, origin: Vec3, direction: Vec3) -> Option<(Vec3, Vec3)> {
        self.world
            .raycast(origin, direction, &self.filter)
            .map(|hit| (hit.position, hit.normal))
    }
}

pub fn graph_clip_sequence(
    arena: &InstanceArena,
    graph: InstanceId,
    name: &str,
) -> Option<InstanceId> {
    if name.is_empty() {
        return None;
    }
    let mut queue: std::collections::VecDeque<InstanceId> = arena.children(graph).into();
    while let Some(id) = queue.pop_front() {
        let Some(node) = arena.get(id) else {
            continue;
        };
        if node.name == name {
            match node.class {
                ClassId::KeyframeSequence => return Some(id),
                ClassId::Animation => {
                    if let Some(found) = animation_sequence(arena, id) {
                        return Some(found);
                    }
                }
                _ => {}
            }
        }
        if node.class == ClassId::Folder {
            queue.extend(arena.children(id));
        }
    }
    registered_clip(arena, graph, name)
}

pub fn animation_sequence(arena: &InstanceArena, animation: InstanceId) -> Option<InstanceId> {
    let node = arena.get(animation)?;
    let InstanceComponent::Animation(component) = &node.component else {
        return None;
    };
    component
        .clip
        .filter(|clip| {
            arena
                .get(*clip)
                .is_some_and(|target| target.class == ClassId::KeyframeSequence)
        })
        .or_else(|| registered_clip(arena, animation, &component.animation_id))
        .or_else(|| {
            arena.children(animation).into_iter().find(|id| {
                arena
                    .get(*id)
                    .is_some_and(|child| child.class == ClassId::KeyframeSequence)
            })
        })
}

pub fn registered_clip(arena: &InstanceArena, near: InstanceId, key: &str) -> Option<InstanceId> {
    if key.is_empty() {
        return None;
    }
    let mut root = near;
    while let Some(parent) = arena.get(root).and_then(|node| node.parent) {
        root = parent;
    }
    let lookup = |node: &InstanceNode| match &node.component {
        InstanceComponent::Animations(service) => service.clips.get(key).copied(),
        _ => None,
    };
    match arena.find_first_child_of_class(root, ClassId::Animations, false) {
        Some(service) => arena.get(service).and_then(lookup),
        None => arena.iter().find_map(lookup),
    }
}

pub fn graph_clip_names(arena: &InstanceArena, graph: InstanceId) -> Vec<(String, InstanceId)> {
    let mut out = Vec::new();
    let mut queue: std::collections::VecDeque<InstanceId> = arena.children(graph).into();
    while let Some(id) = queue.pop_front() {
        let Some(node) = arena.get(id) else {
            continue;
        };
        match node.class {
            ClassId::KeyframeSequence => out.push((node.name.clone(), id)),
            ClassId::Animation => {
                if let Some(found) = animation_sequence(arena, id) {
                    out.push((node.name.clone(), found));
                }
            }
            ClassId::Folder => queue.extend(arena.children(id)),
            _ => {}
        }
    }
    out
}
