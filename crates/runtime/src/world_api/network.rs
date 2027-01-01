use super::WorldError;
use crate::instance::{ClassId, InstanceId};
use crate::session::{NetworkConnectionStats, NetworkMode, NetworkRuntimeStats};
use crate::world::World;

#[derive(Clone, Debug, PartialEq)]
pub struct NetworkConnection {
    pub peer: String,
    pub player: Option<super::PlayerId>,
    pub sent_bytes: u64,
    pub received_bytes: u64,
    pub ping: f32,
    pub packet_loss: f32,
    pub jitter: f32,
    pub retransmissions: f32,
}

impl NetworkConnection {
    fn of(stats: &NetworkConnectionStats) -> Self {
        Self {
            peer: stats.peer.clone(),
            player: stats.player_id.map(super::PlayerId),
            sent_bytes: stats.bytes_sent,
            received_bytes: stats.bytes_received,
            ping: stats.ping_ms,
            packet_loss: stats.packet_loss_percent,
            jitter: stats.jitter_ms,
            retransmissions: stats.retransmission_percent,
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct NetworkStats {
    pub connected: bool,
    pub client_count: usize,
    pub port: u16,
    pub sent_bytes: u64,
    pub received_bytes: u64,
    pub ping: f32,
    pub packet_loss: f32,
    pub jitter: f32,
    pub retransmissions: f32,
    pub mode: String,
    pub transport: String,
    pub server_time: f64,
    pub server_tick_rate: u32,
}

fn quality(connection: &NetworkConnectionStats) -> &'static str {
    let (rtt, loss) = (connection.ping_ms, connection.packet_loss_percent);
    if rtt < 60.0 && loss < 1.0 {
        "Excellent"
    } else if rtt < 120.0 && loss < 3.0 {
        "Good"
    } else if rtt < 220.0 && loss < 8.0 {
        "Fair"
    } else if rtt < 400.0 && loss < 20.0 {
        "Poor"
    } else {
        "Bad"
    }
}

#[derive(Clone, Copy)]
pub struct NetworkView<'w> {
    stats: &'w NetworkRuntimeStats,
    context: crate::datamodel::RuntimeContext,
}

impl NetworkView<'_> {
    pub fn is_server(&self) -> bool {
        self.context == crate::datamodel::RuntimeContext::Server
    }

    pub fn is_client(&self) -> bool {
        self.context == crate::datamodel::RuntimeContext::Client
    }

    pub fn is_studio(&self) -> bool {
        self.context == crate::datamodel::RuntimeContext::Studio
    }

    pub fn sent_bytes(&self) -> f64 {
        self.stats
            .connections
            .iter()
            .map(|c| c.bytes_sent)
            .sum::<u64>() as f64
    }
    pub fn received_bytes(&self) -> f64 {
        self.stats
            .connections
            .iter()
            .map(|c| c.bytes_received)
            .sum::<u64>() as f64
    }
    pub fn client_count(&self) -> i64 {
        self.stats.connections.len() as i64
    }
    pub fn port(&self) -> i64 {
        i64::from(self.stats.port)
    }
    pub fn connected(&self) -> bool {
        self.stats.connected
    }
    pub fn ping(&self) -> f32 {
        self.stats.connections.first().map_or(0.0, |c| c.ping_ms)
    }
    pub fn mode(&self) -> String {
        self.stats.mode.key().to_owned()
    }
    pub fn transport(&self) -> String {
        self.stats.transport.clone()
    }
    pub fn server_time(&self) -> f64 {
        self.stats.server_time
    }
    pub fn server_tick_rate(&self) -> i64 {
        i64::from(asterune_game_protocol::SERVER_TICK_RATE)
    }
    pub fn connections(&self) -> Vec<NetworkConnection> {
        self.stats
            .connections
            .iter()
            .map(NetworkConnection::of)
            .collect()
    }
    pub fn stats(&self) -> NetworkStats {
        let stats = self.stats;
        let first = stats.connections.first();
        NetworkStats {
            connected: stats.connected,
            client_count: stats.connections.len(),
            port: stats.port,
            sent_bytes: stats.connections.iter().map(|c| c.bytes_sent).sum(),
            received_bytes: stats.connections.iter().map(|c| c.bytes_received).sum(),
            ping: first.map_or(0.0, |c| c.ping_ms),
            packet_loss: first.map_or(0.0, |c| c.packet_loss_percent),
            jitter: first.map_or(0.0, |c| c.jitter_ms),
            retransmissions: first.map_or(0.0, |c| c.retransmission_percent),
            mode: stats.mode.key().to_owned(),
            transport: stats.transport.clone(),
            server_time: stats.server_time,
            server_tick_rate: asterune_game_protocol::SERVER_TICK_RATE,
        }
    }
    pub fn connection_quality(&self, player: Option<super::PlayerId>) -> Option<&'static str> {
        let stats = self.stats;
        let rank = |item: &NetworkConnectionStats| {
            ["Excellent", "Good", "Fair", "Poor", "Bad"]
                .iter()
                .position(|step| *step == quality(item))
                .unwrap_or_default()
        };
        let connection = match player {
            None if stats.mode == NetworkMode::Client => stats.connections.first(),
            None => stats.connections.iter().max_by(|left, right| {
                rank(left)
                    .cmp(&rank(right))
                    .then(left.ping_ms.total_cmp(&right.ping_ms))
            }),
            Some(player) => stats
                .connections
                .iter()
                .find(|connection| connection.player_id == Some(player.0)),
        };
        connection.map(quality)
    }
}

