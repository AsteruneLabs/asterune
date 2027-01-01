use std::collections::HashMap;

use anyhow::{Result, anyhow};
use asterune_game_core::HostFailure;
use asterune_game_core::animation::character::classify;
use asterune_game_core::animation::retarget::{
    SourceSkeleton, auto_map, build_profile, detect_facing, height_ratio,
};
use asterune_game_core::animation::{
    ControlSpec, ControlState, HumanBone, Pose, RetargetProfileDef, RigLayout, Side, build_rig,
    rig_runtime,
};
use asterune_game_core::datamodel::{DataModel, RuntimeContext};
use asterune_game_core::instance::{
    ClassId, InstanceArena, InstanceComponent, InstanceId, RigControlComponent, RigControlKind,
};
use asterune_luau_contract::{AstraType, Domain, Nothing, operation};
use glam::{Quat, Vec3};
use serde::{Deserialize, Serialize};
use serde_json::json;

use crate::document::animation::RigTemplate;
use crate::host::StudioHost;
use crate::host::animgraph::{Joint, RigSummary, joints, placed, rigs, with_controls};
use crate::host::selection::InstanceRef;
use crate::i18n::tr;

/// Available rigs, the requested rig and built-in source rigs for retargeting.
#[derive(Serialize, Deserialize, AstraType)]
pub(crate) struct State {
    pub rigs: Vec<RigSummary>,
    /// The stock rigs (the character package's `Body`) a profile can retarget from.
    pub templates: Vec<String>,
    /// The rig whose controls are previewed live.
    pub preview: Option<InstanceRef>,
    pub rig: Option<RigDetail>,
}

/// One rig, in full.
#[derive(Serialize, Deserialize, AstraType)]
pub(crate) struct RigDetail {
    #[astra(id = "InstanceId")]
    pub id: InstanceId,
    pub name: String,
    pub path: String,
    /// The part every joint hangs from.
    pub root: String,
    /// True if the skeleton supports humanoid retargeting.
    pub human: bool,
    /// Played by an Animator, or the Character it is.
    pub animated: bool,
    pub joints: Vec<Joint>,
    pub controls: Vec<Control>,
    pub profile: Option<Profile>,
}

/// Procedural control definition.
#[derive(Clone, Copy, Serialize, Deserialize, AstraType)]
#[serde(rename_all = "camelCase")]
pub(crate) enum ControlKind {
    Ik,
    LookAt,
    Feet,
    Spring,
}

/// A procedural control of the rig.
#[derive(Serialize, Deserialize, AstraType)]
#[serde(rename_all = "camelCase")]
pub(crate) struct Control {
    #[astra(id = "InstanceId")]
    pub id: InstanceId,
    pub name: String,
    pub class: String,
    pub kind: ControlKind,
    pub enabled: bool,
    pub weight: f32,
    pub priority: i32,
    pub smooth_time: f32,
    /// Short description of the control.
    pub detail: String,
    /// Reason the operation is unavailable.
    pub problem: Option<String>,
    /// The ball it follows.
    pub target: Option<InstanceRef>,
}

/// A rig's retarget profile: how another rig's joints map onto it.
#[derive(Serialize, Deserialize, AstraType)]
#[serde(rename_all = "camelCase")]
pub(crate) struct Profile {
    #[astra(id = "InstanceId")]
    pub id: InstanceId,
    pub name: String,
    pub source: SourceRig,
    /// One per joint of the rig, in its order.
    pub entries: Vec<ProfileEntry>,
    pub mapped: usize,
    pub unmapped: usize,
    /// Degrees the source turns to face as the rig does.
    pub facing_yaw: f32,
    pub scale: f32,
    pub match_rest: bool,
    pub translation: bool,
}

/// Source rig captured for the retarget profile.
#[derive(Serialize, Deserialize, AstraType)]
pub(crate) struct SourceRig {
    pub name: String,
    pub joints: Vec<SourceJoint>,
    pub height: f32,
}

#[derive(Serialize, Deserialize, AstraType)]
pub(crate) struct SourceJoint {
    pub name: String,
    pub bone: Option<String>,
}

