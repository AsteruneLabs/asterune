use glam::Vec3;

use super::{Handle, Instance, WorldError};
use crate::instance::{ClassId, InstanceId};
use crate::world::{InterestAnchor, World};

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum ViewAnchor {
    Position(Vec3),
    Instance(Handle<Instance>),
}

impl ViewAnchor {
    fn anchor(self) -> InterestAnchor {
        match self {
            Self::Position(position) => InterestAnchor::Position(position),
            Self::Instance(instance) => InterestAnchor::Instance(instance.id()),
        }
    }
}

fn check(world: &World, id: InstanceId) -> Result<(), WorldError> {
    match world.node(id) {
        Some(node) if node.class == ClassId::Replication => Ok(()),
        Some(node) => Err(WorldError::WrongClass {
            expected: "Replication",
            found: node.class.name(),
            id,
        }),
        None => Err(WorldError::Gone {
            class: "Replication",
            id,
        }),
    }
}

fn service_id(world: &World) -> Result<InstanceId, WorldError> {
    world
        .data_model
        .get_service(ClassId::Replication)
        .ok_or_else(|| WorldError::Refused {
            operation: "Replication",
            reason: "this place has no Replication service".into(),
        })
}

impl super::WorldRead<'_> {
    pub fn replication(&self) -> Result<ReplicationRef<'_>, WorldError> {
        ReplicationRef::of(self.world, service_id(self.world)?)
    }
}

impl super::WorldEdit<'_> {
    pub fn replication_mut(&mut self) -> Result<ReplicationMut<'_>, WorldError> {
        let id = service_id(self.world)?;
        check(self.world, id)?;
        Ok(ReplicationMut::unchecked(self.world, id))
    }
}

#[derive(Clone, Copy)]
pub struct ReplicationRef<'w> {
    world: &'w World,
}

impl<'w> ReplicationRef<'w> {
    #[doc(hidden)]
    pub fn of(world: &'w World, id: InstanceId) -> Result<Self, WorldError> {
        check(world, id)?;
        Ok(Self { world })
    }
}

pub struct ReplicationMut<'w> {
    world: &'w mut World,
    id: InstanceId,
}

impl<'w> ReplicationMut<'w> {
    #[doc(hidden)]
    pub fn unchecked(world: &'w mut World, id: InstanceId) -> Self {
        Self { world, id }
    }

    fn authority(&self, operation: &'static str) -> Result<(), WorldError> {
        check(self.world, self.id)?;
        if matches!(
            self.world.data_model.context(),
            crate::datamodel::RuntimeContext::Client
        ) {
            return Err(WorldError::Refused {
                operation,
                reason: format!(
                    "{operation} is server-only: what a client receives is the server's decision"
                ),
            });
        }
        Ok(())
    }
}