macro_rules! network_view {
    ($name:ident, $class:ident) => {
        #[doc = concat!("Read-only access to `", stringify!($class), "`.")]
        #[derive(Clone, Copy)]
        pub struct $name<'w>(NetworkView<'w>);

        impl<'w> $name<'w> {
            #[doc = concat!("Returns a view if `id` identifies a `", stringify!($class), "`.")]
            pub(crate) fn of(world: &'w World, id: InstanceId) -> Result<Self, WorldError> {
                match world.node(id) {
                    Some(node) if node.class == ClassId::$class => Ok(Self::unchecked(world)),
                    _ => Err(super::component_view::wrong(world, id, stringify!($class))),
                }
            }

            #[doc(hidden)]
            pub fn unchecked(world: &'w World) -> Self {
                Self(NetworkView {
                    stats: world.network_stats(),
                    context: world.data_model.context(),
                })
            }
        }

        impl<'w> std::ops::Deref for $name<'w> {
            type Target = NetworkView<'w>;

            fn deref(&self) -> &NetworkView<'w> {
                &self.0
            }
        }
    };
}

network_view!(NetworkRef, Network);

pub type NetworkMut<'w> = NetworkRef<'w>;

macro_rules! network_traffic {
    ($read:ident, $class:literal, family = $family:literal) => {
        #[asterune_macros::api(class = $class, family = $family, read = $read)]
        impl $read<'_> {
            /// Bytes sent over every connection.
            #[api(property = "SentBytes", read_only, ty = "number", reflect = property("SentBytes", Variant::Int(0)).read_only())]
            pub fn sent_bytes_property(&self) -> f64 {
                self.sent_bytes()
            }

            /// Bytes received over every connection.
            #[api(property = "ReceivedBytes", read_only, ty = "number", reflect = property("ReceivedBytes", Variant::Int(0)).read_only())]
            pub fn received_bytes_property(&self) -> f64 {
                self.received_bytes()
            }

            /// Each connection's traffic.
            #[api(method = "GetConnections", returns = "table", parallel = "ReadParallel", reflect = method("GetConnections"))]
            pub fn get_connections(
                &self,
            ) -> Result<Vec<crate::world_api::NetworkConnection>, WorldError> {
                Ok(self.connections())
            }

            /// The session's traffic at a glance.
            #[api(method = "GetStats", returns = "table", parallel = "ReadParallel", reflect = method("GetStats"))]
            pub fn get_stats(&self) -> Result<crate::world_api::NetworkStats, WorldError> {
                Ok(self.stats())
            }
        }
    };
}

macro_rules! network_listening {
    ($read:ident, $class:literal, family = $family:literal) => {
        #[asterune_macros::api(class = $class, family = $family, read = $read)]
        impl $read<'_> {
            /// How many clients are connected.
            #[api(property = "ClientCount", read_only, ty = "number", reflect = property("ClientCount", Variant::Int(0)).read_only())]
            pub fn client_count_property(&self) -> i64 {
                self.client_count()
            }

            /// The port it listens on.
            #[api(property = "Port", read_only, ty = "number", reflect = property("Port", Variant::Int(0)).read_only())]
            pub fn port_property(&self) -> i64 {
                self.port()
            }

            /// How many clients are connected.
            #[api(method = "GetClientCount", returns = "number", parallel = "ReadParallel", reflect = method("GetClientCount"))]
            pub fn get_client_count(&self) -> Result<i64, WorldError> {
                Ok(self.client_count())
            }
        }
    };
}

