use glam::Vec3;
use serde::{Deserialize, Serialize};

use super::controls::{ControlSpec, ControlState, FootSpec, GroundProbe, IkSolver, apply_control};
use super::pose::{Pose, RigLayout, Transform};

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct PointParams {
    pub x: String,
    pub y: String,
    pub z: String,
}

impl PointParams {
    fn read(&self, param: &dyn Fn(&str) -> Option<f32>) -> Option<Vec3> {
        let point = Vec3::new(param(&self.x)?, param(&self.y)?, param(&self.z)?);
        point.is_finite().then_some(point)
    }

    fn names(&self) -> [&str; 3] {
        [&self.x, &self.y, &self.z]
    }

    fn rename(&mut self, from: &str, to: &str) {
        for name in [&mut self.x, &mut self.y, &mut self.z] {
            if name == from {
                *name = to.to_owned();
            }
        }
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Leg {
    pub chain: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub foot: Option<String>,
    #[serde(default)]
    pub sole: [f32; 3],
}

fn forward() -> [f32; 3] {
    [0.0, 0.0, -1.0]
}

fn max_yaw() -> f32 {
    70.0
}

fn max_pitch() -> f32 {
    40.0
}

fn step_height() -> f32 {
    0.5
}

fn yes() -> bool {
    true
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "camelCase")]
pub enum IkDef {
    #[serde(rename_all = "camelCase")]
    TwoBone {
        name: String,
        upper: String,
        lower: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        end: Option<String>,
        target: PointParams,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        pole: Option<PointParams>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        weight: Option<String>,
        #[serde(default)]
        smooth: f32,
    },
    #[serde(rename_all = "camelCase")]
    LookAt {
        name: String,
        joints: Vec<String>,
        target: PointParams,
        #[serde(default = "forward")]
        forward: [f32; 3],
        #[serde(default = "max_yaw")]
        max_yaw: f32,
        #[serde(default = "max_pitch")]
        max_pitch: f32,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        weight: Option<String>,
        #[serde(default)]
        smooth: f32,
    },
    #[serde(rename_all = "camelCase")]
    FootPlacement {
        name: String,
        legs: Vec<Leg>,
        #[serde(default = "step_height")]
        height: f32,
        #[serde(default)]
        align: bool,
        #[serde(default = "yes")]
        pelvis: bool,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        weight: Option<String>,
        #[serde(default)]
        smooth: f32,
    },
    #[serde(rename_all = "camelCase")]
    Stride {
        name: String,
        hips: String,
        spine: Vec<String>,
        heading: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        weight: Option<String>,
        #[serde(default)]
        smooth: f32,
    },
}

impl IkDef {
    pub fn name(&self) -> &str {
        match self {
            Self::TwoBone { name, .. }
            | Self::LookAt { name, .. }
            | Self::FootPlacement { name, .. }
            | Self::Stride { name, .. } => name,
        }
    }

    fn weight(&self) -> Option<&str> {
        match self {
            Self::TwoBone { weight, .. }
            | Self::LookAt { weight, .. }
            | Self::FootPlacement { weight, .. }
            | Self::Stride { weight, .. } => weight.as_deref(),
        }
    }

    fn smooth(&self) -> f32 {
        match self {
            Self::TwoBone { smooth, .. }
            | Self::LookAt { smooth, .. }
            | Self::FootPlacement { smooth, .. }
            | Self::Stride { smooth, .. } => smooth.max(0.0),
        }
    }

    pub fn parameters(&self) -> Vec<&str> {
        let mut names: Vec<&str> = self.weight().into_iter().collect();
        match self {
            Self::TwoBone { target, pole, .. } => {
                names.extend(target.names());
                if let Some(pole) = pole {
                    names.extend(pole.names());
                }
            }
            Self::LookAt { target, .. } => names.extend(target.names()),
            Self::FootPlacement { .. } => {}
            Self::Stride { heading, .. } => names.push(heading),
        }
        names
    }

    pub fn rename_param(&mut self, from: &str, to: &str) {
        let weight = match self {
            Self::TwoBone {
                target,
                pole,
                weight,
                ..
            } => {
                target.rename(from, to);
                if let Some(pole) = pole {
                    pole.rename(from, to);
                }
                weight
            }
            Self::LookAt { target, weight, .. } => {
                target.rename(from, to);
                weight
            }
            Self::FootPlacement { weight, .. } => weight,
            Self::Stride {
                heading, weight, ..
            } => {
                if heading == from {
                    *heading = to.to_owned();
                }
                weight
            }
        };
        if weight.as_deref() == Some(from) {
            *weight = Some(to.to_owned());
        }
    }

