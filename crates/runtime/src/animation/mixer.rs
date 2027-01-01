use std::collections::HashMap;
use std::sync::{Arc, Weak};

use glam::Vec3;

use super::player::AnimationTarget;
use crate::animation::Clip;
use crate::animation::controls::{ControlState, apply_control};
use crate::animation::pose::{Pose, RigLayout, Transform, write_pose};
use crate::animation::retarget::{RetargetBinding, RetargetProfileDef};
use crate::animation::rig_runtime::{WorldGround, control_spec, controlled_rigs, retarget_profile};
use crate::animation::sample::{ClipBinding, SampleScratch, sample_clip};
use crate::instance::{
    ComponentClass, InstanceArena, InstanceComponent, InstanceId, RigControlComponent,
};
use crate::world::World;

#[derive(Default)]
pub(crate) struct RigCache {
    layouts: HashMap<InstanceId, (u64, Arc<RigLayout>)>,
    profiles: HashMap<InstanceId, (u64, Option<InstanceId>)>,
    retargets: HashMap<InstanceId, RetargetSlot>,
    bindings: HashMap<(usize, u64, usize), BindingSlot>,
    controls: HashMap<InstanceId, (u64, Vec<InstanceId>)>,
    states: HashMap<InstanceId, ControlState>,
    controlled: Vec<InstanceId>,
    scratch: SampleScratch,
}

struct BindingSlot {
    _clip: Weak<Clip>,
    _retarget: Option<Weak<RetargetBinding>>,
    binding: Arc<ClipBinding>,
}

struct RetargetSlot {
    def: Arc<RetargetProfileDef>,
    signature: u64,
    binding: Arc<RetargetBinding>,
}

pub(crate) enum Layer {
    Clip { clip: Arc<Clip>, time: f32 },
    Pose(Pose),
}

pub(crate) struct Contribution {
    pub(crate) target: AnimationTarget,
    pub(crate) rank: u8,
    pub(crate) weight: f32,
    pub(crate) layer: Layer,
}

impl RigCache {
    pub(crate) fn layout(&mut self, arena: &InstanceArena, model: InstanceId) -> Arc<RigLayout> {
        let revision = arena.topology_revision();
        let entry = self
            .layouts
            .entry(model)
            .or_insert_with(|| (u64::MAX, Arc::new(RigLayout::default())));
        if entry.0 != revision {
            *entry = (revision, Arc::new(RigLayout::from_arena(arena, model)));
        }
        Arc::make_mut(&mut entry.1).refresh_frames(arena);
        Arc::clone(&entry.1)
    }

    pub(crate) fn retarget(
        &mut self,
        arena: &InstanceArena,
        model: InstanceId,
        layout: &RigLayout,
    ) -> Option<(Arc<RetargetProfileDef>, Arc<RetargetBinding>)> {
        let revision = arena.topology_revision();
        let lookup = self.profiles.entry(model).or_insert((u64::MAX, None));
        if lookup.0 != revision {
            *lookup = (revision, retarget_profile(arena, model).map(|(id, _)| id));
        }
        let profile_id = lookup.1?;
        let def = match &arena.get(profile_id)?.component {
            InstanceComponent::RetargetProfile(profile) => Arc::clone(&profile.profile),
            _ => return None,
        };
        if def.entries.is_empty() {
            return None;
        }
        let signature = layout.signature();
        let slot = self.retargets.get(&model);
        let fresh =
            slot.is_none_or(|slot| !Arc::ptr_eq(&slot.def, &def) || slot.signature != signature);
        if fresh {
            self.retargets.insert(
                model,
                RetargetSlot {
                    binding: Arc::new(RetargetBinding::new(&def, layout)),
                    def: Arc::clone(&def),
                    signature,
                },
            );
        }
        let slot = self.retargets.get(&model)?;
        Some((Arc::clone(&slot.def), Arc::clone(&slot.binding)))
    }

