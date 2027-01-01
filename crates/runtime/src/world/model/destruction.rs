use std::collections::{HashMap, VecDeque};

use glam::Vec3;

use super::frame_events::EventLog;
use crate::instance::object::{BodyMode, BuiltinComponent, ComponentKind, Pose, RigidBody};
use crate::instance::{BuildIdHasher, InstanceId};
use crate::world::World;
use crate::world::authority::SimulationAuthority;

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct BreakEvent {
    pub object: InstanceId,
    pub pieces: u32,
    pub position: Vec3,
}

#[derive(Debug, Default)]
pub(crate) struct Destruction {
    damage: HashMap<InstanceId, f32, BuildIdHasher>,
    debris: HashMap<InstanceId, VecDeque<InstanceId>, BuildIdHasher>,
    breaks: EventLog<BreakEvent>,
}

const IMPACT_SHARE: f32 = 0.1;
const PRESSURE_PER_DAMAGE: f32 = 1000.0;
const MAX_PUSH: f32 = 6.0;

impl World {
    pub fn destructible_pieces(&self, id: InstanceId) -> Vec<InstanceId> {
        if self
            .object(id)
            .and_then(|object| object.destructible())
            .is_none()
        {
            return Vec::new();
        }
        self.instances()
            .children(id)
            .into_iter()
            .filter(|&child| {
                self.object(child)
                    .is_some_and(|object| object.geometry.is_some())
            })
            .collect()
    }

    pub fn break_events(&self) -> &EventLog<BreakEvent> {
        &self.destruction.breaks
    }

    pub fn hear_break(&mut self, event: BreakEvent) {
        self.destruction.breaks.push(event);
    }

    pub(crate) fn begin_frame_destruction(&mut self) {
        self.destruction.breaks.begin_frame();
    }

    pub fn damage_destructible(
        &mut self,
        id: InstanceId,
        position: Vec3,
        amount: f32,
        radius: Option<f32>,
        hit: Option<InstanceId>,
    ) -> u32 {
        let Some(settings) = self
            .object(id)
            .and_then(|object| object.destructible())
            .cloned()
        else {
            return 0;
        };
        if !amount.is_finite() || amount <= 0.0 || !position.is_finite() {
            return 0;
        }
        let radius = radius
            .filter(|r| r.is_finite())
            .unwrap_or(settings.damage_radius)
            .max(0.0);
        let mut breaking = Vec::new();
        for piece in self.destructible_pieces(id) {
            let Some(at) = self.world_pose(piece).map(|pose| pose.position) else {
                continue;
            };
            let share = if Some(piece) == hit {
                1.0
            } else if radius > 0.0 {
                (1.0 - at.distance(position) / radius).max(0.0)
            } else {
                0.0
            };
            if share <= 0.0 {
                continue;
            }
            let damage = self.destruction.damage.entry(piece).or_insert(0.0);
            *damage += amount * share;
            if *damage >= settings.strength {
                breaking.push(piece);
            }
        }
        if breaking.is_empty() {
            return 0;
        }
        let push = (amount / settings.strength.max(1.0e-3)).min(MAX_PUSH);
        self.break_pieces(id, &breaking, position, push)
    }

    pub fn shatter_destructible(&mut self, id: InstanceId) -> u32 {
        let pieces = self.destructible_pieces(id);
        let middle = self.world_pose(id).map_or(Vec3::ZERO, |pose| pose.position);
        self.break_pieces(id, &pieces, middle, 1.0)
    }

    fn break_pieces(
        &mut self,
        id: InstanceId,
        pieces: &[InstanceId],
        position: Vec3,
        push: f32,
    ) -> u32 {
        let Some(settings) = self
            .object(id)
            .and_then(|object| object.destructible())
            .cloned()
        else {
            return 0;
        };
        let mut broken: Vec<(InstanceId, f32)> =
            pieces.iter().map(|&piece| (piece, push)).collect();
        if settings.collapse {
            let gone: Vec<InstanceId> = pieces.to_vec();
            broken.extend(
                self.unsupported(id, &gone)
                    .into_iter()
                    .map(|piece| (piece, 0.0)),
            );
        }
        let (linear, angular, centre) =
            match self.object(id).and_then(|object| object.body.as_deref()) {
                Some(body) => (
                    body.linear_velocity,
                    body.angular_velocity,
                    self.world_pose(id).map_or(Vec3::ZERO, |pose| pose.position),
                ),
                None => (Vec3::ZERO, Vec3::ZERO, Vec3::ZERO),
            };
        let middle = self.world_pose(id).map_or(position, |pose| pose.position);
        let parent = self.instances().get(id).and_then(|node| node.parent);
        let mut count = 0;
        for (piece, push) in broken {
            let Some(pose) = self.world_pose(piece) else {
                continue;
            };
            if self.instances_mut().set_parent(piece, parent).is_err() {
                continue;
            }
            self.instances_mut().set_world_frame(piece, pose);
            let away = [pose.position - position, pose.position - middle]
                .into_iter()
                .find(|away| away.length_squared() > 1.0e-6)
                .map_or(Vec3::Y, Vec3::normalize);
            let velocity = linear + angular.cross(pose.position - centre) + away * push;
            let body = RigidBody {
                mode: BodyMode::Dynamic,
                linear_velocity: velocity,
                angular_velocity: angular,
                ..RigidBody::default()
            };
            if self
                .add_builtin(piece, BuiltinComponent::RigidBody(Box::new(body)))
                .is_err()
            {
                continue;
            }
            self.destruction.damage.remove(&piece);
            count += 1;
            if settings.debris_lifetime > 0.0 {
                self.destroy_after(piece, f64::from(settings.debris_lifetime));
            }
            let debris = self.destruction.debris.entry(id).or_default();
            debris.push_back(piece);
            while debris.len() > settings.max_debris as usize {
                if let Some(oldest) = debris.pop_front() {
                    let _ = self.data_model.instances.destroy(oldest);
                }
            }
        }
        if count > 0 {
            self.destruction.breaks.push(BreakEvent {
                object: id,
                pieces: count,
                position,
            });
        }
        count
    }

