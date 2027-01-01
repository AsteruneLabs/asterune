use std::collections::VecDeque;

use glam::{Quat, Vec3};
use serde_json::{Value, json};

use crate::instance::InstanceId;
use crate::world::CharacterStateType;
use crate::world::model::World;

const KEPT: usize = 48;

#[derive(Clone, Debug, PartialEq)]
pub struct ModeTransition {
    pub time: f64,
    pub from: String,
    pub to: String,
    pub reason: &'static str,
}

#[derive(Clone, Debug, PartialEq)]
pub struct CorrectionMark {
    pub time: f64,
    pub error: f32,
    pub ticks: usize,
}

#[derive(Debug, Default)]
pub(crate) struct MovementTrace {
    pub(crate) watched: Option<InstanceId>,
    transitions: VecDeque<ModeTransition>,
    corrections: VecDeque<CorrectionMark>,
}

pub(crate) fn transition_reason(
    from: &str,
    to: &str,
    state: CharacterStateType,
    launched: bool,
) -> &'static str {
    match (from, to) {
        (_, "Fly") => "FlyMode became active",
        ("Fly", _) => "FlyMode stopped",
        (_, "Swim") => "entered water",
        ("Swim", _) => "left the water",
        (_, "Climb") => "reached something climbable",
        ("Climb", _) => "let go of the climb",
        ("Walk", "Fall") if launched => "launched",
        ("Walk", "Fall") if state == CharacterStateType::Jumping => "jumped",
        ("Walk", "Fall") => "left the ground",
        ("Fall", "Walk") => "landed",
        (_, "Seated") => "sat down",
        ("Seated", _) => "stood up",
        (_, "None") => "something else holds it",
        ("None", _) => "released",
        _ if !matches!(
            to,
            "Walk" | "Fall" | "Swim" | "Climb" | "Fly" | "Seated" | "None"
        ) =>
        {
            "its custom mode became active"
        }
        _ => "its custom mode stopped",
    }
}

impl World {
    pub fn watch_movement(&mut self, controller: Option<InstanceId>) {
        if self.movement_trace.watched != controller {
            self.movement_trace = MovementTrace {
                watched: controller,
                ..Default::default()
            };
        }
    }

    pub fn watched_movement(&self) -> Option<InstanceId> {
        self.movement_trace.watched
    }

    pub(crate) fn trace_transition(
        &mut self,
        controller: InstanceId,
        from: &str,
        to: &str,
        launched: bool,
        jumped: bool,
    ) {
        if self.movement_trace.watched != Some(controller) {
            return;
        }
        let state = if jumped {
            CharacterStateType::Jumping
        } else {
            CharacterStateType::Freefall
        };
        let time = self.clock();
        let trace = &mut self.movement_trace;
        trace.transitions.push_back(ModeTransition {
            time,
            from: from.to_owned(),
            to: to.to_owned(),
            reason: transition_reason(from, to, state, launched),
        });
        while trace.transitions.len() > KEPT {
            trace.transitions.pop_front();
        }
    }

    pub(crate) fn trace_correction(&mut self, controller: InstanceId, error: f32, ticks: usize) {
        if self.movement_trace.watched != Some(controller) {
            return;
        }
        let time = self.clock();
        let trace = &mut self.movement_trace;
        trace
            .corrections
            .push_back(CorrectionMark { time, error, ticks });
        while trace.corrections.len() > KEPT {
            trace.corrections.pop_front();
        }
    }

    pub fn movement_transitions(&self) -> impl Iterator<Item = &ModeTransition> {
        self.movement_trace.transitions.iter()
    }

    pub fn movement_corrections(&self) -> impl Iterator<Item = &CorrectionMark> {
        self.movement_trace.corrections.iter()
    }

