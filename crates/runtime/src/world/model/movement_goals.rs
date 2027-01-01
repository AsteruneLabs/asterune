use glam::Vec3;

use crate::instance::InstanceId;
use crate::world::World;
use crate::world::model::controllers::{ControllerEvent, ControllerEventKind};
use crate::world::navigation::{NavAction, NavAgent, NavStatus};
use crate::world::paths::{PathId, PathRequestStatus};

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum GoalTarget {
    Point(Vec3),
    Object(InstanceId),
    Path,
}

#[derive(Clone, Debug, PartialEq)]
pub struct MovementGoalState {
    pub id: u32,
    pub target: GoalTarget,
    pub tolerance: f32,
    pub path: Option<PathId>,
    owns_path: bool,
    pathfind: bool,
    waypoint: usize,
    searched_for: Option<Vec3>,
    best: f32,
    since_progress: f32,
}

const STUCK_AFTER: f32 = 3.0;
const RESEARCH_DISTANCE: f32 = 2.0;

impl World {
    pub fn start_movement_goal(
        &mut self,
        controller: InstanceId,
        target: GoalTarget,
        path: Option<PathId>,
        tolerance: f32,
        pathfind: bool,
    ) -> Option<u32> {
        self.controller(controller)?;
        self.end_movement_goal(controller, false, "Replaced");
        let runtime = &mut self.controller_mut(controller)?.runtime;
        runtime.next_goal = runtime.next_goal.wrapping_add(1).max(1);
        let id = runtime.next_goal;
        runtime.goal = Some(MovementGoalState {
            id,
            target,
            tolerance: if tolerance.is_finite() {
                tolerance.max(0.05)
            } else {
                0.5
            },
            owns_path: false,
            path,
            pathfind: pathfind || path.is_some(),
            waypoint: 1,
            searched_for: None,
            best: f32::INFINITY,
            since_progress: 0.0,
        });
        Some(id)
    }

    pub fn movement_goal(&self, controller: InstanceId) -> Option<&MovementGoalState> {
        self.controller(controller)?.runtime.goal.as_ref()
    }

    pub fn cancel_movement_goal(&mut self, controller: InstanceId, id: u32) -> bool {
        if self
            .movement_goal(controller)
            .is_none_or(|goal| goal.id != id)
        {
            return false;
        }
        self.end_movement_goal(controller, false, "Cancelled");
        true
    }

    pub fn end_movement_goal(&mut self, controller: InstanceId, reached: bool, reason: &str) {
        let Some(component) = self.controller_mut(controller) else {
            return;
        };
        let Some(goal) = component.runtime.goal.take() else {
            return;
        };
        component.input.direction = Vec3::ZERO;
        component.input.jump = false;
        if goal.owns_path
            && let Some(path) = goal.path
        {
            self.release_path(path);
        }
        self.controller_events.push(ControllerEvent {
            controller,
            kind: ControllerEventKind::GoalEnded {
                id: goal.id,
                reached,
                reason: reason.to_owned(),
            },
        });
    }

    pub fn movement_agent(&self, controller: InstanceId) -> NavAgent {
        let mut agent = NavAgent::default();
        let Some(component) = self.controller(controller) else {
            return agent;
        };
        let size = component.tuning.collision_size();
        agent.radius = (size.x.max(size.z) * 0.5).max(0.05);
        agent.height = (size.y + component.tuning.hip_height).max(0.1);
        let object = self.object(controller);
        if let Some(walk) = object.and_then(|o| o.walk_mode()) {
            agent.step_height = walk.step_height.max(0.0);
            agent.max_slope = walk.max_slope_angle.clamp(0.0, 89.9);
        }
        match object.and_then(|o| o.fall_mode()) {
            Some(fall) if fall.jump_height > 0.0 => agent.jump_height = fall.jump_height,
            _ => {
                agent.can_jump = false;
                agent.jump_height = 0.0;
            }
        }
        agent.can_climb = object.is_some_and(|o| o.climb_mode().is_some());
        agent
    }