/// Retarget settings for a rig joint.
#[derive(Serialize, Deserialize, AstraType)]
#[serde(rename_all = "camelCase")]
pub(crate) struct ProfileEntry {
    /// The rig's joint (the part it moves).
    pub target: String,
    pub depth: usize,
    pub bone: Option<String>,
    /// The source joint it follows.
    pub source: Option<String>,
    pub source_bone: Option<String>,
    pub enabled: bool,
}

/// Source skeleton used by the retarget profile.
#[derive(Serialize, Deserialize, AstraType)]
#[serde(tag = "kind", rename_all = "camelCase")]
pub(crate) enum Source {
    Template {
        name: String,
    },
    Rig {
        #[astra(id = "InstanceId")]
        id: InstanceId,
    },
}

/// A change to a retarget profile.
#[derive(Serialize, Deserialize, AstraType)]
#[serde(tag = "op", rename_all = "camelCase")]
pub(crate) enum Edit {
    Map {
        target: String,
        source: String,
    },
    AutoMap,
    Facing {
        yaw: f32,
    },
    DetectFacing,
    FitScale,
    #[serde(rename_all = "camelCase")]
    Set {
        scale: Option<f32>,
        match_rest: Option<bool>,
        translation: Option<bool>,
    },
    Recapture {
        source: Source,
    },
}

#[derive(Serialize, Deserialize, AstraType)]
struct StateOf {
    id: Option<InstanceRef>,
}

#[derive(Serialize, Deserialize, AstraType)]
struct OfInstance {
    id: InstanceRef,
}

#[derive(Serialize, Deserialize, AstraType)]
struct AddControl {
    rig: InstanceRef,
    preset: String,
}

#[derive(Serialize, Deserialize, AstraType)]
struct SetControl {
    id: InstanceRef,
    enabled: Option<bool>,
    weight: Option<f32>,
    priority: Option<i32>,
}

#[derive(Serialize, Deserialize, AstraType)]
struct CreateProfile {
    rig: InstanceRef,
    source: Source,
}

#[derive(Serialize, Deserialize, AstraType)]
struct Retarget {
    id: InstanceRef,
    edit: Edit,
}

#[derive(Serialize, Deserialize, AstraType)]
struct Preview {
    rig: Option<InstanceRef>,
    on: bool,
}

#[derive(Serialize, Deserialize, AstraType)]
struct Tick {
    dt: f32,
}

fn refused(host: &StudioHost, error: anyhow::Error) -> HostFailure {
    let message = format!("{error:#}");
    host.push(
        json!({ "kind": "output", "text": message.clone(), "severity": "error", "source": "Rig" }),
    );
    HostFailure::new("refused", message)
}

