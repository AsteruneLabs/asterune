use asterune_game_protocol::RemoteValue;

use super::WorldError;
use crate::instance::{ClassId, InstanceId, RemoteComponent};
use crate::world::World;

#[derive(Clone, Debug, Default, PartialEq)]
pub struct RemoteArguments(pub Vec<RemoteValue>);

macro_rules! remote_view {
    ($read:ident, $write:ident, $class:ident) => {
        #[doc = concat!("Read-only access to `", stringify!($class), "`.")]
        #[derive(Clone, Copy)]
        pub struct $read<'w> {
            remote: &'w RemoteComponent,
            world: &'w World,
            id: InstanceId,
        }

        impl<'w> $read<'w> {
            #[doc = concat!("Returns a view if `id` identifies a `", stringify!($class), "`.")]
            #[doc(hidden)]
            pub fn of(world: &'w World, id: InstanceId) -> Result<Self, WorldError> {
                match world.node(id) {
                    Some(node) if node.class == ClassId::$class => {
                        match world.instances().component::<RemoteComponent>(id) {
                            Some(remote) => Ok(Self { remote, world, id }),
                            None => {
                                Err(super::component_view::wrong(world, id, stringify!($class)))
                            }
                        }
                    }
                    _ => Err(super::component_view::wrong(world, id, stringify!($class))),
                }
            }

            pub fn delivery_mode(&self) -> String {
                self.remote.delivery_mode.key().to_owned()
            }
            pub fn channel(&self) -> i64 {
                i64::from(self.remote.channel)
            }
            pub fn priority(&self) -> i64 {
                i64::from(self.remote.priority)
            }
            pub fn rate_limit(&self) -> i64 {
                i64::from(self.remote.rate_limit)
            }
        }

        #[doc = concat!("Send messages or update settings through `", stringify!($class), "`.")]
        pub struct $write<'w> {
            world: &'w mut World,
            id: InstanceId,
        }

        impl<'w> $write<'w> {
            #[doc = concat!("Wraps a `", stringify!($class), "` ID validated by the adapter.")]
            #[doc(hidden)]
            pub fn unchecked(world: &'w mut World, id: InstanceId) -> Self {
                Self { world, id }
            }

            fn edit(
                &mut self,
                member: &'static str,
                change: impl FnOnce(&mut RemoteComponent) -> Result<(), WorldError>,
            ) -> Result<(), WorldError> {
                let id = self.id;
                let Some(remote) = self
                    .world
                    .instances_mut()
                    .component_mut::<RemoteComponent>(id)
                else {
                    return Err(super::component_view::wrong(
                        self.world,
                        id,
                        stringify!($class),
                    ));
                };
                change(remote)?;
                self.world.instances_mut().notify_changed(id, member);
                Ok(())
            }
        }
    };
}

remote_view!(RemoteEventRef, RemoteEventMut, RemoteEvent);
remote_view!(RemoteFunctionRef, RemoteFunctionMut, RemoteFunction);