    fn spec(&self, layout: &RigLayout, param: &dyn Fn(&str) -> Option<f32>) -> Option<ControlSpec> {
        let joint = |track: &str| layout.index_of(track);
        Some(match self {
            Self::TwoBone {
                upper,
                lower,
                end,
                target,
                pole,
                ..
            } => {
                let (upper, lower) = (joint(upper)?, joint(lower)?);
                let end_offset = match end {
                    Some(end) => layout.joints[joint(end)?].c0.translation,
                    None => Vec3::ZERO,
                };
                ControlSpec::Ik {
                    chain: vec![upper, lower],
                    end_offset,
                    target: target.read(param)?,
                    rotation: None,
                    pole: pole.as_ref().and_then(|pole| pole.read(param)),
                    solver: IkSolver::TwoBone,
                }
            }
            Self::LookAt {
                joints,
                target,
                forward,
                max_yaw,
                max_pitch,
                ..
            } => ControlSpec::LookAt {
                chain: joints
                    .iter()
                    .map(|track| joint(track))
                    .collect::<Option<Vec<_>>>()?,
                axis: Vec3::from_array(*forward),
                target: target.read(param)?,
                max_yaw: max_yaw.to_radians(),
                max_pitch: max_pitch.to_radians(),
            },
            Self::FootPlacement {
                legs,
                height,
                align,
                pelvis,
                ..
            } => ControlSpec::Feet {
                feet: legs
                    .iter()
                    .map(|leg| {
                        Some(FootSpec {
                            chain: leg
                                .chain
                                .iter()
                                .map(|track| joint(track))
                                .collect::<Option<Vec<_>>>()?,
                            foot: match &leg.foot {
                                Some(foot) => Some(joint(foot)?),
                                None => None,
                            },
                            sole: Vec3::from_array(leg.sole),
                        })
                    })
                    .collect::<Option<Vec<_>>>()?,
                height: *height,
                align: *align,
                pelvis: *pelvis,
            },
            Self::Stride {
                hips,
                spine,
                heading,
                ..
            } => ControlSpec::Stride {
                hips: joint(hips)?,
                spine: spine
                    .iter()
                    .map(|track| joint(track))
                    .collect::<Option<Vec<_>>>()?,
                heading: param(heading)?.to_radians(),
            },
        })
    }
}

#[allow(clippy::too_many_arguments)]
pub fn apply(
    nodes: &[IkDef],
    param: &dyn Fn(&str) -> Option<f32>,
    layout: &RigLayout,
    root: Transform,
    dt: f32,
    states: &mut Vec<ControlState>,
    ground: &mut dyn GroundProbe,
    pose: &mut Pose,
) {
    states.resize_with(nodes.len(), ControlState::default);
    for (node, state) in nodes.iter().zip(states.iter_mut()) {
        let weight = node.weight().map_or(Some(1.0), param).unwrap_or(0.0);
        if weight <= 1.0e-4 {
            state.reset();
            continue;
        }
        let Some(spec) = node.spec(layout, param) else {
            continue;
        };
        apply_control(
            layout,
            root,
            pose,
            &spec,
            weight,
            node.smooth(),
            dt,
            state,
            ground,
        );
    }
}

#[cfg(test)]
mod tests {
    use std::collections::HashMap;

    use glam::Quat;

    use super::*;
    use crate::animation::controls::NoGround;
    use crate::animation::pose::LayoutJoint;
    use crate::instance::InstanceId;

    fn rig(rows: &[(&str, Option<usize>, Vec3)]) -> RigLayout {
        let mut joints: Vec<LayoutJoint> = Vec::new();
        for (index, (name, up, offset)) in rows.iter().enumerate() {
            joints.push(LayoutJoint {
                motor: 100 + index as InstanceId,
                name: format!("{name}Joint"),
                parent: up.map_or("Root".to_owned(), |up| rows[up].0.to_owned()),
                child: (*name).to_owned(),
                object0: up.map_or(1, |up| 200 + up as InstanceId),
                object1: 200 + index as InstanceId,
                up: *up,
                c0: Transform::new(*offset, Quat::IDENTITY),
                c1: Transform::IDENTITY,
                depth: up.map_or(0, |up| joints[up].depth + 1),
            });
        }
        let mut layout = RigLayout::from_joints(joints);
        layout.root = Some(1);
        layout
    }

    fn params(values: &[(&str, f32)]) -> HashMap<String, f32> {
        values
            .iter()
            .map(|(name, value)| ((*name).to_owned(), *value))
            .collect()
    }

    fn point(name: &str) -> PointParams {
        PointParams {
            x: format!("{name}X"),
            y: format!("{name}Y"),
            z: format!("{name}Z"),
        }
    }

