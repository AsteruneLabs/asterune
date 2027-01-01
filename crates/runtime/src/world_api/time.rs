use super::WorldError;
use crate::datamodel::{RuntimeContext, SimulationState};
use crate::world::World;

#[derive(Clone, Copy)]
pub struct TimeRef<'w> {
    world: &'w World,
}

impl<'w> TimeRef<'w> {
    #[doc(hidden)]
    pub fn of(world: &'w World) -> Self {
        Self { world }
    }

    pub fn fixed_tick_rate(&self) -> u32 {
        self.world.fixed_tick_rate()
    }

    pub fn fixed_delta_time(&self) -> f32 {
        self.world.fixed_delta_time()
    }
}

pub struct TimeMut<'w> {
    world: &'w mut World,
}

impl<'w> TimeMut<'w> {
    #[doc(hidden)]
    pub fn of(world: &'w mut World) -> Self {
        Self { world }
    }
}

#[asterune_macros::api(class = "Time", family = "time.step", read = TimeRef)]
impl TimeMut<'_> {
    /// Fixed steps a second (1 to 240, rounded).
    #[api(property = "FixedTickRate", get = fixed_tick_rate, ty = "number")]
    pub fn set_fixed_tick_rate(&mut self, rate: f64) -> Result<(), WorldError> {
        if !rate.is_finite() || rate < 1.0 {
            return Err(WorldError::Invalid {
                property: "FixedTickRate",
                reason: "is a number of ticks a second, 1 to 240".into(),
            });
        }
        self.world
            .set_fixed_tick_rate(rate.round().min(240.0) as u32);
        Ok(())
    }
}

#[asterune_macros::api(class = "Time", family = "time.state", read = TimeRef)]
impl TimeRef<'_> {
    /// Seconds a fixed step lasts.
    #[api(property = "FixedDeltaTime", read_only)]
    pub fn fixed_delta_time_member(&self) -> f32 {
        self.fixed_delta_time()
    }

    /// Seconds of the World's clock: since the session began.
    #[api(property = "Now", read_only, reflect = property("Now", Variant::Float(0.0)).read_only())]
    pub fn now(&self) -> f64 {
        self.world.clock()
    }

    /// Whether the simulation is running (a game, a server, Studio's Run).
    #[api(property = "Running", read_only, reflect = property("Running", Variant::Bool(false)).read_only())]
    pub fn running(&self) -> bool {
        self.world.data_model.simulation() == SimulationState::Running
    }

    /// Whether Studio is editing (not playing).
    #[api(property = "Editing", read_only, reflect = property("Editing", Variant::Bool(false)).read_only())]
    pub fn editing(&self) -> bool {
        self.world.data_model.context() == RuntimeContext::Studio
            && self.world.data_model.simulation() == SimulationState::Editing
    }

    /// The number of the fixed step last run.
    #[api(method = "GetFixedTick", returns = "number", parallel = "ReadParallel", reflect = method("GetFixedTick"))]
    pub fn fixed_tick(&self) -> Result<f64, WorldError> {
        Ok(self.world.fixed_tick() as f64)
    }

    /// How far the frame is between the last fixed step and the next (0
    /// to 1).
    #[api(method = "GetFixedAlpha", parallel = "ReadParallel", reflect = method("GetFixedAlpha"))]
    pub fn fixed_alpha(&self) -> Result<f32, WorldError> {
        Ok(self.world.fixed_alpha())
    }
}

impl TimeRef<'_> {
    pub fn is_client(&self) -> bool {
        self.world.data_model.context() == RuntimeContext::Client
    }

    pub fn is_server(&self) -> bool {
        self.world.data_model.context() == RuntimeContext::Server
    }

    pub fn is_studio(&self) -> bool {
        self.world.data_model.context() == RuntimeContext::Studio
    }
}