pub(crate) static RIG: Domain<StudioHost, HostFailure> = Domain {
    name: "Rig",
    doc: "Inspects skeletons, configures retargeting and previews procedural rig controls.",
    source: "crates/studio/src/host/rig.rs",
    codes: &["malformed", "refused"],
    operations: &[
        operation!("rig.state" => "state", "Every rig, and the one `id` is inside.", StateOf => State,
            |host: &StudioHost, request: StateOf| Ok::<_, HostFailure>(host.rig_state(request.id.map(|id| id.0))), HostFailure::malformed),
        operation!("rig.of" => "of", "The rig an instance is inside.", OfInstance => Option<InstanceRef>,
            |host: &StudioHost, request: OfInstance| {
                let project = host.project.borrow();
                Ok::<_, HostFailure>(rig_of(project.document().arena(), request.id.0).map(InstanceRef))
            }, HostFailure::malformed),
        operation!("rig.addControl" => "addControl", "Adds a control from a preset: the control.", AddControl => InstanceRef,
            |host: &StudioHost, request: AddControl| host.add_control(request.rig.0, &request.preset).map(InstanceRef).map_err(|error| refused(host, error)), HostFailure::malformed),
        operation!("rig.setControl" => "setControl", "Turns a control on or off, or changes its weight or order.", SetControl => Nothing,
            |host: &StudioHost, request: SetControl| host.set_control(request).map(|()| Nothing).map_err(|error| refused(host, error)), HostFailure::malformed),
        operation!("rig.createProfile" => "createProfile", "Creates and returns a retarget profile for the rig using `source`.", CreateProfile => InstanceRef,
            |host: &StudioHost, request: CreateProfile| host.create_profile(request.rig.0, &request.source).map(InstanceRef).map_err(|error| refused(host, error)), HostFailure::malformed),
        operation!("rig.retarget" => "retarget", "Changes a retarget profile, as one undo step.", Retarget => Nothing,
            |host: &StudioHost, request: Retarget| host.retarget_edit(request.id.0, request.edit).map(|()| Nothing).map_err(|error| refused(host, error)), HostFailure::malformed),
        operation!("rig.preview" => "preview", "Previews a rig's controls live, or stops: the rig previewed.", Preview => Option<InstanceRef>,
            |host: &StudioHost, request: Preview| {
                host.rig_preview_stop();
                if request.on && let Some(rig) = request.rig {
                    host.rig_session.borrow_mut().preview = Some(rig.0);
                    host.rig_preview_tick(0.0);
                }
                Ok::<_, HostFailure>(host.rig_session.borrow().preview.map(InstanceRef))
            }, HostFailure::malformed),
        operation!("rig.tick" => "tick", "Steps the live preview by `dt` seconds.", Tick => Nothing,
            |host: &StudioHost, request: Tick| {
                host.rig_preview_tick(request.dt);
                Ok::<_, HostFailure>(Nothing)
            }, HostFailure::malformed),
        operation!("rig.bones" => "bones", "Every human bone's name.", () => Vec<String>,
            |_: &StudioHost, (): ()| Ok::<_, HostFailure>(HumanBone::ALL.iter().map(|bone| bone.name()).collect()), HostFailure::malformed),
    ],
    events: &[],
};

#[derive(Default)]
pub(super) struct RigSession {
    preview: Option<InstanceId>,
    states: HashMap<InstanceId, ControlState>,
}

pub(super) fn rig_of(arena: &InstanceArena, id: InstanceId) -> Option<InstanceId> {
    let mut at = Some(id);
    while let Some(current) = at {
        let node = arena.get(current)?;
        if arena
            .object(current)
            .is_some_and(|object| object.animator().is_some())
            && !RigLayout::from_arena(arena, current).is_empty()
        {
            return Some(current);
        }
        at = node.parent;
    }
    None
}

fn class_of(kind: RigControlKind) -> ClassId {
    match kind {
        RigControlKind::Ik => ClassId::IKControl,
        RigControlKind::LookAt => ClassId::LookAtControl,
        RigControlKind::FootPlacement => ClassId::FootPlacementControl,
        RigControlKind::Spring => ClassId::SpringControl,
    }
}

fn name_of(arena: &InstanceArena, id: Option<InstanceId>) -> Option<String> {
    id.and_then(|id| arena.get(id))
        .map(|node| node.name.clone())
}

fn describe(
    arena: &InstanceArena,
    layout: &RigLayout,
    control: &RigControlComponent,
) -> (String, Option<String>) {
    let spec = rig_runtime::control_spec(arena, layout, control);
    let target = name_of(arena, control.target).unwrap_or_else(|| {
        let at = control.target_position;
        format!("({:.1}, {:.1}, {:.1})", at.x, at.y, at.z)
    });
    match control.kind {
        RigControlKind::Ik => {
            let end = name_of(arena, control.end_effector);
            let problem = if control.end_effector.is_none() {
                Some(tr!("rig.actions.select_end_effector"))
            } else if spec.is_none() {
                Some(tr!("rig.messages.no_joint_controls_end_effector"))
            } else {
                None
            };
            (
                format!(
                    "{} → {target}",
                    end.unwrap_or_else(|| tr!("rig.labels.nothing"))
                ),
                problem,
            )
        }
        RigControlKind::LookAt => {
            let looks = match name_of(arena, control.end_effector) {
                Some(head) => tr!(
                    "rig.messages.head_head_target_target",
                    head = head,
                    target = target
                ),
                None => tr!("rig.messages.head_target_target", target = target),
            };
            (
                looks,
                spec.is_none()
                    .then(|| tr!("rig.labels.no_head_joint_found")),
            )
        }
        RigControlKind::FootPlacement => {
            let feet = match &spec {
                Some(ControlSpec::Feet { feet, .. }) => feet.len(),
                _ => 0,
            };
            (
                tr!("rig.counts.planted_feet", count = feet),
                (feet == 0).then(|| tr!("rig.messages.no_leg_joints_found_select_left_foot")),
            )
        }
        RigControlKind::Spring => {
            let end =
                name_of(arena, control.end_effector).unwrap_or_else(|| tr!("rig.labels.nothing"));
            (
                tr!(
                    "rig.messages.count_plural_one_spring_part_joint_other",
                    part = end,
                    count = control.chain_length
                ),
                spec.is_none()
                    .then(|| tr!("rig.actions.select_end_effector")),
            )
        }
    }
}

