use std::collections::{HashMap, HashSet};
use std::sync::{Arc, LazyLock};

use glam::{Quat, Vec3};

use crate::world::PrimitiveCollider;
use crate::world::ground::Ground;

#[derive(Clone, Debug, PartialEq)]
pub struct NavAgent {
    pub radius: f32,
    pub height: f32,
    pub can_jump: bool,
    pub can_climb: bool,
    pub step_height: f32,
    pub jump_height: f32,
    pub drop_height: f32,
    pub max_slope: f32,
    pub spacing: Option<f32>,
    pub costs: HashMap<String, f32>,
}

impl NavAgent {
    pub fn checked(mut self) -> Result<Self, String> {
        for (name, value) in [
            ("AgentRadius", self.radius),
            ("AgentHeight", self.height),
            ("AgentStepHeight", self.step_height),
            ("AgentJumpHeight", self.jump_height),
            ("AgentMaxDropHeight", self.drop_height),
            ("AgentMaxSlope", self.max_slope),
        ] {
            if !value.is_finite() || value < 0.0 {
                return Err(format!("{name} must be a finite number at least 0"));
            }
        }
        self.radius = self.radius.max(0.05);
        self.height = self.height.max(0.1);
        self.max_slope = self.max_slope.min(89.9);
        self.spacing = self
            .spacing
            .filter(|spacing| spacing.is_finite() && *spacing > 0.0)
            .map(|spacing| spacing.max(0.5));
        if let Some((label, _)) = self
            .costs
            .iter()
            .find(|(_, cost)| cost.is_nan() || **cost < 0.0)
        {
            return Err(format!(
                "Costs.{label} must be a number at least 0 (math.huge to keep out)"
            ));
        }
        Ok(self)
    }
}

impl Default for NavAgent {
    fn default() -> Self {
        Self {
            radius: 0.5,
            height: 1.4,
            can_jump: true,
            can_climb: false,
            step_height: 0.5,
            jump_height: 1.5,
            drop_height: 3.0,
            max_slope: 89.0,
            spacing: None,
            costs: HashMap::new(),
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum NavAction {
    Walk = 0,
    Jump = 1,
    Custom = 2,
    Fall = 3,
    Climb = 4,
}

#[derive(Clone, Debug, PartialEq)]
pub struct NavWaypoint {
    pub position: Vec3,
    pub action: NavAction,
    pub label: String,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum NavStatus {
    Success,
    ClosestNoPath,
    NoPath,
    FailStartNotEmpty,
    FailFinishNotEmpty,
}

impl NavStatus {
    pub fn name(self) -> &'static str {
        match self {
            Self::Success => "Success",
            Self::ClosestNoPath => "ClosestNoPath",
            Self::NoPath => "NoPath",
            Self::FailStartNotEmpty => "FailStartNotEmpty",
            Self::FailFinishNotEmpty => "FailFinishNotEmpty",
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct NavResult {
    pub status: NavStatus,
    pub waypoints: Vec<NavWaypoint>,
}

#[derive(Clone, Debug)]
pub struct NavArea {
    pub part: u64,
    pub center: Vec3,
    pub rotation: Quat,
    pub half: Vec3,
    pub label: String,
    pub pass_through: bool,
}

#[derive(Clone, Debug)]
pub struct NavLink {
    pub from: Vec3,
    pub to: Vec3,
    pub label: String,
    pub bidirectional: bool,
}

#[derive(Clone, Debug, Default)]
pub struct NavSnapshot {
    pub colliders: Arc<Vec<PrimitiveCollider>>,
    pub ground: Option<Ground>,
    pub materials: HashMap<u64, &'static str>,
    pub areas: Vec<NavArea>,
    pub links: Vec<NavLink>,
    pub ignored: HashSet<u64>,
}

#[doc(hidden)]
pub struct NavigationBackend {
    pub find_path: fn(&NavSnapshot, Vec3, Vec3, &NavAgent) -> NavResult,
    pub first_blocked: fn(&NavSnapshot, &NavAgent, &[NavWaypoint], usize) -> Option<usize>,
}

inventory::collect!(NavigationBackend);

fn backend() -> Option<&'static NavigationBackend> {
    static BACKEND: LazyLock<Option<&NavigationBackend>> =
        LazyLock::new(|| inventory::iter::<NavigationBackend>.into_iter().next());
    *BACKEND
}

pub(crate) fn is_available() -> bool {
    backend().is_some()
}

pub fn find_path(snapshot: &NavSnapshot, start: Vec3, finish: Vec3, agent: &NavAgent) -> NavResult {
    match backend() {
        Some(backend) => (backend.find_path)(snapshot, start, finish, agent),
        None => NavResult {
            status: NavStatus::NoPath,
            waypoints: Vec::new(),
        },
    }
}

pub fn first_blocked(
    snapshot: &NavSnapshot,
    agent: &NavAgent,
    waypoints: &[NavWaypoint],
    from: usize,
) -> Option<usize> {
    let backend = backend()?;
    (backend.first_blocked)(snapshot, agent, waypoints, from)
}