#[asterune_macros::api(class = "Replication", family = "replication_service.rules", read = ReplicationRef)]
impl ReplicationMut<'_> {
    /// Updates simulation and motion settings together. Omitted Astra fields keep their values.
    #[api(
        method = "SetSimulationSettings",
        arg_types = "{ physicsAuthority: string?, solverIterations: number?, maxCcdSubsteps: number?, playerCollisions: boolean?, playerPushes: boolean?, motionReplication: string?, motionRate: number?, motionInterpolation: string?, interpolationDelayMs: number?, maxExtrapolationMs: number? }",
        parallel = "SerialOnly", reflect = method("SetSimulationSettings")
    )]
    pub fn set_simulation_settings(
        &mut self,
        settings: crate::world::SimulationSettings,
    ) -> Result<(), WorldError> {
        self.authority("SetSimulationSettings")?;
        self.world
            .set_simulation_settings(settings)
            .map_err(|reason| WorldError::Invalid {
                property: "SetSimulationSettings",
                reason: reason.into(),
            })
    }

    /// Sets whether `subject` is always relevant to every player. Returns true if the setting
    /// changed.
    #[api(
        method = "SetAlwaysRelevant", args = "subject, relevant", arg_types = "Instance, boolean?",
        parallel = "SerialOnly", reflect = method("SetAlwaysRelevant")
    )]
    pub fn set_always_relevant(
        &mut self,
        subject: crate::world_api::Handle<crate::world_api::Instance>,
        relevant: Option<bool>,
    ) -> Result<bool, WorldError> {
        self.authority("SetAlwaysRelevant")?;
        Ok(self
            .world
            .set_always_relevant(subject.id(), relevant.unwrap_or(true)))
    }

    /// Restricts replication of `subject` to `players`. Pass nil to restore delivery to everyone.
    #[api(
        method = "SetAudience", args = "subject, players", arg_types = "Instance, { Player }?",
        parallel = "SerialOnly", reflect = method("SetAudience")
    )]
    pub fn set_audience(
        &mut self,
        subject: crate::world_api::Handle<crate::world_api::Instance>,
        players: Option<Vec<crate::world_api::PlayerId>>,
    ) -> Result<(), WorldError> {
        self.authority("SetAudience")?;
        let players =
            players.map(|players| players.into_iter().map(|player| player.get()).collect());
        self.world.set_replication_audience(subject.id(), players);
        Ok(())
    }

    /// Adds an interest volume for `player` with the specified radius and returns its ID.
    #[api(
        method = "AddInterestVolume", args = "player, at, radius",
        arg_types = "Player, Vector3 | Instance, number", returns = "number",
        parallel = "SerialOnly", reflect = method("AddInterestVolume")
    )]
    pub fn add_interest_volume(
        &mut self,
        player: crate::world_api::PlayerId,
        at: crate::world_api::ViewAnchor,
        radius: f32,
    ) -> Result<u32, WorldError> {
        self.authority("AddInterestVolume")?;
        if !radius.is_finite() || radius < 0.0 {
            return Err(WorldError::Invalid {
                property: "AddInterestVolume",
                reason: "'s radius must be a finite number at least 0".into(),
            });
        }
        Ok(self
            .world
            .add_interest_volume(player.get(), at.anchor(), radius))
    }

    /// Removes interest volume `id` and returns true if it existed.
    #[api(
        method = "RemoveInterestVolume", parallel = "SerialOnly",
        reflect = method("RemoveInterestVolume")
    )]
    pub fn remove_interest_volume(&mut self, id: u32) -> Result<bool, WorldError> {
        self.authority("RemoveInterestVolume")?;
        Ok(self.world.remove_interest_volume(id))
    }

    /// Sets the streaming radius for `player`. Pass nil to restore the place default.
    #[api(
        method = "SetStreamingRadius", args = "player, radius", arg_types = "Player, number?",
        parallel = "SerialOnly", reflect = method("SetStreamingRadius")
    )]
    pub fn set_streaming_radius(
        &mut self,
        player: crate::world_api::PlayerId,
        radius: Option<f32>,
    ) -> Result<(), WorldError> {
        self.authority("SetStreamingRadius")?;
        if radius.is_some_and(|radius| !radius.is_finite() || radius < 0.0) {
            return Err(WorldError::Invalid {
                property: "SetStreamingRadius",
                reason: "takes a finite radius at least 0, or nil".into(),
            });
        }
        self.world.set_streaming_radius(player.get(), radius);
        Ok(())
    }
}

#[asterune_macros::api(class = "Replication", family = "replication_service.queries", read = ReplicationRef)]
impl ReplicationRef<'_> {
    /// Returns the current simulation and remote motion settings.
    #[api(
        method = "GetSimulationSettings",
        returns = "{ physicsAuthority: string, solverIterations: number, maxCcdSubsteps: number, playerCollisions: boolean, playerPushes: boolean, motionReplication: string, motionRate: number, motionInterpolation: string, interpolationDelayMs: number, maxExtrapolationMs: number }",
        parallel = "ReadParallel", reflect = method("GetSimulationSettings")
    )]
    pub fn simulation_settings(&self) -> Result<crate::world::SimulationSettings, WorldError> {
        Ok(self.world.simulation_settings())
    }

    /// Returns the audience for `subject` or nil for all players.
    #[api(
        method = "GetAudience", returns = "{ Player }?", parallel = "ReadParallel",
        reflect = method("GetAudience")
    )]
    pub fn audience(
        &self,
        subject: crate::world_api::Handle<crate::world_api::Instance>,
    ) -> Result<Option<Vec<crate::world_api::PlayerId>>, WorldError> {
        Ok(self
            .world
            .replication_rules()
            .audiences
            .get(&subject.id())
            .map(|players| {
                players
                    .iter()
                    .map(|id| crate::world_api::PlayerId(*id))
                    .collect()
            }))
    }

    /// Returns true if `subject` is always relevant to every player.
    #[api(method = "IsAlwaysRelevant", parallel = "ReadParallel", reflect = method("IsAlwaysRelevant"))]
    pub fn is_always_relevant(
        &self,
        subject: crate::world_api::Handle<crate::world_api::Instance>,
    ) -> Result<bool, WorldError> {
        Ok(self.world.is_always_relevant(subject.id()))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::datamodel::RuntimeContext;
    use crate::world::SimulationSettings;
    use crate::world_api::WorldEdit;

    #[test]
    fn native_simulation_settings_require_server_authority() {
        let settings = SimulationSettings {
            motion_rate: 45,
            ..Default::default()
        };
        for context in [RuntimeContext::Server, RuntimeContext::Client] {
            let mut world = World::new_with_context(context);
            let mut edit = WorldEdit::new(&mut world);
            let result = edit
                .replication_mut()
                .unwrap()
                .set_simulation_settings(settings);
            let actual = edit
                .read()
                .replication()
                .unwrap()
                .simulation_settings()
                .unwrap();
            if context == RuntimeContext::Server {
                result.unwrap();
                assert_eq!(actual.motion_rate, 45);
            } else {
                assert!(matches!(result, Err(WorldError::Refused { .. })));
                assert_eq!(actual.motion_rate, 0);
            }
        }
    }
}