macro_rules! remote_transport {
    ($read:ident, $write:ident, $class:literal, family = $family:literal, queries_family = $queries:literal, reliable_only = $reliable:literal) => {
        #[asterune_macros::api(class = $class, family = $queries, read = $read)]
        impl $read<'_> {
            /// Returns the argument types supplied to `SetArgumentTypes`.
            #[api(
                method = "GetArgumentTypes", returns = "{ string }?", parallel = "ReadParallel",
                reflect = method("GetArgumentTypes")
            )]
            pub fn get_argument_types(&self) -> Result<Option<Vec<String>>, WorldError> {
                Ok(self.world.remote_types(self.id))
            }
        }

        #[asterune_macros::api(class = $class, family = $family, read = $read)]
        impl $write<'_> {
            /// Delivery guarantee for calls. Remote events support `ReliableOrdered`,
            /// `UnreliableSequenced` and `Unreliable`. Remote functions always use
            /// `ReliableOrdered`.
            #[api(
                property = "DeliveryMode", get = delivery_mode, replicate, changed,
                reflect = property("DeliveryMode", Variant::String("ReliableOrdered".into()))
            )]
            pub fn set_delivery_mode(&mut self, mode: String) -> Result<(), WorldError> {
                let parsed = crate::instance::RemoteDeliveryMode::from_key(&mode).ok_or_else(|| {
                    WorldError::Invalid {
                        property: "DeliveryMode",
                        reason: format!(
                            "takes ReliableOrdered, UnreliableSequenced or Unreliable, not {mode:?}"
                        ),
                    }
                })?;
                if $reliable && parsed != crate::instance::RemoteDeliveryMode::ReliableOrdered {
                    return Err(WorldError::Invalid {
                        property: "DeliveryMode",
                        reason: "of a RemoteFunction is always ReliableOrdered: a call that may \
                                 be lost never returns"
                            .into(),
                    });
                }
                self.edit("DeliveryMode", |remote| {
                    remote.delivery_mode = parsed;
                    Ok(())
                })
            }

            /// Transport channel index from zero through the last supported channel.
            #[api(
                property = "Channel", get = channel, replicate, changed, ty = "number",
                reflect = property("Channel", Variant::Int(0))
            )]
            pub fn set_channel(&mut self, channel: i64) -> Result<(), WorldError> {
                let lanes = i64::from(asterune_game_protocol::MAX_REMOTE_CHANNEL);
                if !(0..=lanes).contains(&channel) {
                    return Err(WorldError::Invalid {
                        property: "Channel",
                        reason: format!(
                            "must be between 0 and {lanes}; {channel} is not a lane this engine carries"
                        ),
                    });
                }
                self.edit("Channel", |remote| {
                    remote.channel = channel as u8;
                    Ok(())
                })
            }

            /// Advisory send priority from −128 to 127. Higher values go first when a tick reaches
            /// its send budget.
            #[api(
                property = "Priority", get = priority, replicate, changed, ty = "number",
                reflect = property("Priority", Variant::Int(0))
            )]
            pub fn set_priority(&mut self, priority: f64) -> Result<(), WorldError> {
                if !priority.is_finite() {
                    return Err(WorldError::Invalid {
                        property: "Priority",
                        reason: "must be a number".into(),
                    });
                }
                self.edit("Priority", |remote| {
                    remote.priority = priority.clamp(-128.0, 127.0) as i8;
                    Ok(())
                })
            }

            /// Maximum calls per sender per second from 0 to 65535. Zero disables the limit.
            #[api(
                property = "RateLimit", get = rate_limit, replicate, changed, ty = "number",
                reflect = property("RateLimit", Variant::Int(0))
            )]
            pub fn set_rate_limit(&mut self, limit: i64) -> Result<(), WorldError> {
                self.edit("RateLimit", |remote| {
                    remote.rate_limit = limit.clamp(0, 65535) as u16;
                    Ok(())
                })
            }

            /// Sets the expected argument types, such as `{ "number", "string?" }`. Omit the
            /// schema to accept arbitrary arguments.
            #[api(
                method = "SetArgumentTypes", args = "types", arg_types = "{ string }?",
                parallel = "SerialOnly", reflect = method("SetArgumentTypes")
            )]
            pub fn set_argument_types(
                &mut self,
                types: Option<Vec<String>>,
            ) -> Result<(), WorldError> {
                let id = self.id;
                self.world
                    .set_remote_types(id, types)
                    .map_err(|reason| WorldError::Refused {
                        operation: "SetArgumentTypes",
                        reason,
                    })
            }

            /// Reports a type mismatch, the sender and the rejection reason. Server calls have no
            /// sender ID.
            #[api(
                event = "Rejected", args = "player, reason", arg_types = "Player?, string",
                reflect = event("Rejected")
            )]
            pub fn rejected(
                rejection: &crate::world::RemoteRejection,
            ) -> Option<(Option<crate::world_api::PlayerId>, String)> {
                Some((
                    rejection.player.map(crate::world_api::PlayerId),
                    rejection.reason.clone(),
                ))
            }
        }
    };
}