    pub fn movement_debug_json(&self) -> Value {
        let Some(id) = self.movement_trace.watched else {
            return Value::Null;
        };
        let Some(component) = self.controller(id) else {
            return Value::Null;
        };
        let vector = |v: Vec3| json!([v.x, v.y, v.z]);
        let motor = component.runtime.motor.as_deref();
        let goal = component.runtime.goal.as_ref().map(|goal| {
            let waypoints: Vec<Value> = goal
                .path
                .and_then(|path| self.path(path))
                .map(|path| path.waypoints.iter().map(|w| vector(w.position)).collect())
                .unwrap_or_default();
            json!({ "id": goal.id, "waypoints": waypoints })
        });
        json!({
            "id": id,
            "name": self.node(id).map(|node| node.name.clone()),
            "mode": self.movement_mode(id),
            "predicted": self.is_predicted_movement(id),
            "intent": {
                "move": vector(component.input.direction),
                "jump": component.input.jump,
                "relative": component.input.camera_relative,
            },
            "position": motor.map(|m| vector(m.position)),
            "velocity": motor.map(|m| vector(m.velocity)),
            "speed": motor.map(|m| Vec3::new(m.velocity.x, 0.0, m.velocity.z).length()),
            "grounded": motor.is_some_and(|m| m.grounded),
            "floorNormal": motor.map(|m| vector(m.floor_normal)),
            "airtime": component.runtime.airtime,
            "moves": component.runtime.moves.iter().map(|m| m.name.clone()).collect::<Vec<_>>(),
            "goal": goal,
            "transitions": self.movement_trace.transitions.iter().map(|t| json!({
                "time": t.time, "from": t.from, "to": t.to, "reason": t.reason,
            })).collect::<Vec<_>>(),
            "corrections": self.movement_trace.corrections.iter().map(|c| json!({
                "time": c.time, "error": c.error, "ticks": c.ticks,
            })).collect::<Vec<_>>(),
        })
    }

    pub fn movement_overlay(&self) -> Vec<(Vec3, Vec3, [f32; 4])> {
        let mut lines = Vec::new();
        let Some(id) = self.movement_trace.watched else {
            return lines;
        };
        let Some(component) = self.controller(id) else {
            return lines;
        };
        let Some(motor) = component.runtime.motor.as_deref() else {
            return lines;
        };
        const BOX: [f32; 4] = [0.3, 0.9, 1.0, 1.0];
        const NORMAL: [f32; 4] = [0.4, 1.0, 0.4, 1.0];
        const VELOCITY: [f32; 4] = [1.0, 0.8, 0.2, 1.0];
        const PATH: [f32; 4] = [1.0, 0.4, 0.9, 1.0];
        let centre = motor.body_center_world(motor.position);
        let rotation: Quat = motor.orientation();
        let half = motor.tuning.collision_size() * 0.5;
        let corner = |x: f32, y: f32, z: f32| {
            centre + rotation * Vec3::new(x * half.x, y * half.y, z * half.z)
        };
        let corners = [
            corner(-1.0, -1.0, -1.0),
            corner(1.0, -1.0, -1.0),
            corner(1.0, -1.0, 1.0),
            corner(-1.0, -1.0, 1.0),
            corner(-1.0, 1.0, -1.0),
            corner(1.0, 1.0, -1.0),
            corner(1.0, 1.0, 1.0),
            corner(-1.0, 1.0, 1.0),
        ];
        for index in 0..4 {
            lines.push((corners[index], corners[(index + 1) % 4], BOX));
            lines.push((corners[index + 4], corners[(index + 1) % 4 + 4], BOX));
            lines.push((corners[index], corners[index + 4], BOX));
        }
        if motor.grounded {
            lines.push((motor.position, motor.position + motor.floor_normal, NORMAL));
        }
        if motor.velocity.length_squared() > 1e-4 {
            lines.push((centre, centre + motor.velocity * 0.25, VELOCITY));
        }
        if let Some(path) = component
            .runtime
            .goal
            .as_ref()
            .and_then(|goal| goal.path)
            .and_then(|path| self.path(path))
        {
            for pair in path.waypoints.windows(2) {
                lines.push((pair[0].position, pair[1].position, PATH));
            }
        }
        lines
    }
}
