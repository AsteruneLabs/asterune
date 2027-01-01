use glam::{Quat, Vec3};

use crate::instance::{AlignMode, ConstraintBody, ConstraintComponent, InstanceId, PartLinkKind};
use crate::physics::constants::DEFAULT_WATER_VISCOSITY;

#[derive(Clone, Debug, Default, PartialEq)]
pub struct BodyDiagnostics {
    pub sleeping: bool,
    pub contacts: Vec<u64>,
}

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct ContactGeometry {
    pub object0: u64,
    pub object1: u64,
    pub position: Vec3,
    pub normal: Vec3,
    pub impulse: f32,
}

impl ContactGeometry {
    pub fn seen_from(self, part: u64) -> Self {
        if part == self.object1 {
            Self {
                object0: self.object1,
                object1: self.object0,
                normal: -self.normal,
                ..self
            }
        } else {
            self
        }
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum PartContactState {
    Began,
    Ended,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct PartContactEvent {
    pub state: PartContactState,
    pub contact: ContactGeometry,
}

#[derive(Clone, Debug, Default)]
pub struct RenderMotion {
    pub from: std::collections::HashMap<crate::instance::InstanceId, (Vec3, Quat)>,
    pub substeps: u32,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct PhysicsTuning {
    pub solver_iterations: u8,
    pub max_ccd_substeps: u8,
    pub allow_sleep: bool,
    pub water_viscosity: f32,
}

impl Default for PhysicsTuning {
    fn default() -> Self {
        let settings = asterune_game_protocol::SimulationSettings::default();
        Self {
            solver_iterations: settings.solver_iterations,
            max_ccd_substeps: settings.max_ccd_substeps,
            allow_sleep: true,
            water_viscosity: DEFAULT_WATER_VISCOSITY,
        }
    }
}

#[derive(Clone, Debug)]
pub struct ConstraintBinding {
    pub id: InstanceId,
    pub component: ConstraintComponent,
    pub object0: Option<InstanceId>,
    pub object1: Option<InstanceId>,
    pub frame0: (Vec3, Quat),
    pub frame1: (Vec3, Quat),
}

impl ConstraintBinding {
    pub fn active(&self) -> bool {
        if !self.component.base.enabled {
            return false;
        }
        match self.component.body {
            ConstraintBody::AlignPosition { mode, .. }
            | ConstraintBody::AlignOrientation { mode, .. } => {
                self.object0.is_some()
                    && (mode == AlignMode::OneAttachment || self.object1.is_some())
            }
            ConstraintBody::VectorForce { .. }
            | ConstraintBody::Torque { .. }
            | ConstraintBody::LinearVelocity { .. }
            | ConstraintBody::AngularVelocity { .. } => self.object0.is_some(),
            _ => self.object0.is_some() && self.object1.is_some(),
        }
    }
}

#[derive(Clone, Copy, Debug)]
pub struct PartLinkBinding {
    pub id: InstanceId,
    pub kind: PartLinkKind,
    pub object0: InstanceId,
    pub object1: InstanceId,
    pub offset: (Vec3, Quat),
    pub captured: (Vec3, Quat),
}

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct ConstraintReading {
    pub distance: f32,
    pub position: f32,
    pub angle: f32,
    pub separation: Vec3,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct QueuedImpulse {
    pub part: u64,
    pub linear: Vec3,
    pub at: Option<Vec3>,
    pub angular: Vec3,
}