remote_transport!(
    RemoteEventRef,
    RemoteEventMut,
    "RemoteEvent",
    family = "remote_event.transport",
    queries_family = "remote_event.queries",
    reliable_only = false
);
remote_transport!(
    RemoteFunctionRef,
    RemoteFunctionMut,
    "RemoteFunction",
    family = "remote_function.transport",
    queries_family = "remote_function.queries",
    reliable_only = true
);

impl RemoteEventMut<'_> {
    fn send(
        &mut self,
        operation: &'static str,
        to_server: bool,
        player: Option<i64>,
        arguments: RemoteArguments,
    ) -> Result<(), WorldError> {
        self.world
            .check_remote_arguments(self.id, &arguments.0)
            .map_err(|why| WorldError::Refused {
                operation,
                reason: format!("the remote's arguments do not fit its types: {why}"),
            })?;
        let id = self.id;
        self.world
            .send_remote_event(id, to_server, player, arguments.0);
        Ok(())
    }
}

#[asterune_macros::api(class = "RemoteEvent", family = "remote_event.firing", read = RemoteEventRef)]
impl RemoteEventMut<'_> {
    /// Sends the event from this client to the server.
    #[api(
        method = "FireServer", args = "args", arg_types = "...any", parallel = "SerialOnly",
        reflect = method("FireServer")
    )]
    pub fn fire_server(
        &mut self,
        arguments: crate::world_api::RemoteArguments,
    ) -> Result<(), WorldError> {
        self.send("FireServer", true, None, arguments)
    }

    /// Sends the event from the server to `player`.
    #[api(
        method = "FireClient", args = "player, args", arg_types = "Player, ...any",
        parallel = "SerialOnly", reflect = method("FireClient")
    )]
    pub fn fire_client(
        &mut self,
        player: crate::world_api::PlayerId,
        arguments: crate::world_api::RemoteArguments,
    ) -> Result<(), WorldError> {
        self.send("FireClient", false, Some(player.0), arguments)
    }

    /// Sends the event from the server to every player in its audience.
    #[api(
        method = "FireAllClients", args = "args", arg_types = "...any", parallel = "SerialOnly",
        reflect = method("FireAllClients")
    )]
    pub fn fire_all_clients(
        &mut self,
        arguments: crate::world_api::RemoteArguments,
    ) -> Result<(), WorldError> {
        self.send("FireAllClients", false, None, arguments)
    }

    /// Reports the sending player and arguments received by the server.
    #[api(
        event = "OnServerEvent", args = "player, args", arg_types = "Player, ...any",
        reflect = event("OnServerEvent")
    )]
    pub fn on_server_event(
        event: &crate::world::RemoteEventReceived,
    ) -> Option<(
        crate::world_api::PlayerId,
        crate::world_api::RemoteArguments,
    )> {
        event.player.map(|player| {
            (
                crate::world_api::PlayerId(player),
                crate::world_api::RemoteArguments(event.arguments.clone()),
            )
        })
    }

    /// Reports arguments received from the server.
    #[api(
        event = "OnClientEvent", args = "args", arg_types = "...any",
        reflect = event("OnClientEvent")
    )]
    pub fn on_client_event(
        event: &crate::world::RemoteEventReceived,
    ) -> Option<(crate::world_api::RemoteArguments,)> {
        event
            .player
            .is_none()
            .then(|| (crate::world_api::RemoteArguments(event.arguments.clone()),))
    }
}

impl super::WorldRead<'_> {
    pub fn remote_rejections_since(
        &self,
        cursor: u64,
    ) -> (Vec<crate::world::RemoteRejection>, u64) {
        let log = self.world.remote_rejections();
        (log.since(cursor).cloned().collect(), log.end())
    }
}