fn profile_of(
    arena: &InstanceArena,
    id: InstanceId,
    profile: &RetargetProfileDef,
    layout: &RigLayout,
) -> Profile {
    let target_bones = classify(layout);
    let source_layout = profile.source.layout();
    let source_bones = classify(&source_layout);
    let entries = layout
        .joints
        .iter()
        .enumerate()
        .map(|(index, joint)| {
            let entry = profile
                .entries
                .iter()
                .find(|entry| entry.target == joint.child);
            let source_bone = entry
                .and_then(|entry| profile.source.index_of(&entry.source))
                .and_then(|at| source_bones.get(at).copied().flatten());
            ProfileEntry {
                target: joint.child.clone(),
                depth: joint.depth,
                bone: target_bones[index].map(HumanBone::name),
                source: entry.map(|entry| entry.source.clone()),
                source_bone: source_bone.map(HumanBone::name),
                enabled: entry.is_none_or(|entry| entry.enabled),
            }
        })
        .collect();
    let mapped = profile
        .entries
        .iter()
        .filter(|entry| entry.enabled && layout.index_of(&entry.target).is_some())
        .count();
    let facing = profile.facing();
    let (axis, angle) = facing.to_axis_angle();
    let yaw = if axis.y < 0.0 { -angle } else { angle }.to_degrees();
    Profile {
        id,
        name: arena
            .get(id)
            .map(|node| node.name.clone())
            .unwrap_or_default(),
        source: SourceRig {
            name: profile.source.name.clone(),
            joints: profile
                .source
                .joints
                .iter()
                .enumerate()
                .map(|(at, joint)| SourceJoint {
                    name: joint.name.clone(),
                    bone: source_bones.get(at).copied().flatten().map(HumanBone::name),
                })
                .collect(),
            height: profile.source.height,
        },
        entries,
        mapped,
        unmapped: layout.len().saturating_sub(mapped),
        facing_yaw: (yaw * 10.0).round() / 10.0,
        scale: profile.scale,
        match_rest: profile.match_rest,
        translation: profile.translation,
    }
}

fn rig_detail(arena: &InstanceArena, rig: InstanceId) -> RigDetail {
    let layout = RigLayout::from_arena(arena, rig);
    let controls = arena
        .descendants(rig)
        .into_iter()
        .filter_map(|id| {
            let node = arena.get(id)?;
            let InstanceComponent::RigControl(control) = &node.component else {
                return None;
            };
            let (detail, problem) = describe(arena, &layout, control);
            Some(Control {
                id,
                name: node.name.clone(),
                class: node.class.name().to_owned(),
                kind: match control.kind {
                    RigControlKind::Ik => ControlKind::Ik,
                    RigControlKind::LookAt => ControlKind::LookAt,
                    RigControlKind::FootPlacement => ControlKind::Feet,
                    RigControlKind::Spring => ControlKind::Spring,
                },
                enabled: control.enabled,
                weight: control.weight,
                priority: control.priority,
                smooth_time: control.smooth_time,
                detail,
                problem,
                target: control.target.map(InstanceRef),
            })
        })
        .collect();
    let bones = classify(&layout);
    RigDetail {
        id: rig,
        name: arena
            .get(rig)
            .map(|node| node.name.clone())
            .unwrap_or_default(),
        path: arena.full_name(rig).unwrap_or_default(),
        root: layout.root_name.clone(),
        human: bones.iter().flatten().count() >= 4,
        animated: arena
            .object(rig)
            .is_some_and(|object| object.animator().is_some()),
        joints: joints(arena, rig),
        controls,
        profile: rig_runtime::retarget_profile(arena, rig)
            .map(|(id, profile)| profile_of(arena, id, &profile, &layout)),
    }
}