    fn binding(
        &mut self,
        clip: &Arc<Clip>,
        layout: &RigLayout,
        retarget: Option<&(Arc<RetargetProfileDef>, Arc<RetargetBinding>)>,
    ) -> Arc<ClipBinding> {
        let key = (
            Arc::as_ptr(clip) as usize,
            layout.signature(),
            retarget.map_or(0, |(_, binding)| Arc::as_ptr(binding) as usize),
        );
        if self.bindings.len() > 1024 {
            self.bindings.clear();
        }
        let slot = self.bindings.entry(key).or_insert_with(|| BindingSlot {
            _clip: Arc::downgrade(clip),
            _retarget: retarget.map(|(_, binding)| Arc::downgrade(binding)),
            binding: Arc::new(ClipBinding::bind(
                clip,
                layout,
                retarget.map(|(def, binding)| (def.as_ref(), binding)),
            )),
        });
        Arc::clone(&slot.binding)
    }

    fn control_ids(&mut self, arena: &InstanceArena, model: InstanceId) -> Vec<InstanceId> {
        let revision = arena.topology_revision();
        let entry = self.controls.entry(model).or_insert((u64::MAX, Vec::new()));
        if entry.0 != revision {
            let ids = arena
                .descendants(model)
                .into_iter()
                .filter(|id| {
                    arena.get(*id).is_some_and(|node| {
                        matches!(node.component, InstanceComponent::RigControl(_))
                    })
                })
                .collect();
            *entry = (revision, ids);
        }
        entry.1.clone()
    }

    pub(crate) fn prune(&mut self, arena: &InstanceArena) {
        self.layouts.retain(|id, _| arena.get(*id).is_some());
        self.profiles.retain(|id, _| arena.get(*id).is_some());
        self.retargets.retain(|id, _| arena.get(*id).is_some());
        self.controls.retain(|id, _| arena.get(*id).is_some());
        self.states.retain(|id, _| arena.get(*id).is_some());
    }
}

pub(crate) fn target_of_model(_world: &World, model: InstanceId) -> AnimationTarget {
    AnimationTarget::Model(model)
}

pub(crate) fn target_model(world: &World, target: AnimationTarget) -> Option<InstanceId> {
    match target {
        AnimationTarget::Model(id) => world.node(id).map(|_| id),
    }
}