    fn unsupported(&self, id: InstanceId, gone: &[InstanceId]) -> Vec<InstanceId> {
        let pieces: Vec<InstanceId> = self
            .destructible_pieces(id)
            .into_iter()
            .filter(|piece| !gone.contains(piece))
            .collect();
        if pieces.is_empty() {
            return Vec::new();
        }
        let boxes: Vec<(Vec3, Vec3)> = pieces.iter().map(|&piece| self.world_box(piece)).collect();
        let touching = |a: usize, b: usize| {
            let ((low_a, high_a), (low_b, high_b)) = (boxes[a], boxes[b]);
            let slack = ((high_a - low_a).min(high_b - low_b) * 0.05).max(Vec3::splat(0.01));
            (low_a - slack).cmple(high_b).all() && (low_b - slack).cmple(high_a).all()
        };
        let mut group = vec![usize::MAX; pieces.len()];
        let mut groups = 0;
        for start in 0..pieces.len() {
            if group[start] != usize::MAX {
                continue;
            }
            let mut stack = vec![start];
            group[start] = groups;
            while let Some(at) = stack.pop() {
                for next in 0..pieces.len() {
                    if group[next] == usize::MAX && touching(at, next) {
                        group[next] = groups;
                        stack.push(next);
                    }
                }
            }
            groups += 1;
        }
        let held: Vec<bool> = if self.object(id).is_some_and(|object| object.body.is_some()) {
            let mut sizes = vec![0usize; groups];
            for &g in &group {
                sizes[g] += 1;
            }
            let biggest = (0..groups).max_by_key(|&g| sizes[g]).unwrap_or(0);
            (0..groups).map(|g| g == biggest).collect()
        } else {
            let bottom = self.world_box(id).0.y;
            let height = (self.world_box(id).1.y - bottom).max(1.0e-3);
            let mut held = vec![false; groups];
            for (index, &(low, _)) in boxes.iter().enumerate() {
                if low.y <= bottom + height * 0.02 + 0.01 {
                    held[group[index]] = true;
                }
            }
            held
        };
        pieces
            .into_iter()
            .enumerate()
            .filter(|&(index, _)| !held[group[index]])
            .map(|(_, piece)| piece)
            .collect()
    }

    fn world_box(&self, id: InstanceId) -> (Vec3, Vec3) {
        let pose = self.world_pose(id).unwrap_or(Pose::IDENTITY);
        let half = self.object(id).map_or(Vec3::ZERO, |object| object.size()) * 0.5;
        let reach = (glam::Mat3::from_quat(pose.rotation).abs() * half).abs();
        (pose.position - reach, pose.position + reach)
    }

    fn destructible_of(&self, collider: InstanceId) -> Option<(InstanceId, InstanceId)> {
        let mut piece = collider;
        for _ in 0..2 {
            let parent = self.instances().get(piece)?.parent?;
            if self
                .object(parent)
                .and_then(|object| object.destructible())
                .is_some()
                && self
                    .object(piece)
                    .is_some_and(|object| object.geometry.is_some())
            {
                return Some((parent, piece));
            }
            piece = parent;
        }
        None
    }

    pub(crate) fn step_destruction(&mut self, authority: SimulationAuthority) {
        let impacts = self.physics.drain_impacts();
        if matches!(authority, SimulationAuthority::Client(_))
            || self
                .instances()
                .builtin_ids(ComponentKind::Destructible)
                .is_empty()
        {
            return;
        }
        for impact in impacts {
            for object in [impact.object0, impact.object1] {
                let Some((root, piece)) = self.destructible_of(object) else {
                    continue;
                };
                let Some(settings) = self.object(root).and_then(|object| object.destructible())
                else {
                    continue;
                };
                if settings.break_on_impact && impact.impulse >= settings.strength * IMPACT_SHARE {
                    self.damage_destructible(
                        root,
                        impact.position,
                        impact.impulse,
                        None,
                        Some(piece),
                    );
                }
            }
        }
    }

    pub(crate) fn explode_destructibles(&mut self, position: Vec3, radius: f32, pressure: f32) {
        let roots = self.instances().builtin_ids(ComponentKind::Destructible);
        for &root in roots.iter() {
            let (low, high) = self.world_box(root);
            let nearest = position.clamp(low, high);
            if nearest.distance(position) <= radius {
                self.damage_destructible(
                    root,
                    position,
                    pressure / PRESSURE_PER_DAMAGE,
                    Some(radius),
                    None,
                );
            }
        }
    }
}

#[cfg(test)]
#[path = "destruction_tests.rs"]
mod destruction_tests;