fn source_skeleton(arena: &InstanceArena, source: &Source) -> Result<SourceSkeleton> {
    match source {
        Source::Template { name } => template_skeleton(name),
        Source::Rig { id } => rig_skeleton(arena, *id),
    }
}

fn template_skeleton(template: &str) -> Result<SourceSkeleton> {
    {
        let template = RigTemplate::from_name(template).ok_or_else(|| {
            anyhow!(
                "{}",
                tr!("rig.errors.template_not_rig_template", template = template)
            )
        })?;
        let mut world = asterune_game_core::World::from_instance_arena(
            RuntimeContext::Studio,
            DataModel::new(RuntimeContext::Studio).instances,
        )
        .map_err(|error| {
            anyhow!(
                "{}",
                tr!(
                    "rig.errors.failed_build_template_template_error",
                    template = template.name(),
                    error = format!("{:?}", error)
                )
            )
        })?;
        let world_root = world.world_root_id();
        let built =
            build_rig(&mut world, world_root, &template.at(Vec3::ZERO)).ok_or_else(|| {
                anyhow!(
                    "{}",
                    tr!(
                        "rig.errors.failed_build_template_template",
                        template = template.name()
                    )
                )
            })?;
        let layout = RigLayout::from_arena(world.instances(), built.model);
        Ok(SourceSkeleton::capture(template.name(), &layout))
    }
}

fn rig_skeleton(arena: &InstanceArena, model: InstanceId) -> Result<SourceSkeleton> {
    let layout = RigLayout::from_arena(arena, model);
    if layout.is_empty() {
        return Err(anyhow!(
            "{}",
            tr!("rig.messages.source_rig_no_joints_retargeting")
        ));
    }
    let name = arena
        .get(model)
        .map(|node| node.name.clone())
        .unwrap_or_default();
    Ok(SourceSkeleton::capture(name, &layout))
}

fn part_size(arena: &InstanceArena, id: InstanceId) -> Vec3 {
    arena.object(id).map_or(Vec3::ONE, |object| object.size())
}

fn part_position(arena: &InstanceArena, id: InstanceId) -> Option<(Vec3, Quat)> {
    arena.world_pose(id).map(Into::into)
}