pub(crate) fn compose(
    world: &mut World,
    cache: &mut RigCache,
    contributions: Vec<Contribution>,
    also: Vec<AnimationTarget>,
    dt: f32,
) {
    let mut targets: Vec<AnimationTarget> =
        contributions.iter().map(|entry| entry.target).collect();
    targets.extend(also);
    {
        let controlled = controlled_rigs(world.instances());
        for model in cache.controlled.iter().chain(&controlled) {
            if world.node(*model).is_some() {
                targets.push(target_of_model(world, *model));
            }
        }
        let live: std::collections::HashSet<InstanceId> = world.instances()
            .component_ids(ComponentClass::RigControl)
            .iter()
            .copied()
            .filter(|id| {
                matches!(
                    world.node(*id).map(|node| &node.component),
                    Some(InstanceComponent::RigControl(control)) if control.enabled && control.weight > 0.0
                )
            })
            .collect();
        cache.states.retain(|id, _| live.contains(id));
        cache.controlled = controlled;
    }
    targets.sort_unstable_by_key(|target| match target {
        AnimationTarget::Model(id) => *id,
    });
    targets.dedup();
    if targets.is_empty() {
        return;
    }
    for target in targets {
        let (model, layout, retarget, root) = {
            let Some(model) = target_model(world, target) else {
                continue;
            };
            let arena = world.instances();
            let layout = cache.layout(arena, model);
            if layout.is_empty() {
                continue;
            }
            let retarget = cache.retarget(arena, model, &layout);
            let root = layout.root_transform(arena);
            (model, layout, retarget, root)
        };
        let joints = layout.len();

        let mut mine: Vec<&Contribution> = contributions
            .iter()
            .filter(|entry| entry.target == target)
            .collect();
        mine.sort_by_key(|entry| entry.rank);
        let mut pose = Pose::rest(joints);
        let mut index = 0;
        let mut sample = Pose::default();
        while index < mine.len() {
            let rank = mine[index].rank;
            let mut translation = vec![Vec3::ZERO; joints];
            let mut rotation = vec![glam::Vec4::ZERO; joints];
            let mut weight = vec![0.0f32; joints];
            while index < mine.len() && mine[index].rank == rank {
                let entry = mine[index];
                index += 1;
                let from: &Pose = match &entry.layer {
                    Layer::Clip { clip, time } => {
                        let binding = cache.binding(clip, &layout, retarget.as_ref());
                        let scratch = &mut cache.scratch;
                        sample_clip(clip, &binding, *time, joints, scratch, &mut sample);
                        &sample
                    }
                    Layer::Pose(pose) => pose,
                };
                for joint in 0..joints.min(from.len()) {
                    let share = (entry.weight * from.cover[joint]).clamp(0.0, 1.0);
                    if share <= 0.0 {
                        continue;
                    }
                    let mut turn = glam::Vec4::from(from.local[joint].rotation);
                    if weight[joint] > 0.0 && turn.dot(rotation[joint]) < 0.0 {
                        turn = -turn;
                    }
                    translation[joint] += from.local[joint].translation * share;
                    rotation[joint] += turn * share;
                    weight[joint] += share;
                }
            }
            let mut layer = Pose::rest(joints);
            for joint in 0..joints {
                if weight[joint] <= 0.0 {
                    continue;
                }
                let turn = if rotation[joint].length_squared() > 1.0e-12 {
                    glam::Quat::from_vec4(rotation[joint]).normalize()
                } else {
                    glam::Quat::IDENTITY
                };
                layer.local[joint] = Transform::new(translation[joint] / weight[joint], turn);
                layer.cover[joint] = weight[joint].min(1.0);
            }
            pose.overlay(&layer, 1.0, None);
        }

        let control_ids = cache.control_ids(world.instances(), model);
        if !control_ids.is_empty() {
            let world = &*world;
            let arena = world.instances();
            let mut controls: Vec<(InstanceId, RigControlComponent)> = control_ids
                .iter()
                .filter_map(|id| match &arena.get(*id)?.component {
                    InstanceComponent::RigControl(control)
                        if control.enabled && control.weight > 0.0 =>
                    {
                        Some((*id, control.clone()))
                    }
                    _ => None,
                })
                .collect();
            controls.sort_by_key(|(_, control)| control.priority);
            let mut ground = WorldGround::new(world, model);
            for (id, control) in controls {
                let Some(spec) = control_spec(arena, &layout, &control) else {
                    continue;
                };
                let state = cache.states.entry(id).or_default();
                apply_control(
                    &layout,
                    root,
                    &mut pose,
                    &spec,
                    control.weight,
                    control.smooth_time,
                    dt,
                    state,
                    &mut ground,
                );
            }
        }

        write_pose(world.instances_mut(), &layout, &pose);
        match target {
            AnimationTarget::Model(model) => world.pose_rig(model),
        }
    }
    if cache.layouts.len() > 64 {
        cache.prune(world.instances());
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::animation::clip::ClipTrack;
    use crate::animation::pose::LayoutJoint;

    fn rig() -> RigLayout {
        let joint = |name: &str| LayoutJoint {
            motor: InstanceId::default(),
            name: name.to_owned(),
            parent: "Torso".to_owned(),
            child: name.to_owned(),
            object0: InstanceId::default(),
            object1: InstanceId::default(),
            up: None,
            c0: Transform::IDENTITY,
            c1: Transform::IDENTITY,
            depth: 1,
        };
        RigLayout::from_joints(vec![joint("Left Arm"), joint("Right Arm")])
    }

    fn clip(tracks: &[&str]) -> Arc<Clip> {
        Arc::new(Clip {
            tracks: tracks
                .iter()
                .map(|name| ClipTrack {
                    name: (*name).to_owned(),
                    parent: "Torso".to_owned(),
                    keys: Vec::new(),
                })
                .collect(),
            ..Clip::default()
        })
    }

    #[test]
    fn binding_tracks_new_clip() {
        let layout = rig();
        let mut cache = RigCache::default();
        for _ in 0..32 {
            let one = clip(&["Left Arm"]);
            assert_eq!(cache.binding(&one, &layout, None).reach(), 1);
            drop(one);
            let two = clip(&["Left Arm", "Right Arm"]);
            assert_eq!(cache.binding(&two, &layout, None).reach(), 2);
        }
    }
}
