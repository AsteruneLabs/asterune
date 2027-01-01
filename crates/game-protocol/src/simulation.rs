use serde::{Deserialize, Serialize};

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum PhysicsAuthority {
    #[default]
    Server,
    Proximity,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum MotionReplication {
    #[default]
    Delta,
    Full,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum MotionInterpolation {
    #[default]
    Hermite,
    Linear,
    Snap,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase", deny_unknown_fields)]
pub struct SimulationSettings {
    pub physics_authority: PhysicsAuthority,
    pub solver_iterations: u8,
    pub max_ccd_substeps: u8,
    pub player_collisions: bool,
    pub player_pushes: bool,
    pub motion_replication: MotionReplication,
    pub motion_rate: u16,
    pub motion_interpolation: MotionInterpolation,
    pub interpolation_delay_ms: u16,
    pub max_extrapolation_ms: u16,
}

impl Default for SimulationSettings {
    fn default() -> Self {
        Self {
            physics_authority: PhysicsAuthority::Server,
            solver_iterations: 8,
            max_ccd_substeps: 4,
            player_collisions: true,
            player_pushes: true,
            motion_replication: MotionReplication::Delta,
            motion_rate: 0,
            motion_interpolation: MotionInterpolation::Hermite,
            interpolation_delay_ms: 0,
            max_extrapolation_ms: 100,
        }
    }
}

impl SimulationSettings {
    pub const MAX_EXTRAPOLATION_MS: u16 = 250;

    pub fn validate(self) -> Result<(), &'static str> {
        if !(1..=16).contains(&self.solver_iterations) {
            return Err("solverIterations must be between 1 and 16");
        }
        if !(1..=8).contains(&self.max_ccd_substeps) {
            return Err("maxCcdSubsteps must be between 1 and 8");
        }
        if self.interpolation_delay_ms > 400 {
            return Err("interpolationDelayMs must be between 0 and 400 ms");
        }
        if u32::from(self.motion_rate) > crate::SERVER_TICK_RATE {
            return Err("motionRate must be between 0 and 60 Hz");
        }
        if self.max_extrapolation_ms > Self::MAX_EXTRAPOLATION_MS {
            return Err("maxExtrapolationMs must be between 0 and 250 ms");
        }
        Ok(())
    }
}