fn preset_control(
    arena: &InstanceArena,
    layout: &RigLayout,
    preset: &str,
    selected: Option<InstanceId>,
) -> Result<(RigControlComponent, String, Option<Vec3>)> {
    let bones = classify(layout);
    let joint_of = |wanted: HumanBone| bones.iter().position(|bone| *bone == Some(wanted));
    let limb = |side: Side, arm: bool| -> Result<(RigControlComponent, String, Option<Vec3>)> {
        let (upper, lower, end) = if arm {
            (
                HumanBone::UpperArm(side),
                HumanBone::LowerArm(side),
                HumanBone::Hand(side),
            )
        } else {
            (
                HumanBone::UpperLeg(side),
                HumanBone::LowerLeg(side),
                HumanBone::Foot(side),
            )
        };
        let label = format!(
            "{}{}",
            if side == Side::Left { "Left" } else { "Right" },
            if arm { "Arm" } else { "Leg" }
        );
        let upper = joint_of(upper).ok_or_else(|| {
            anyhow!(
                "{}",
                tr!("rig.messages.rig_no_label_reaching", label = label)
            )
        })?;
        let mut control = RigControlComponent::new(RigControlKind::Ik);
        control.chain_root = Some(layout.joints[upper].object1);
        match joint_of(lower) {
            Some(lower) => {
                control.end_effector = Some(layout.joints[lower].object1);
                control.chain_length = 2;
                control.end_effector_offset = joint_of(end)
                    .filter(|end| layout.joints[*end].up == Some(lower))
                    .map(|end| layout.joints[end].c0.translation)
                    .unwrap_or_else(|| {
                        Vec3::new(
                            0.0,
                            -part_size(arena, layout.joints[lower].object1).y * 0.5,
                            0.0,
                        )
                    });
            }
            None => {
                let part = layout.joints[upper].object1;
                control.end_effector = Some(part);
                control.chain_length = 1;
                control.end_effector_offset = Vec3::new(0.0, -part_size(arena, part).y * 0.5, 0.0);
            }
        }
        let reach = control
            .end_effector
            .and_then(|part| part_position(arena, part))
            .map(|(position, rotation)| position + rotation * control.end_effector_offset);
        Ok((control, format!("{label}IK"), reach))
    };
    match preset {
        "rightArm" => limb(Side::Right, true),
        "leftArm" => limb(Side::Left, true),
        "rightLeg" => limb(Side::Right, false),
        "leftLeg" => limb(Side::Left, false),
        "head" => {
            let head = joint_of(HumanBone::Head)
                .or_else(|| joint_of(HumanBone::Neck))
                .ok_or_else(|| anyhow!("{}", tr!("rig.labels.rig_no_head_joint")))?;
            let mut control = RigControlComponent::new(RigControlKind::LookAt);
            let part = layout.joints[head].object1;
            control.end_effector = Some(part);
            control.chain_length = 1;
            let ahead = part_position(arena, part)
                .map(|(position, rotation)| position + rotation * Vec3::new(0.0, 0.0, -6.0));
            Ok((control, "HeadLookAt".to_owned(), ahead))
        }
        "feet" => Ok((
            RigControlComponent::new(RigControlKind::FootPlacement),
            "FootPlacement".to_owned(),
            None,
        )),
        "spring" => {
            let end = selected
                .filter(|id| layout.index_of_part(*id).is_some())
                .ok_or_else(|| {
                    anyhow!(
                        "{}",
                        tr!("rig.messages.select_end_object_spring_chain_such_tail")
                    )
                })?;
            let mut control = RigControlComponent::new(RigControlKind::Spring);
            control.end_effector = Some(end);
            control.chain_length = layout
                .index_of_part(end)
                .map_or(1, |index| layout.ancestry(index).len().min(3))
                as u32;
            let name = format!(
                "{}Spring",
                arena
                    .get(end)
                    .map(|node| node.name.replace(' ', ""))
                    .unwrap_or_default()
            );
            Ok((control, name, None))
        }
        "ik" => {
            let end = selected
                .filter(|id| layout.index_of_part(*id).is_some())
                .ok_or_else(|| anyhow!("{}", tr!("rig.actions.select_reaching_object_first")))?;
            let mut control = RigControlComponent::new(RigControlKind::Ik);
            control.end_effector = Some(end);
            control.chain_length = 2;
            let reach = part_position(arena, end).map(|(position, _)| position);
            let name = format!(
                "{}IK",
                arena
                    .get(end)
                    .map(|node| node.name.replace(' ', ""))
                    .unwrap_or_default()
            );
            Ok((control, name, reach))
        }
        other => Err(anyhow!(
            "{}",
            tr!("rig.errors.unknown_control_preset_other", other = other)
        )),
    }
}

impl StudioHost {
    fn rig_state(&self, wanted: Option<InstanceId>) -> State {
        let project = self.project.borrow();
        let document = project.document();
        let arena = document.arena();
        let session = self.rig_session.borrow();
        State {
            rigs: rigs(arena),
            templates: RigTemplate::ALL
                .iter()
                .map(|template| template.name().to_owned())
                .collect(),
            preview: session.preview.map(InstanceRef),
            rig: wanted
                .and_then(|id| rig_of(arena, id))
                .map(|rig| rig_detail(arena, rig)),
        }
    }