    fn run(
        nodes: &[IkDef],
        values: &HashMap<String, f32>,
        layout: &RigLayout,
        root: Transform,
        ground: &mut dyn GroundProbe,
    ) -> Vec<Transform> {
        let mut pose = Pose::rest(layout.len());
        let mut states = Vec::new();
        apply(
            nodes,
            &|name| values.get(name).copied(),
            layout,
            root,
            1.0 / 60.0,
            &mut states,
            ground,
            &mut pose,
        );
        layout.world(&pose.local, root)
    }

    fn leg() -> RigLayout {
        rig(&[
            ("Thigh", None, Vec3::new(0.0, 1.0, 0.0)),
            ("Shin", Some(0), Vec3::new(0.0, -0.5, 0.0)),
            ("Foot", Some(1), Vec3::new(0.0, -0.5, 0.0)),
        ])
    }

    fn reach(target: Vec3, weight: Option<f32>) -> Vec<Transform> {
        let mut values = params(&[
            ("GoalX", target.x),
            ("GoalY", target.y),
            ("GoalZ", target.z),
            ("KneeX", 0.0),
            ("KneeY", 0.5),
            ("KneeZ", -1.0),
        ]);
        if let Some(weight) = weight {
            values.insert("Reach".into(), weight);
        }
        let node = IkDef::TwoBone {
            name: "Leg".into(),
            upper: "Thigh".into(),
            lower: "Shin".into(),
            end: Some("Foot".into()),
            target: point("Goal"),
            pole: Some(point("Knee")),
            weight: weight.map(|_| "Reach".to_owned()),
            smooth: 0.0,
        };
        run(&[node], &values, &leg(), Transform::IDENTITY, &mut NoGround)
    }

    #[test]
    fn two_bone_node_reaches_parameter_target() {
        let target = Vec3::new(0.1, 0.3, -0.2);
        let parts = reach(target, None);
        assert!(
            parts[2].translation.distance(target) < 2.0e-3,
            "the foot reaches: {:?}",
            parts[2].translation
        );
        assert!(
            parts[1].translation.z < -0.05,
            "the knee bends toward the pole: {:?}",
            parts[1].translation
        );
        let rest = reach(target, Some(0.0));
        assert!(
            rest[2].translation.distance(Vec3::ZERO) < 1.0e-5,
            "at weight 0 nothing moves"
        );
        let half = reach(target, Some(0.5));
        let (none, full) = (
            Vec3::ZERO.distance(target),
            parts[2].translation.distance(target),
        );
        let between = half[2].translation.distance(target);
        assert!(
            between < none && between > full,
            "half weight goes part way: {between}"
        );
    }

    #[test]
    fn look_at_node_turns_head_within_limit() {
        let layout = rig(&[
            ("Torso", None, Vec3::new(0.0, 1.0, 0.0)),
            ("Head", Some(0), Vec3::new(0.0, 0.5, 0.0)),
        ]);
        let node = |joints: &[&str]| IkDef::LookAt {
            name: "Look".into(),
            joints: joints.iter().map(|joint| (*joint).to_owned()).collect(),
            target: point("Look"),
            forward: forward(),
            max_yaw: 70.0,
            max_pitch: 40.0,
            weight: Some("LookWeight".into()),
            smooth: 0.0,
        };
        let facing = |parts: &[Transform], index: usize| parts[index].rotation * Vec3::NEG_Z;
        let target = Vec3::new(-1.0, 1.5, -3.0);
        let values = params(&[
            ("LookX", target.x),
            ("LookY", target.y),
            ("LookZ", target.z),
            ("LookWeight", 1.0),
        ]);
        let parts = run(
            &[node(&["Head"])],
            &values,
            &layout,
            Transform::IDENTITY,
            &mut NoGround,
        );
        assert!(facing(&parts, 1).dot((target - parts[1].translation).normalize()) > 0.999);
        let values = params(&[
            ("LookX", 5.0),
            ("LookY", 1.5),
            ("LookZ", 0.0),
            ("LookWeight", 1.0),
        ]);
        let parts = run(
            &[node(&["Torso", "Head"])],
            &values,
            &layout,
            Transform::IDENTITY,
            &mut NoGround,
        );
        let turned = facing(&parts, 1).angle_between(Vec3::NEG_Z).to_degrees();
        assert!((turned - 70.0).abs() < 0.5, "turned {turned}°");
        let torso = facing(&parts, 0).angle_between(Vec3::NEG_Z).to_degrees();
        assert!((torso - 35.0).abs() < 1.0, "the torso took half: {torso}°");
        let values = params(&[
            ("LookX", 5.0),
            ("LookY", 1.5),
            ("LookZ", 0.0),
            ("LookWeight", 0.0),
        ]);
        let parts = run(
            &[node(&["Head"])],
            &values,
            &layout,
            Transform::IDENTITY,
            &mut NoGround,
        );
        assert!(facing(&parts, 1).dot(Vec3::NEG_Z) > 0.9999);
    }