macro_rules! network_joining {
    ($read:ident, $class:literal, family = $family:literal) => {
        #[asterune_macros::api(class = $class, family = $family, read = $read)]
        impl $read<'_> {
            /// Whether it is connected.
            #[api(property = "Connected", read_only, reflect = property("Connected", Variant::Bool(false)).read_only())]
            pub fn connected_property(&self) -> bool {
                self.connected()
            }

            /// The round trip to the server, in milliseconds.
            #[api(property = "Ping", read_only, reflect = property("Ping", Variant::Float(0.0)).read_only())]
            pub fn ping_property(&self) -> f32 {
                self.ping()
            }
        }
    };
}

network_traffic!(NetworkRef, "Network", family = "network_service.traffic");
network_listening!(NetworkRef, "Network", family = "network_service.listening");
network_joining!(NetworkRef, "Network", family = "network_service.joining");

#[asterune_macros::api(class = "Network", family = "network_service.session", read = NetworkRef)]
impl NetworkRef<'_> {
    /// Whether this peer is a server (a script asks for its own side: a
    /// client script on a solo server is a client's).
    #[api(property = "IsServer", read_only, reflect = property("IsServer", Variant::Bool(false)).read_only())]
    pub fn is_server_property(&self) -> bool {
        self.is_server()
    }

    /// Whether this peer is a client (as `IsServer`, for the asking script).
    #[api(property = "IsClient", read_only, reflect = property("IsClient", Variant::Bool(false)).read_only())]
    pub fn is_client_property(&self) -> bool {
        self.is_client()
    }

    /// Whether this is Studio.
    #[api(property = "IsStudio", read_only, reflect = property("IsStudio", Variant::Bool(false)).read_only())]
    pub fn is_studio_property(&self) -> bool {
        self.is_studio()
    }

    /// Offline, Client, ListenServer or DedicatedServer.
    #[api(property = "Mode", read_only, reflect = property("Mode", Variant::String("Offline".into())).read_only())]
    pub fn mode_property(&self) -> String {
        self.mode()
    }

    /// What carries the session.
    #[api(property = "Transport", read_only, reflect = property("Transport", Variant::String("offline".into())).read_only())]
    pub fn transport_property(&self) -> String {
        self.transport()
    }

    /// The server's clock, in seconds.
    #[api(property = "ServerTime", read_only, reflect = property("ServerTime", Variant::Float(0.0)).read_only())]
    pub fn server_time_property(&self) -> f64 {
        self.server_time()
    }

    /// How many times a second the server steps.
    #[api(property = "ServerTickRate", read_only, ty = "number", reflect = property("ServerTickRate", Variant::Int(i64::from(asterune_game_protocol::SERVER_TICK_RATE))).read_only())]
    pub fn server_tick_rate_property(&self) -> i64 {
        self.server_tick_rate()
    }

    /// How a connection holds up (Excellent… Bad): `player`'s, the
    /// server's for a client, else the worst; nil with none.
    #[api(
        method = "GetConnectionQuality", args = "player", arg_types = "Player?",
        returns = "ConnectionQuality", parallel = "ReadParallel",
        reflect = method("GetConnectionQuality")
    )]
    pub fn get_connection_quality(
        &self,
        player: Option<crate::world_api::PlayerId>,
    ) -> Result<Option<String>, WorldError> {
        Ok(self.connection_quality(player).map(str::to_owned))
    }

    /// The link came up or went down: whether it is up now.
    #[api(event = "ConnectionChanged", args = "connected", reflect = event("ConnectionChanged"))]
    pub fn connection_changed(event: &bool) -> Option<(bool,)> {
        Some((*event,))
    }
}

impl World {
    #[doc(hidden)]
    pub fn network_service_id(&self) -> Option<InstanceId> {
        self.data_model.get_service(ClassId::Network)
    }

    pub fn network_stats(&self) -> &NetworkRuntimeStats {
        &self.network
    }

    pub fn set_network_stats(&mut self, stats: NetworkRuntimeStats) -> bool {
        let changed = self.network.connected != stats.connected
            || self.network.mode != stats.mode
            || self.network.connections.len() != stats.connections.len();
        let connected = stats.connected;
        self.network = stats;
        if changed {
            self.network_events.push(connected);
        }
        changed
    }

    pub fn network_events(&self) -> &crate::world::EventLog<bool> {
        &self.network_events
    }
}

impl<'w> super::WorldRead<'w> {
    pub fn network(&self) -> Result<NetworkRef<'w>, WorldError> {
        let id = self.world.network_service_id().ok_or(WorldError::Gone {
            class: "Network",
            id: InstanceId::default(),
        })?;
        NetworkRef::of(self.world, id)
    }

    pub fn network_events_since(&self, cursor: u64) -> (Vec<bool>, u64) {
        let log = self.world.network_events();
        (log.since(cursor).copied().collect(), log.end())
    }
}