    pub(super) fn rig_preview_tick(&self, dt: f32) {
        let Some(rig) = self.rig_session.borrow().preview else {
            return;
        };
        if self.graph_previewing() {
            return;
        }
        let project = self.project.borrow();
        let arena = project.document().arena();
        if arena.get(rig).is_none() {
            drop(project);
            self.rig_session.borrow_mut().preview = None;
            return;
        }
        let layout = self.animation.layout(project.document(), rig);
        let mut pose = Pose::rest(layout.len());
        let mut session = self.rig_session.borrow_mut();
        with_controls(
            arena,
            &layout,
            rig,
            &mut pose,
            dt.clamp(0.0, 0.1),
            &mut session.states,
        );
        let transforms = placed(arena, &layout, &pose.local);
        drop(session);
        drop(project);
        self.push_transforms(transforms);
    }

    fn rig_preview_stop(&self) {
        let rig = self.rig_session.borrow_mut().preview.take();
        if let Some(rig) = rig {
            let project = self.project.borrow();
            let arena = project.document().arena();
            let layout = self.animation.layout(project.document(), rig);
            let transforms = placed(arena, &layout, &Pose::rest(layout.len()).local);
            drop(project);
            self.push_transforms(transforms);
        }
        self.rig_session.borrow_mut().states.clear();
    }

    fn add_control(&self, rig: InstanceId, preset: &str) -> Result<InstanceId> {
        let (control, name, target_at) = {
            let project = self.project.borrow();
            let document = project.document();
            let arena = document.arena();
            let layout = RigLayout::from_arena(arena, rig);
            if layout.is_empty() {
                return Err(anyhow!("{}", tr!("rig.labels.rig_no_joints")));
            }
            let selected = document.selection().next();
            preset_control(arena, &layout, preset, selected)?
        };
        let id = {
            let mut project = self.project.borrow_mut();
            let document = project.document_mut();
            document.batched(
                format!("Add {}", class_of(control.kind).name()),
                |document| -> Result<InstanceId> {
                    let mut control = control;
                    if let Some(at) = target_at {
                        let ball = document.insert_object(
                            asterune_game_core::instance::object::Recipe::Empty,
                            Some(rig),
                        )?;
                        let ball_name = format!("{name}Target");
                        document.edit("Add Control Target", move |arena| -> Result<()> {
                            use asterune_game_core::instance::object::{
                                BuiltinComponent, Geometry, Pose, Renderable, Shape,
                            };
                            arena
                                .set_name(ball, ball_name)
                                .map_err(|error| anyhow!("{error:?}"))?;
                            arena
                                .add_builtin(
                                    ball,
                                    BuiltinComponent::Geometry(Geometry::primitive(
                                        Shape::Ball,
                                        Vec3::splat(0.6),
                                    )),
                                )
                                .map_err(|error| anyhow!("{error}"))?;
                            arena
                                .add_builtin(
                                    ball,
                                    BuiltinComponent::Renderable(Renderable {
                                        color: [0.62, 0.52, 0.98, 1.0],
                                        transparency: 0.35,
                                        ..Renderable::default()
                                    }),
                                )
                                .map_err(|error| anyhow!("{error}"))?;
                            arena.set_world_frame(ball, Pose::at(at));
                            Ok(())
                        })?;
                        control.target = Some(ball);
                    }
                    document.add_rig_control(rig, &name, control)
                },
            )?
        };
        self.announce_document();
        Ok(id)
    }

    fn set_control(&self, request: SetControl) -> Result<()> {
        let SetControl {
            id: InstanceRef(id),
            enabled,
            weight,
            priority,
        } = request;
        let coalesce = weight.is_some();
        let label = if enabled == Some(false) {
            "Turn Off Control"
        } else if enabled == Some(true) {
            "Turn On Control"
        } else {
            "Edit Control"
        };
        self.project.borrow_mut().document_mut().set_rig_control(
            id,
            label,
            coalesce,
            move |control| {
                if let Some(enabled) = enabled {
                    control.enabled = enabled;
                }
                if let Some(weight) = weight.filter(|value| value.is_finite()) {
                    control.weight = weight;
                }
                if let Some(priority) = priority {
                    control.priority = priority;
                }
            },
        )?;
        self.announce_document();
        Ok(())
    }