    pub(crate) fn steer_movement_goal(&mut self, controller: InstanceId, feet: Vec3, dt: f32) {
        let Some(mut goal) = self
            .controller(controller)
            .and_then(|c| c.runtime.goal.clone())
        else {
            return;
        };
        let target = match goal.target {
            GoalTarget::Point(point) => Some(point),
            GoalTarget::Object(id) => self.world_pose(id).map(|pose| pose.position),
            GoalTarget::Path => goal
                .path
                .and_then(|path| self.path(path))
                .and_then(|path| path.waypoints.last().map(|w| w.position)),
        };
        let Some(target) = target else {
            let reason = if goal.target == GoalTarget::Path {
                "NoPath"
            } else {
                "TargetGone"
            };
            return self.end_movement_goal(controller, false, reason);
        };
        let across = |a: Vec3, b: Vec3| Vec3::new(b.x - a.x, 0.0, b.z - a.z);
        let distance = across(feet, target).length();
        if distance <= goal.tolerance && (target.y - feet.y).abs() < 3.0 {
            return self.end_movement_goal(controller, true, "Reached");
        }
        if distance < goal.best - 0.1 {
            goal.best = distance;
            goal.since_progress = 0.0;
        } else {
            goal.since_progress += dt;
        }

        let mut heading = target;
        let mut jump = false;
        if goal.pathfind {
            let moved = goal
                .searched_for
                .is_some_and(|at| at.distance(target) > RESEARCH_DISTANCE.max(goal.tolerance));
            let searching = goal
                .path
                .and_then(|path| self.path(path))
                .and_then(|path| path.request())
                .and_then(|request| self.path_request(request))
                .is_some_and(|request| request.status == PathRequestStatus::Pending);
            if goal.owns_path && !searching && (goal.searched_for.is_none() || moved) {
                let path = match goal.path {
                    Some(path) => path,
                    None => {
                        let agent = self.movement_agent(controller);
                        self.create_path(agent)
                    }
                };
                goal.path = Some(path);
                goal.searched_for = Some(target);
                goal.waypoint = 1;
                self.compute_path(path, feet, target);
            } else if goal.path.is_none() {
                goal.owns_path = true;
                let agent = self.movement_agent(controller);
                let path = self.create_path(agent);
                goal.path = Some(path);
                goal.searched_for = Some(target);
                self.compute_path(path, feet, target);
            }
            let path = goal.path.and_then(|path| self.path(path));
            let pending = goal
                .path
                .and_then(|id| self.path(id))
                .and_then(|path| path.request())
                .and_then(|request| self.path_request(request))
                .is_some_and(|request| request.status == PathRequestStatus::Pending);
            match path {
                _ if pending => {
                    self.write_goal(controller, goal, Vec3::ZERO, false);
                    return;
                }
                Some(path)
                    if matches!(path.status, NavStatus::Success | NavStatus::ClosestNoPath) =>
                {
                    let waypoints = &path.waypoints;
                    let reach = 0.3;
                    while goal.waypoint + 1 < waypoints.len()
                        && across(feet, waypoints[goal.waypoint].position).length() < reach
                    {
                        goal.waypoint += 1;
                    }
                    if let Some(next) = waypoints.get(goal.waypoint) {
                        if goal.waypoint + 1 < waypoints.len() || goal.target == GoalTarget::Path {
                            heading = next.position;
                        }
                        let before = goal.waypoint.saturating_sub(1);
                        jump = waypoints
                            .get(before)
                            .is_some_and(|w| w.action == NavAction::Jump)
                            && across(feet, waypoints[before].position).length() < 1.5;
                    }
                    let progress = goal.waypoint + 1;
                    if let Some(id) = goal.path {
                        self.set_path_progress(id, progress);
                    }
                }
                _ => return self.end_movement_goal(controller, false, "NoPath"),
            }
        }
        if goal.since_progress > STUCK_AFTER {
            return self.end_movement_goal(controller, false, "Stuck");
        }
        let direction = across(feet, heading).normalize_or_zero();
        self.write_goal(controller, goal, direction, jump);
    }

    fn write_goal(
        &mut self,
        controller: InstanceId,
        goal: MovementGoalState,
        direction: Vec3,
        jump: bool,
    ) {
        if let Some(component) = self.controller_mut(controller) {
            component.input.direction = direction;
            component.input.jump = jump;
            component.input.camera_relative = false;
            component.runtime.goal = Some(goal);
        }
    }
}