    struct Step(f32);

    impl GroundProbe for Step {
        fn cast(&mut self, origin: Vec3, direction: Vec3) -> Option<(Vec3, Vec3)> {
            let floor = if origin.x < 0.0 { self.0 } else { 0.0 };
            let t = (floor - origin.y) / direction.y;
            (0.0..=1.0)
                .contains(&t)
                .then(|| (origin + direction * t, Vec3::Y))
        }
    }

    #[test]
    fn foot_placement_aligns_each_foot_to_ground() {
        let layout = rig(&[
            ("Hips", None, Vec3::new(0.0, 1.0, 0.0)),
            ("LeftThigh", Some(0), Vec3::new(-0.2, 0.0, 0.0)),
            ("LeftShin", Some(1), Vec3::new(0.0, -0.5, 0.0)),
            ("LeftFoot", Some(2), Vec3::new(0.0, -0.5, 0.0)),
            ("RightThigh", Some(0), Vec3::new(0.2, 0.0, 0.0)),
            ("RightShin", Some(4), Vec3::new(0.0, -0.5, 0.0)),
            ("RightFoot", Some(5), Vec3::new(0.0, -0.5, 0.0)),
        ]);
        let node = IkDef::FootPlacement {
            name: "Feet".into(),
            legs: ["Left", "Right"]
                .map(|side| Leg {
                    chain: vec![format!("{side}Thigh"), format!("{side}Shin")],
                    foot: Some(format!("{side}Foot")),
                    sole: [0.0; 3],
                })
                .to_vec(),
            height: 0.5,
            align: false,
            pelvis: true,
            weight: None,
            smooth: 0.0,
        };
        let root = Transform::new(Vec3::new(0.1, 0.0, 0.0), Quat::IDENTITY);
        let none = HashMap::new();
        let parts = run(
            std::slice::from_ref(&node),
            &none,
            &layout,
            root,
            &mut Step(0.2),
        );
        assert!(
            (parts[3].translation.y - 0.2).abs() < 2.0e-3,
            "the left foot on the step: {:?}",
            parts[3].translation
        );
        assert!(
            parts[6].translation.y.abs() < 2.0e-3,
            "the right on the floor: {:?}",
            parts[6].translation
        );
        let parts = run(
            std::slice::from_ref(&node),
            &none,
            &layout,
            root,
            &mut Step(-0.2),
        );
        assert!(
            (parts[3].translation.y + 0.2).abs() < 2.0e-3,
            "the left foot in the hole: {:?}",
            parts[3].translation
        );
        assert!(
            parts[6].translation.y.abs() < 2.0e-3,
            "the right on the floor: {:?}",
            parts[6].translation
        );
        assert!(
            parts[0].translation.y < 0.85,
            "the pelvis dropped: {:?}",
            parts[0].translation
        );
    }

    #[test]
    fn stride_turns_hips_and_not_chest() {
        let layout = rig(&[
            ("Hips", None, Vec3::Y),
            ("Leg", Some(0), Vec3::new(0.1, 0.0, 0.0)),
            ("Spine", Some(0), Vec3::new(0.0, 0.2, 0.0)),
            ("Chest", Some(2), Vec3::new(0.0, 0.2, 0.0)),
        ]);
        let node = IkDef::Stride {
            name: "Stride".into(),
            hips: "Hips".into(),
            spine: vec!["Spine".into(), "Chest".into()],
            heading: "Heading".into(),
            weight: None,
            smooth: 0.0,
        };
        assert_eq!(node.parameters(), ["Heading"]);
        let root = Transform::new(Vec3::ZERO, Quat::from_rotation_y(-1.2));
        let values = params(&[("Heading", 60.0)]);
        let mut pose = Pose::rest(layout.len());
        apply(
            &[node],
            &|name| values.get(name).copied(),
            &layout,
            root,
            0.0,
            &mut Vec::new(),
            &mut NoGround,
            &mut pose,
        );
        let world = layout.world(&pose.local, root);
        let left = |index: usize| {
            let ahead = root.rotation.inverse() * world[index].rotation * Vec3::NEG_Z;
            (-ahead.x).atan2(-ahead.z).to_degrees()
        };
        for (joint, wanted) in [(0, 60.0), (1, 60.0), (2, 30.0), (3, 0.0)] {
            assert!(
                (left(joint) - wanted).abs() < 0.01,
                "{joint}: {}",
                left(joint)
            );
        }
        assert!(world[0].translation.abs_diff_eq(Vec3::Y, 1e-5));
    }
}