    fn create_profile(&self, rig: InstanceId, source: &Source) -> Result<InstanceId> {
        {
            let (profile, name) = {
                let project = self.project.borrow();
                let arena = project.document().arena();
                let layout = RigLayout::from_arena(arena, rig);
                if layout.is_empty() {
                    return Err(anyhow!(
                        "{}",
                        tr!("rig.messages.target_rig_no_joints_retargeting")
                    ));
                }
                if rig_runtime::retarget_profile(arena, rig).is_some() {
                    return Err(anyhow!(
                        "{}",
                        tr!("rig.messages.rig_already_retarget_profile")
                    ));
                }
                let source = source_skeleton(arena, source)?;
                let name = format!("From{}", source.name.replace(' ', ""));
                (build_profile(source, &layout), name)
            };
            let id = self
                .project
                .borrow_mut()
                .document_mut()
                .create_retarget_profile(rig, &name, profile)?;
            self.announce_document();
            Ok(id)
        }
    }

    fn retarget_edit(&self, id: InstanceId, edit: Edit) -> Result<()> {
        let (mut profile, layout) = {
            let project = self.project.borrow();
            let document = project.document();
            let profile = document
                .retarget_profile(id)
                .ok_or_else(|| anyhow!("{}", tr!("common.labels.profile_no_longer_exists")))?;
            let rig = document
                .arena()
                .get(id)
                .and_then(|node| node.parent)
                .and_then(|parent| rig_of(document.arena(), parent))
                .ok_or_else(|| anyhow!("{}", tr!("rig.errors.profile_must_inside_rig")))?;
            (
                (*profile).clone(),
                RigLayout::from_arena(document.arena(), rig),
            )
        };
        let label = match edit {
            Edit::Map { target, source } => {
                let (target, source) = (target.as_str(), source.as_str());
                if !source.is_empty() && profile.source.index_of(source).is_none() {
                    return Err(anyhow!(
                        "{}",
                        tr!(
                            "rig.errors.source_not_joint_name",
                            source = source,
                            name = profile.source.name
                        )
                    ));
                }
                profile.map(source, target);
                if source.is_empty() {
                    format!("Unmap {target}")
                } else {
                    format!("Map {target} to {source}")
                }
            }
            Edit::AutoMap => {
                profile.entries = auto_map(&profile.source, &layout);
                "Map Joints Automatically".to_owned()
            }
            Edit::Facing { yaw } => {
                profile.facing = Quat::from_rotation_y(yaw.to_radians()).to_array();
                "Turn Source Facing".to_owned()
            }
            Edit::DetectFacing => {
                let facing = detect_facing(&profile.source, &layout).ok_or_else(|| {
                    anyhow!(
                        "{}",
                        tr!("rig.errors.cannot_detect_rig_orientation_unrecognized_body_structure")
                    )
                })?;
                profile.facing = facing.to_array();
                "Detect Facing".to_owned()
            }
            Edit::FitScale => {
                profile.scale = height_ratio(&profile.source, &layout);
                "Fit Scale to Height".to_owned()
            }
            Edit::Set {
                scale,
                match_rest,
                translation,
            } => {
                if let Some(scale) = scale {
                    profile.scale = scale.clamp(0.01, 100.0);
                }
                if let Some(value) = match_rest {
                    profile.match_rest = value;
                }
                if let Some(value) = translation {
                    profile.translation = value;
                }
                "Edit Retarget Profile".to_owned()
            }
            Edit::Recapture { source } => {
                let source = {
                    let project = self.project.borrow();
                    source_skeleton(project.document().arena(), &source)?
                };
                profile.entries = auto_map(&source, &layout);
                profile.source = source;
                "Change Source Rig".to_owned()
            }
        };
        self.project
            .borrow_mut()
            .document_mut()
            .set_retarget_profile(id, profile, &label)?;
        self.announce_document();
        Ok(())
    }
}
