use glam::{Quat, Vec3};

use super::pose::{Pose, RigLayout, Transform};
use crate::instance::InstanceId;

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub enum IkSolver {
    #[default]
    Auto,
    TwoBone,
    Fabrik,
    Ccd,
}

impl IkSolver {
    pub const ALL: &'static [IkSolver] = &[Self::Auto, Self::TwoBone, Self::Fabrik, Self::Ccd];

    pub fn name(self) -> &'static str {
        match self {
            Self::Auto => "Auto",
            Self::TwoBone => "TwoBone",
            Self::Fabrik => "FABRIK",
            Self::Ccd => "CCD",
        }
    }

    pub fn value(self) -> u8 {
        self as u8
    }

    pub fn from_value(value: u8) -> Self {
        Self::ALL
            .get(usize::from(value))
            .copied()
            .unwrap_or_default()
    }
}

pub trait GroundProbe {
    fn cast(&mut self, origin: Vec3, direction: Vec3) -> Option<(Vec3, Vec3)>;
}

pub struct NoGround;

impl GroundProbe for NoGround {
    fn cast(&mut self, _origin: Vec3, _direction: Vec3) -> Option<(Vec3, Vec3)> {
        None
    }
}

pub struct Floor(pub f32);

impl GroundProbe for Floor {
    fn cast(&mut self, origin: Vec3, direction: Vec3) -> Option<(Vec3, Vec3)> {
        if direction.y.abs() <= f32::EPSILON {
            return None;
        }
        let t = (self.0 - origin.y) / direction.y;
        (0.0..=1.0)
            .contains(&t)
            .then(|| (origin + direction * t, Vec3::Y))
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct FootSpec {
    pub chain: Vec<usize>,
    pub foot: Option<usize>,
    pub sole: Vec3,
}

impl FootSpec {
    fn lowest(&self) -> Option<usize> {
        self.foot.or_else(|| self.chain.last().copied())
    }
}

#[derive(Clone, Debug, PartialEq)]
pub enum ControlSpec {
    Ik {
        chain: Vec<usize>,
        end_offset: Vec3,
        target: Vec3,
        rotation: Option<Quat>,
        pole: Option<Vec3>,
        solver: IkSolver,
    },
    LookAt {
        chain: Vec<usize>,
        axis: Vec3,
        target: Vec3,
        max_yaw: f32,
        max_pitch: f32,
    },
    Feet {
        feet: Vec<FootSpec>,
        height: f32,
        align: bool,
        pelvis: bool,
    },
    Spring {
        chain: Vec<usize>,
        stiffness: f32,
        damping: f32,
        gravity: Vec3,
    },
    Stride {
        hips: usize,
        spine: Vec<usize>,
        heading: f32,
    },
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct ControlState {
    target: Option<Vec3>,
    pelvis: f32,
    feet: Vec<f32>,
    springs: Vec<(Vec3, Vec3)>,
}

impl ControlState {
    pub fn reset(&mut self) {
        *self = Self::default();
    }
}

pub fn chain_between(
    layout: &RigLayout,
    root: Option<InstanceId>,
    end: InstanceId,
    length: usize,
) -> Vec<usize> {
    let Some(tip) = layout.index_of_part(end) else {
        return Vec::new();
    };
    let ancestry = layout.ancestry(tip);
    let mut chain: Vec<usize> = match root.and_then(|root| layout.index_of_part(root)) {
        Some(stop) => match ancestry.iter().position(|index| *index == stop) {
            Some(at) => ancestry[..=at].to_vec(),
            None => ancestry.into_iter().take(length.max(1)).collect(),
        },
        None => ancestry.into_iter().take(length.max(1)).collect(),
    };
    chain.reverse();
    chain
}

pub fn apply_control(
    layout: &RigLayout,
    root: Transform,
    pose: &mut Pose,
    spec: &ControlSpec,
    weight: f32,
    smooth: f32,
    dt: f32,
    state: &mut ControlState,
    ground: &mut dyn GroundProbe,
) {
    let weight = if weight.is_finite() {
        weight.clamp(0.0, 1.0)
    } else {
        0.0
    };
    if weight <= 0.0 || pose.len() != layout.len() {
        return;
    }
    let before = pose.local.clone();
    let mut local = pose.local.clone();
    match spec {
        ControlSpec::Ik {
            chain,
            end_offset,
            target,
            rotation,
            pole,
            solver,
        } => {
            let target = smoothed(state, *target, smooth, dt);
            solve_chain(
                layout,
                root,
                &mut local,
                chain,
                *end_offset,
                target,
                *pole,
                *solver,
            );
            if let Some(rotation) = rotation
                && let Some(&last) = chain.last()
            {
                turn_part_to(layout, root, &mut local, last, *rotation);
            }
        }
        ControlSpec::LookAt {
            chain,
            axis,
            target,
            max_yaw,
            max_pitch,
        } => {
            let target = smoothed(state, *target, smooth, dt);
            look_at(
                layout, root, &mut local, chain, *axis, target, *max_yaw, *max_pitch,
            );
        }
        ControlSpec::Feet {
            feet,
            height,
            align,
            pelvis,
        } => place_feet(
            layout, root, &mut local, feet, *height, *align, *pelvis, smooth, dt, state, ground,
        ),
        ControlSpec::Spring {
            chain,
            stiffness,
            damping,
            gravity,
        } => spring(
            layout, root, &mut local, chain, *stiffness, *damping, *gravity, dt, state,
        ),
        ControlSpec::Stride {
            hips,
            spine,
            heading,
        } => {
            let heading = smoothed(state, Vec3::X * *heading, smooth, dt).x;
            let turn = |angle: f32| {
                Quat::from_axis_angle((root.rotation * Vec3::Y).normalize_or(Vec3::Y), angle)
            };
            turn_joint(layout, root, &mut local, *hips, turn(heading));
            for index in spine {
                let back = turn(-heading / spine.len() as f32);
                turn_joint(layout, root, &mut local, *index, back);
            }
        }
    }
    for index in 0..local.len() {
        if !local[index].is_finite() {
            continue;
        }
        if local[index] != before[index] {
            pose.local[index] = before[index].lerp(local[index], weight);
            pose.cover[index] = pose.cover[index].max(weight);
        }
    }
}

fn smoothed(state: &mut ControlState, target: Vec3, smooth: f32, dt: f32) -> Vec3 {
    if !target.is_finite() {
        return state.target.unwrap_or(Vec3::ZERO);
    }
    let next = match state.target {
        Some(previous) if smooth > 1.0e-4 && dt > 0.0 => {
            previous.lerp(target, 1.0 - (-dt / smooth).exp())
        }
        _ => target,
    };
    state.target = Some(next);
    next
}

fn turn_joint(
    layout: &RigLayout,
    root: Transform,
    local: &mut [Transform],
    index: usize,
    turn: Quat,
) {
    let world = layout.world(local, root);
    let parent = layout.parent_world(&world, index, root);
    let pivot = layout.joints[index].frame(parent).translation;
    let part = world[index];
    let turned = Transform::new(
        pivot + turn * (part.translation - pivot),
        (turn * part.rotation).normalize(),
    );
    local[index] = layout.joints[index].local(parent, turned);
}

fn turn_part_to(
    layout: &RigLayout,
    root: Transform,
    local: &mut [Transform],
    index: usize,
    rotation: Quat,
) {
    if !rotation.is_finite() {
        return;
    }
    let world = layout.world(local, root);
    let turn = (rotation.normalize() * world[index].rotation.inverse()).normalize();
    turn_joint(layout, root, local, index, turn);
}

fn chain_points(
    layout: &RigLayout,
    root: Transform,
    local: &[Transform],
    chain: &[usize],
    end_offset: Vec3,
) -> Vec<Vec3> {
    let world = layout.world(local, root);
    let mut points: Vec<Vec3> = chain
        .iter()
        .map(|index| layout.pivot(&world, *index, root))
        .collect();
    if let Some(&last) = chain.last() {
        points.push(world[last].point(end_offset));
    }
    points
}

fn follow_points(
    layout: &RigLayout,
    root: Transform,
    local: &mut [Transform],
    chain: &[usize],
    end_offset: Vec3,
    solved: &[Vec3],
) {
    for (step, index) in chain.iter().enumerate() {
        let current = chain_points(layout, root, local, chain, end_offset);
        let from = current[step + 1] - current[step];
        let to = solved[step + 1] - solved[step];
        if from.length_squared() <= 1.0e-10 || to.length_squared() <= 1.0e-10 {
            continue;
        }
        let turn = Quat::from_rotation_arc(from.normalize(), to.normalize());
        if turn.is_finite() {
            turn_joint(layout, root, local, *index, turn);
        }
    }
}

fn solve_chain(
    layout: &RigLayout,
    root: Transform,
    local: &mut [Transform],
    chain: &[usize],
    end_offset: Vec3,
    target: Vec3,
    pole: Option<Vec3>,
    solver: IkSolver,
) {
    if chain.is_empty() || !target.is_finite() {
        return;
    }
    let points = chain_points(layout, root, local, chain, end_offset);
    let solver = match solver {
        IkSolver::Auto if chain.len() == 2 => IkSolver::TwoBone,
        IkSolver::Auto => IkSolver::Fabrik,
        IkSolver::TwoBone if chain.len() != 2 => IkSolver::Fabrik,
        other => other,
    };
    match solver {
        IkSolver::TwoBone => {
            let solved = two_bone(&points, target, pole);
            follow_points(layout, root, local, chain, end_offset, &solved);
        }
        IkSolver::Fabrik | IkSolver::Auto => {
            let solved = fabrik(&points, target, pole);
            follow_points(layout, root, local, chain, end_offset, &solved);
        }
        IkSolver::Ccd => ccd(layout, root, local, chain, end_offset, target),
    }
}

pub fn two_bone(points: &[Vec3], target: Vec3, pole: Option<Vec3>) -> Vec<Vec3> {
    let (a, b, c) = (points[0], points[1], points[2]);
    let upper = (b - a).length();
    let lower = (c - b).length();
    let reach = target - a;
    let distance = reach.length();
    if upper <= 1.0e-5 || lower <= 1.0e-5 || distance <= 1.0e-5 {
        return points.to_vec();
    }
    let direction = reach / distance;
    let distance = distance.clamp((upper - lower).abs() + 1.0e-4, upper + lower - 1.0e-4);
    let hint = pole.unwrap_or(b) - a;
    let mut bend = hint - direction * hint.dot(direction);
    if bend.length_squared() <= 1.0e-8 {
        bend = (b - a) - direction * (b - a).dot(direction);
    }
    if bend.length_squared() <= 1.0e-8 {
        bend = direction.any_orthonormal_vector();
    }
    let bend = bend.normalize();
    let cos = ((upper * upper + distance * distance - lower * lower) / (2.0 * upper * distance))
        .clamp(-1.0, 1.0);
    let sin = (1.0 - cos * cos).max(0.0).sqrt();
    let knee = a + direction * (upper * cos) + bend * (upper * sin);
    vec![a, knee, a + direction * distance]
}

const FABRIK_PASSES: usize = 16;
const FABRIK_TOLERANCE: f32 = 2.8e-4;

pub fn fabrik(points: &[Vec3], target: Vec3, pole: Option<Vec3>) -> Vec<Vec3> {
    let count = points.len();
    if count < 2 {
        return points.to_vec();
    }
    let lengths: Vec<f32> = points
        .windows(2)
        .map(|pair| (pair[1] - pair[0]).length())
        .collect();
    let total: f32 = lengths.iter().sum();
    let base = points[0];
    let mut solved = points.to_vec();
    if (target - base).length() >= total {
        let direction = (target - base).normalize_or_zero();
        for index in 1..count {
            solved[index] = solved[index - 1] + direction * lengths[index - 1];
        }
        return solved;
    }
    for _ in 0..FABRIK_PASSES {
        if solved[count - 1].distance(target) <= FABRIK_TOLERANCE {
            break;
        }
        solved[count - 1] = target;
        for index in (0..count - 1).rev() {
            let direction = (solved[index] - solved[index + 1]).normalize_or_zero();
            solved[index] = solved[index + 1] + direction * lengths[index];
        }
        solved[0] = base;
        for index in 1..count {
            let direction = (solved[index] - solved[index - 1]).normalize_or_zero();
            solved[index] = solved[index - 1] + direction * lengths[index - 1];
        }
    }
    if let Some(pole) = pole.filter(|pole| pole.is_finite()) {
        for index in 1..count - 1 {
            let (before, after) = (solved[index - 1], solved[index + 1]);
            let axis = (after - before).normalize_or_zero();
            if axis == Vec3::ZERO {
                continue;
            }
            let flat = |point: Vec3| {
                let offset = point - before;
                offset - axis * offset.dot(axis)
            };
            let (joint, toward) = (flat(solved[index]), flat(pole));
            if joint.length_squared() <= 1.0e-8 || toward.length_squared() <= 1.0e-8 {
                continue;
            }
            let turn = Quat::from_rotation_arc(joint.normalize(), toward.normalize());
            solved[index] = before + turn * (solved[index] - before);
        }
    }
    solved
}

fn ccd(
    layout: &RigLayout,
    root: Transform,
    local: &mut [Transform],
    chain: &[usize],
    end_offset: Vec3,
    target: Vec3,
) {
    for _ in 0..FABRIK_PASSES {
        for step in (0..chain.len()).rev() {
            let points = chain_points(layout, root, local, chain, end_offset);
            let end = *points.last().unwrap_or(&target);
            if end.distance(target) <= FABRIK_TOLERANCE {
                return;
            }
            let pivot = points[step];
            let (from, to) = (end - pivot, target - pivot);
            if from.length_squared() <= 1.0e-10 || to.length_squared() <= 1.0e-10 {
                continue;
            }
            let turn = Quat::from_rotation_arc(from.normalize(), to.normalize());
            if turn.is_finite() {
                turn_joint(layout, root, local, chain[step], turn);
            }
        }
    }
}

fn heading(direction: Vec3) -> (f32, f32) {
    let flat = Vec3::new(direction.x, 0.0, direction.z);
    let yaw = (-direction.x).atan2(-direction.z);
    let pitch = direction.y.atan2(flat.length());
    (yaw, pitch)
}

fn from_heading(yaw: f32, pitch: f32) -> Vec3 {
    Vec3::new(
        -yaw.sin() * pitch.cos(),
        pitch.sin(),
        -yaw.cos() * pitch.cos(),
    )
}

fn look_at(
    layout: &RigLayout,
    root: Transform,
    local: &mut [Transform],
    chain: &[usize],
    axis: Vec3,
    target: Vec3,
    max_yaw: f32,
    max_pitch: f32,
) {
    let Some(&last) = chain.last() else {
        return;
    };
    let axis = axis.normalize_or_zero();
    if axis == Vec3::ZERO || !target.is_finite() {
        return;
    }
    let world = layout.world(local, root);
    let eye = world[last].translation;
    let wanted = (target - eye).normalize_or_zero();
    if wanted == Vec3::ZERO {
        return;
    }
    let rest = layout.world(&Pose::rest(layout.len()).local, Transform::IDENTITY);
    let facing = (rest[last].rotation * axis).normalize_or_zero();
    let inward = root.rotation.inverse();
    let (rest_yaw, rest_pitch) = heading(facing);
    let (yaw, pitch) = heading(inward * wanted);
    let yaw_off = wrap(yaw - rest_yaw).clamp(-max_yaw.abs(), max_yaw.abs());
    let pitch_off = (pitch - rest_pitch).clamp(-max_pitch.abs(), max_pitch.abs());
    let wanted = root.rotation * from_heading(rest_yaw + yaw_off, rest_pitch + pitch_off);
    for (step, index) in chain.iter().enumerate() {
        let world = layout.world(local, root);
        let forward = (world[last].rotation * axis).normalize_or_zero();
        if forward == Vec3::ZERO {
            return;
        }
        let whole = Quat::from_rotation_arc(forward, wanted);
        let share = 1.0 / (chain.len() - step) as f32;
        let turn = Quat::IDENTITY.slerp(whole, share).normalize();
        if turn.is_finite() {
            turn_joint(layout, root, local, *index, turn);
        }
    }
}

fn wrap(angle: f32) -> f32 {
    (angle + std::f32::consts::PI).rem_euclid(std::f32::consts::TAU) - std::f32::consts::PI
}

fn ease(previous: f32, next: f32, smooth: f32, dt: f32) -> f32 {
    if smooth > 1.0e-4 && dt > 0.0 {
        previous + (next - previous) * (1.0 - (-dt / smooth).exp())
    } else {
        next
    }
}

fn place_feet(
    layout: &RigLayout,
    root: Transform,
    local: &mut [Transform],
    feet: &[FootSpec],
    height: f32,
    align: bool,
    pelvis: bool,
    smooth: f32,
    dt: f32,
    state: &mut ControlState,
    ground: &mut dyn GroundProbe,
) {
    let height = if height.is_finite() {
        height.abs().max(0.05)
    } else {
        1.0
    };
    let world = layout.world(local, root);
    let up = Vec3::Y;
    state.feet.resize(feet.len(), 0.0);
    let mut hits: Vec<Option<(Vec3, Vec3)>> = Vec::with_capacity(feet.len());
    let mut lowest = 0.0f32;
    for (slot, foot) in feet.iter().enumerate() {
        let Some(lowest_part) = foot.lowest() else {
            hits.push(None);
            continue;
        };
        let sole = world[lowest_part].point(foot.sole);
        let hit = ground.cast(sole + up * height, -up * (height * 2.0));
        let lift = hit.map_or(0.0, |(point, _)| (point.y - sole.y).clamp(-height, height));
        state.feet[slot] = ease(state.feet[slot], lift, smooth, dt);
        lowest = lowest.min(state.feet[slot]);
        hits.push(hit);
    }
    if pelvis {
        state.pelvis = ease(state.pelvis, lowest, smooth, dt);
        if let Some(hips) = layout
            .joints
            .iter()
            .position(|joint| joint.up.is_none() && Some(joint.object0) == layout.root)
        {
            let world = layout.world(local, root);
            let frame = layout.joints[hips].frame(layout.parent_world(&world, hips, root));
            local[hips].translation += frame.rotation.inverse() * (up * state.pelvis);
        }
    }
    for (slot, foot) in feet.iter().enumerate() {
        let Some(&last) = foot.chain.last() else {
            continue;
        };
        let world = layout.world(local, root);
        let shift = up * (state.feet[slot] - if pelvis { state.pelvis } else { 0.0 });
        let end_offset = match foot.foot {
            Some(ankle) if layout.joints[ankle].up == Some(last) => {
                layout.joints[ankle].c0.translation
            }
            _ => foot.sole,
        };
        let reach = world[last].point(end_offset);
        if shift.length() > 1.0e-4 {
            let knee = foot
                .chain
                .get(1)
                .map(|index| layout.pivot(&world, *index, root));
            let facing = root.rotation * Vec3::NEG_Z;
            let pole = knee.map(|knee| knee + facing * 2.0);
            solve_chain(
                layout,
                root,
                local,
                &foot.chain,
                end_offset,
                reach + shift,
                pole,
                IkSolver::Auto,
            );
        }
        if align
            && let Some((_, normal)) = hits[slot]
            && let Some(tilted) = foot.lowest()
        {
            let limit = 35f32.to_radians();
            let tilt = Quat::from_rotation_arc(up, normal.normalize_or(up));
            let (axis, angle) = tilt.to_axis_angle();
            let tilt = Quat::from_axis_angle(axis, angle.clamp(-limit, limit));
            if tilt.is_finite() && angle.abs() > 1.0e-4 {
                turn_joint(layout, root, local, tilted, tilt);
            }
        }
    }
}

fn spring(
    layout: &RigLayout,
    root: Transform,
    local: &mut [Transform],
    chain: &[usize],
    stiffness: f32,
    damping: f32,
    gravity: Vec3,
    dt: f32,
    state: &mut ControlState,
) {
    if chain.is_empty() {
        return;
    }
    let dt = if dt.is_finite() {
        dt.clamp(0.0, 1.0 / 20.0)
    } else {
        0.0
    };
    let stiffness = if stiffness.is_finite() {
        stiffness.max(0.0)
    } else {
        100.0
    };
    let damping = if damping.is_finite() {
        damping.max(0.0)
    } else {
        10.0
    };
    let gravity = if gravity.is_finite() {
        gravity
    } else {
        Vec3::ZERO
    };
    if state.springs.len() != chain.len() {
        state.springs.clear();
    }
    for (step, index) in chain.iter().enumerate() {
        let world = layout.world(local, root);
        let pivot = layout.pivot(&world, *index, root);
        let tip = match chain
            .get(step + 1)
            .copied()
            .or_else(|| layout.children(*index).next())
        {
            Some(next) => layout.pivot(&world, next, root),
            None => pivot + (world[*index].translation - pivot) * 2.0,
        };
        let length = (tip - pivot).length();
        if length <= 1.0e-4 {
            continue;
        }
        if state.springs.len() <= step {
            state.springs.push((tip, Vec3::ZERO));
        }
        let (mut at, mut velocity) = state.springs[step];
        if at.distance(tip) > length * 8.0 || !at.is_finite() {
            at = tip;
            velocity = Vec3::ZERO;
        }
        let steps = ((dt * 240.0).ceil() as usize).clamp(1, 8);
        let h = dt / steps as f32;
        for _ in 0..steps {
            let pull = (tip - at) * stiffness - velocity * damping + gravity;
            velocity += pull * h;
            at += velocity * h;
            at = pivot + (at - pivot).normalize_or_zero() * length;
        }
        state.springs[step] = (at, velocity);
        let (from, to) = ((tip - pivot).normalize(), (at - pivot).normalize_or_zero());
        if to != Vec3::ZERO {
            let turn = Quat::from_rotation_arc(from, to);
            if turn.is_finite() {
                turn_joint(layout, root, local, *index, turn);
            }
        }
    }
}
