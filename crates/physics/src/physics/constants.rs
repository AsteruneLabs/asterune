pub use asterune_runtime::physics::constants::{DEFAULT_WATER_VISCOSITY, PHYSICS_DT};

pub(super) const CCD_MOTION_RATIO: f32 = 0.25;
pub(super) const SLEEP_LINEAR_THRESHOLD: f32 = 0.4;
pub(super) const SLEEP_ANGULAR_NUMERATOR: f32 = 0.4;
pub(super) const SLEEP_TIME: f32 = 0.5;
pub(super) const WATER_DENSITY: f32 = 1000.0;
pub(super) const WATER_CURRENT_RESPONSE: f32 = 1.6;
pub(super) const WATER_BOB_RESPONSE: f32 = 8.0;
pub(super) const WORLD_BOUND: f32 = 2.8e5;
pub(super) const MAX_BODY_SPEED: f32 = 5.6e3;
pub(super) const MAX_BODY_SPIN: f32 = 2.0e3;
