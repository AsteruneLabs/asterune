use std::collections::{HashMap, HashSet};
use std::rc::Rc;
use std::sync::mpsc;
use std::thread;
use std::time::{Duration, Instant};

#[cfg(not(feature = "astra"))]
use super::no_scripts::Scripts;
use anyhow::{Context, Result};
#[cfg(feature = "astra")]
use asterune_game_core::ScriptHost as Scripts;
use asterune_game_core::WorldRef;
use asterune_game_core::datamodel::RuntimeContext;
use asterune_game_core::game::GameBundle;
use asterune_game_core::schedule::{
    EngineSystem, Frame, FrameHost, HostSystem, Role, ScriptSystem, run_frame,
};
use asterune_game_core::serialize::load_astx;
use asterune_game_core::session::NetworkRuntimeStats;
use asterune_game_core::world::instance_replica::InstancePublisher;
use asterune_game_core::world::replica::ReplicaPublisher;
use asterune_game_core::{SimulationAuthority, World, game, log_pipe, profiler};
use asterune_game_protocol::replication::SharedStringDictionary;
use asterune_game_protocol::{
    BodyMotion, PlayerSnapshot, RemoteInvocation, SchemaManifest, ServerMessage,
};
use asterune_net::{Delivery, Lane};

use crate::metrics::{
    PHASE_BROADCAST, PHASE_COMMANDS, PHASE_LIFECYCLE, PHASE_PHYSICS, PHASE_REPLICATION,
    PHASE_SCRIPTS, PHASE_TOUCHES, PHASES, ServerMetrics,
};
use crate::runtime::profile::{ServerProfile, TickInput};
use crate::runtime::rate_limit::{ClientRateLimiter, rate_category};
use crate::runtime::remotes::{RemoteEndpointState, remote_endpoint_state};

const SCHEDULE_EVERY: Duration = Duration::from_millis(500);

pub const TICK_RATE: u16 = asterune_game_protocol::SERVER_TICK_RATE as u16;
fn publication_due(tick: u64, rate: u16) -> bool {
    let rate = u64::from(rate);
    let hz = u64::from(TICK_RATE);
    (tick % hz) * rate % hz < rate
}
const TICK_REPORT_INTERVAL: u64 = TICK_RATE as u64 * 5;

pub struct JoinRequest {
    pub address: Option<String>,
    pub player_id: i64,
    pub session: u64,
    pub username: String,
    pub join_payload: asterune_game_protocol::RemoteValue,
    pub local_blobs: Option<String>,
    pub blob_cache: bool,
}

pub enum Command {
    Shutdown(mpsc::SyncSender<()>),
    Snapshot(mpsc::SyncSender<Result<Vec<u8>, String>>),
    NetworkStats(NetworkRuntimeStats),
    Join(JoinRequest),
    BlobRequest {
        session: u64,
        blobs: Vec<asterune_game_protocol::BlobId>,
    },
    Inputs {
        delivery: u32,
        player_id: i64,
        session: u64,
        object: u64,
        inputs: Vec<asterune_game_protocol::TickInput>,
    },
    Ping {
        session: u64,
        nonce: u64,
    },
    Animation {
        player_id: i64,
        session: u64,
        graphs: Vec<asterune_game_protocol::GraphUpdate>,
    },
    RemoteEvent {
        player_id: i64,
        session: u64,
        invocation: RemoteInvocation,
    },
    RemoteFunction {
        player_id: i64,
        session: u64,
        invocation: RemoteInvocation,
    },
    RemoteFunctionResult {
        player_id: i64,
        session: u64,
        call_id: u64,
        result: Result<Vec<asterune_game_protocol::RemoteValue>, String>,
    },
    OwnedPhysics {
        delivery: u32,
        player_id: i64,
        session: u64,
        sequence: u32,
        parts: Vec<BodyMotion>,
    },
    ClickPart {
        player_id: i64,
        session: u64,
        part_id: u64,
    },
    HoverPart {
        player_id: i64,
        session: u64,
        part_id: Option<u64>,
    },
    Prompt {
        player_id: i64,
        session: u64,
        prompt: u64,
        holding: bool,
    },
    Leave {
        player_id: i64,
        session: u64,
    },
    Control(RuntimeControl),
}

pub enum RuntimeControl {
    AdminCommand {
        name: String,
        args: serde_json::Value,
        reply: crate::control::Responder<serde_json::Value>,
    },
    Players(crate::control::Responder<Vec<crate::control::PlayerInfo>>),
    Info {
        endpoint: crate::control::ServerInfo,
        reply: crate::control::Responder<crate::control::ServerInfo>,
    },
    Teleport {
        player_id: i64,
        position: glam::Vec3,
        reply: crate::control::Responder<()>,
    },
    SetSimulationSettings {
        settings: crate::SimulationSettings,
        reply: crate::control::Responder<()>,
    },
    SetMaxPlayers(usize),
}

#[derive(Clone)]
pub struct OutboundTx {
    tx: tokio::sync::mpsc::UnboundedSender<Outbound>,
    wake: asterune_net::Wake,
}

impl OutboundTx {
    pub fn new(tx: tokio::sync::mpsc::UnboundedSender<Outbound>, wake: asterune_net::Wake) -> Self {
        Self { tx, wake }
    }

    pub fn send(&self, outbound: Outbound) -> bool {
        let sent = self.tx.send(outbound).is_ok();
        self.wake.notify();
        sent
    }
}

#[derive(Clone, Copy, Debug, Default)]
pub struct RuntimeTuning {
    pub rate_limits: super::rate_limit::RateLimits,
    pub replication_rate: Option<u16>,
    pub simulation: crate::SimulationSettings,
    pub untrusted: bool,
}

impl RuntimeTuning {
    pub(super) fn grant_capabilities(&self, world: &mut World) {
        use asterune_game_core::capabilities::{Capabilities, ShippedScripts};
        let scripts = if self.untrusted {
            ShippedScripts::Untrusted
        } else {
            ShippedScripts::Exported
        };
        world.set_capabilities(Capabilities::all(), scripts);
    }
}

pub(super) struct SentTerrain {
    pub(super) loaded: asterune_game_core::instance::TerrainField,
    pub(super) sent: asterune_game_core::instance::TerrainField,
    pub(super) stamp: (u64, u64),
    pub(super) water_owed: Vec<u64>,
}

impl SentTerrain {
    pub(super) fn of(world: &asterune_game_core::World) -> Self {
        let field = world.terrain().map(|terrain| &terrain.field);
        Self {
            loaded: field.cloned().unwrap_or_default(),
            sent: field.cloned().unwrap_or_default(),
            stamp: field.map_or((0, 0), |field| (field.generation(), field.revision())),
            water_owed: Vec::new(),
        }
    }
}

pub fn delivery_for(message: &ServerMessage) -> Delivery {
    match message {
        ServerMessage::Physics { .. } => Delivery::Unreliable(Lane::GAMEPLAY),
        ServerMessage::Pong(_) => Delivery::Unreliable(Lane::CONTROL),
        ServerMessage::Schema(_)
        | ServerMessage::Error { .. }
        | ServerMessage::PlayerJoined(_)
        | ServerMessage::PlayerLeft(_)
        | ServerMessage::PlaceContent { .. }
        | ServerMessage::Notice { .. }
        | ServerMessage::JoinData { .. }
        | ServerMessage::JoinDataPage { .. } => Delivery::ReliableOrdered(Lane::CONTROL),
        _ => Delivery::ReliableOrdered(Lane::STATE),
    }
}

pub enum Outbound {
    Admitted(u64),
    Message {
        session: u64,
        message: ServerMessage,
        delivery: Delivery,
    },
    Broadcast {
        targets: Vec<u64>,
        payloads: Vec<std::sync::Arc<[u8]>>,
        delivery: Delivery,
    },
    Joinable(bool),
    Kick {
        session: u64,
        code: String,
        message: String,
    },
}

pub const GAMEPLAY_QUEUE_CAPACITY: usize = 8 * 1024;

pub(crate) const NATIVE_INVOCATION: u64 = 1 << 61;

pub const MAX_COMMANDS_PER_TICK: u64 = 2048;

pub const COMMAND_TIME_BUDGET: Duration = Duration::from_millis(8);

#[derive(Clone)]
pub struct RuntimeHandle {
    control: mpsc::Sender<Command>,
    gameplay: mpsc::SyncSender<Command>,
    metrics: std::sync::Arc<ServerMetrics>,
}

impl RuntimeHandle {
    pub fn send(&self, command: Command) {
        if rate_category(&command).is_some() {
            if self.gameplay.try_send(command).is_err() {
                self.metrics
                    .commands_dropped
                    .fetch_add(1, std::sync::atomic::Ordering::Relaxed);
            }
        } else {
            let _ = self.control.send(command);
        }
    }
}

pub(crate) const REJOIN_PATIENCE: Duration = Duration::from_secs(30);

pub(super) struct Player {
    pub(super) address: Option<String>,
    pub(super) session: u64,
    pub(super) username: String,
    pub(super) joined_at: Instant,
    pub(super) last_heard: Instant,
    pub(super) join_payload: asterune_game_protocol::RemoteValue,
    pub(super) owned_samples: HashMap<u64, OwnedSample>,
    pub(super) relevant_bodies: Option<HashSet<u64>>,
    pub(super) remote_strings: SharedStringDictionary,
    pub(super) outbound_remote_strings: SharedStringDictionary,
}

pub(super) struct OwnedSample {
    pub(super) sequence: u32,
    pub(super) epoch: u32,
    pub(super) at: Instant,
}

impl Player {
    pub(super) fn snapshot(&self, player_id: i64, world: &World) -> PlayerSnapshot {
        PlayerSnapshot {
            id: player_id,
            username: self.username.clone(),
            controlled: world.controlled_by(player_id),
            viewed: world.viewed_by(player_id),
        }
    }
}

#[derive(Clone, Debug, Default)]
pub struct PlaceSource {
    pub script_path: Option<String>,
    pub place_path: Option<String>,
    pub bundle_path: Option<String>,
    pub bundle_bytes: Option<std::sync::Arc<[u8]>>,
    pub start_place: Option<String>,
}

impl PlaceSource {
    pub fn read_bundle(&self) -> Option<Result<std::borrow::Cow<'_, [u8]>>> {
        if let Some(bytes) = &self.bundle_bytes {
            return Some(Ok(std::borrow::Cow::Borrowed(bytes)));
        }
        let path = self.bundle_path.as_ref()?;
        Some(
            std::fs::read(path)
                .map(std::borrow::Cow::Owned)
                .with_context(|| format!("failed to read game bundle {path}")),
        )
    }
}

fn generate_session_id() -> String {
    let mut state = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|elapsed| elapsed.as_nanos() as u64)
        .unwrap_or(0x1234_5678)
        ^ (std::process::id() as u64).wrapping_mul(0x9E37_79B9_7F4A_7C15);
    let mut next = || {
        state = state.wrapping_add(0x9E37_79B9_7F4A_7C15);
        let mut z = state;
        z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
        z ^ (z >> 31)
    };
    let mut bytes = [0u8; 16];
    bytes[..8].copy_from_slice(&next().to_le_bytes());
    bytes[8..].copy_from_slice(&next().to_le_bytes());
    bytes[6] = (bytes[6] & 0x0f) | 0x40;
    bytes[8] = (bytes[8] & 0x3f) | 0x80;
    let hex = |slice: &[u8]| -> String { slice.iter().map(|byte| format!("{byte:02x}")).collect() };
    format!(
        "{}-{}-{}-{}-{}",
        hex(&bytes[0..4]),
        hex(&bytes[4..6]),
        hex(&bytes[6..8]),
        hex(&bytes[8..10]),
        hex(&bytes[10..16]),
    )
}

pub fn spawn(
    metrics: std::sync::Arc<ServerMetrics>,
    max_players: usize,
    game_name: String,
    session_id: Option<String>,
    place_source: PlaceSource,
    native: Option<asterune_game_core::native::Install>,
    restore: Option<Vec<u8>>,
    rejoin_patience: Duration,
    providers: asterune_game_core::providers::Providers,
    tuning: RuntimeTuning,
    outbound: OutboundTx,
) -> Result<RuntimeHandle> {
    let place_id = 0;
    let server_id = session_id.clone().unwrap_or_else(generate_session_id);
    let bundle_bytes = place_source
        .read_bundle()
        .transpose()?
        .map(|bytes| bytes.into_owned());
    let PlaceSource {
        script_path,
        place_path,
        bundle_path,
        start_place,
        ..
    } = place_source;
    let bundled = bundle_path.is_some() || bundle_bytes.is_some();
    let source = match (script_path, place_path.as_ref(), bundled) {
        (Some(path), _, _) => std::fs::read_to_string(&path)
            .with_context(|| format!("failed to read game script {path}"))?,
        (None, Some(_), _) | (None, None, true) => String::new(),
        (None, None, false) => {
            include_str!("../../../../engine/assets/scripts/places/default.astra").to_owned()
        }
    };
    let bundle = match bundle_bytes {
        Some(bytes) => {
            let name = bundle_path.as_deref().unwrap_or("the game");
            Some(
                game::load_bundle(&bytes)
                    .map_err(|error| anyhow::anyhow!("failed to load {name}: {error}"))?,
            )
        }
        None => None,
    };
    let (control_tx, control_rx) = mpsc::channel();
    let (gameplay_tx, gameplay_rx) = mpsc::sync_channel(GAMEPLAY_QUEUE_CAPACITY);
    let (ready_tx, ready_rx) = mpsc::sync_channel(1);
    let handle = RuntimeHandle {
        control: control_tx,
        gameplay: gameplay_tx,
        metrics: std::sync::Arc::clone(&metrics),
    };
    let session_code = session_id;
    thread::Builder::new()
        .name("asterune-game-runtime".into())
        .spawn(move || {
            if let Err(error) = run(
                metrics,
                control_rx,
                gameplay_rx,
                outbound,
                max_players,
                &game_name,
                place_id,
                &server_id,
                &source,
                place_path.as_deref(),
                bundle,
                start_place.as_deref(),
                native,
                restore,
                rejoin_patience,
                providers,
                session_code,
                tuning,
                ready_tx,
            ) {
                tracing::error!(%error, "Game runtime stopped");
            }
        })?;
    match ready_rx
        .recv()
        .context("game runtime exited during startup")?
    {
        Ok(()) => {}
        Err(message) => anyhow::bail!("game runtime initialization failed: {message}"),
    }
    Ok(handle)
}

#[derive(Clone, Debug, Default)]
pub(super) struct PlaceArrival {
    pub(super) data: Option<String>,
    pub(super) spawn: Option<String>,
}

pub(super) struct Runtime {
    pub(super) metrics: std::sync::Arc<ServerMetrics>,
    pub(super) tick: u64,
    pub(super) replication_rate: u16,
    announced_joinable: Option<bool>,
    pub(super) world: WorldRef,
    pub(super) scripts: Scripts,
    pub(super) break_cursor: u64,
    pub(super) outbound: OutboundTx,
    pub(super) players: HashMap<i64, Player>,
    pub(super) awaiting_rejoin: HashMap<i64, Instant>,
    pub(super) max_players: usize,
    pub(super) place_id: i64,
    pub(super) game_name: String,
    pub(super) server_id: String,
    pub(super) source: String,
    pub(super) bundle: Option<GameBundle>,
    pub(super) client_place: Rc<game::ClientPlace>,
    pub(super) local_blob_players: HashSet<i64>,
    pub(super) replicas: ReplicaPublisher,
    pub(super) instances: InstancePublisher,
    pub(super) unsettled: HashSet<i64>,
    pub(super) place_key: String,
    pub(super) native: Option<asterune_game_core::native::Install>,
    pub(super) live_settings: Option<asterune_game_core::live_settings::SessionChannel>,
    pub(super) place_origin: Option<String>,
    pub(super) place_delivery: asterune_game_protocol::PlaceDelivery,
    pub(super) place_arrivals: HashMap<i64, PlaceArrival>,
    pub(super) session_code: Option<String>,
    pub(super) last_physics: HashMap<u64, asterune_game_protocol::replication::MotionDelta>,
    pub(super) motion_round: u64,
    pub(super) announced_simulation: crate::SimulationSettings,
    pub(super) last_player_state: HashMap<i64, PlayerSnapshot>,
    pub(super) pointed_parts: HashMap<i64, u64>,
    pub(super) terrain: SentTerrain,
    pub(super) last_scene: asterune_game_protocol::SceneSnapshot,
    pub(super) last_scene_rules: u64,
    pub(super) last_remotes: HashMap<u64, RemoteEndpointState>,
    pub(super) schema: SchemaManifest,
    pub(super) pending_remote_calls: HashMap<u64, (u64, u64)>,
    pub(super) script_invocations: HashMap<u64, u64>,
    pub(super) inbound_invocations: HashMap<u64, (u64, u64)>,
    pub(super) rate_limits: HashMap<u64, ClientRateLimiter>,
    pub(super) tuning: RuntimeTuning,
    pub(super) links: HashMap<i64, asterune_game_core::session::NetworkConnectionStats>,
    pub(super) started: Instant,
    pub(super) providers: asterune_game_core::providers::Providers,
    pub(super) client_authored_parts: HashSet<u64>,
    pub(super) predictions: HashMap<i64, asterune_game_core::world::PredictionServer>,
    pub(super) animation_relay: asterune_game_protocol::animation::GraphRelay,
    pub(super) animation_inbox: Vec<(i64, asterune_game_protocol::GraphUpdate)>,
    pub(super) animation_synced: HashSet<i64>,
}

fn run(
    metrics: std::sync::Arc<ServerMetrics>,
    control_rx: mpsc::Receiver<Command>,
    gameplay_rx: mpsc::Receiver<Command>,
    outbound: OutboundTx,
    max_players: usize,
    game_name: &str,
    place_id: i64,
    server_id: &str,
    source: &str,
    place_path: Option<&str>,
    bundle: Option<GameBundle>,
    start_place: Option<&str>,
    native: Option<asterune_game_core::native::Install>,
    restore: Option<Vec<u8>>,
    rejoin_patience: Duration,
    mut providers: asterune_game_core::providers::Providers,
    session_code: Option<String>,
    tuning: RuntimeTuning,
    ready: mpsc::SyncSender<std::result::Result<(), String>>,
) -> Result<()> {
    let opening =
        bundle.as_ref().map(
            |bundle| match start_place.and_then(|key| bundle.by_key(key)) {
                Some(place) => place,
                None => {
                    if let Some(key) = start_place {
                        tracing::warn!(key, "Place not in bundle; opening start place");
                    }
                    bundle.start()
                }
            },
        );
    let place_id = opening.map_or(place_id, |place| place.entry.id);
    let place_key = opening.map_or_else(String::new, |place| place.entry.key.clone());
    let place_bytes = match opening {
        Some(place) => Some(place.bytes().map_err(|error| anyhow::anyhow!("{error}"))?),
        None => match place_path {
            Some(path) => Some(
                std::fs::read(path)
                    .with_context(|| format!("failed to read game place {path}"))?
                    .into(),
            ),
            None => None,
        },
    };
    let client_place = match place_bytes.as_deref() {
        Some(bytes) => game::client_place(bytes)
            .map_err(|error| anyhow::anyhow!("failed to build the client place: {error}"))?,
        None => game::ClientPlace::empty(),
    };
    let client_place_ids = client_place.ids().to_vec();
    let mut replicas = ReplicaPublisher::new();
    replicas.set_content(&client_place_ids);
    let mut instances = InstancePublisher::new();
    instances.set_content_arena(client_place.arena(), &client_place_ids);
    let client_place = Rc::new(client_place);
    let mut awaiting_rejoin: Vec<i64> = Vec::new();
    let restored = match (restore, native) {
        (Some(bytes), Some(install)) => {
            let snapshot = asterune_game_core::restore::WorldSnapshot::from_bytes(&bytes)
                .map_err(|error| anyhow::anyhow!("{error}"))?;
            let (world, report) = World::restore(
                snapshot,
                asterune_game_core::schedule::Role::Server,
                &asterune_core_scripts::native::all(),
                install,
            )
            .map_err(|error| anyhow::anyhow!("{error}"))?;
            for line in report.lines() {
                tracing::info!("Restore: {line}");
            }
            let players = world.restored_players();
            tracing::info!(
                "Restored {} declared values; {} players rejoin",
                report.restored.len(),
                players.len()
            );
            awaiting_rejoin = players;
            Some(world)
        }
        (Some(bytes), None) => {
            let snapshot = asterune_game_core::restore::WorldSnapshot::from_bytes(&bytes)
                .map_err(|error| anyhow::anyhow!("{error}"))?;
            let place = match place_bytes.as_deref() {
                Some(bytes) => load_astx(bytes)
                    .map_err(|error| anyhow::anyhow!("failed to load the edited place: {error}"))?,
                None => asterune_game_core::instance::InstanceArena::default(),
            };
            let (world, updated) = World::restore_scripted(snapshot, &place)
                .map_err(|error| anyhow::anyhow!("{error}"))?;
            let players = world.restored_players();
            tracing::info!(
                "Restored the session with {updated} edited script(s); {} players rejoin",
                players.len()
            );
            awaiting_rejoin = players;
            Some(world)
        }
        (None, _) => None,
    };
    let is_restored = restored.is_some();
    let world = if let Some(world) = restored {
        WorldRef::new(world)
    } else if let Some(bytes) = place_bytes.as_deref() {
        let arena = load_astx(bytes)
            .map_err(|error| anyhow::anyhow!("failed to load the game place: {error}"))?;
        WorldRef::new(World::from_instance_arena(RuntimeContext::Server, arena)?)
    } else {
        WorldRef::new(World::new())
    };
    providers.attach(&mut world.borrow_mut());
    tuning.grant_capabilities(&mut world.borrow_mut());
    world.borrow_mut().entities_mut().publisher_mut().activate();
    world.borrow_mut().set_serving(true);
    world
        .borrow_mut()
        .set_simulation_settings(tuning.simulation)
        .map_err(anyhow::Error::msg)?;
    {
        let mut world = world.borrow_mut();
        world.places_mut().set_place_id(place_id);
        if let Some(bundle) = &bundle {
            if is_restored {
                game::resume_session(&mut world, bundle, &place_key);
            } else {
                game::begin_session(&mut world, bundle, &place_key);
            }
        }
    }
    if !is_restored {
        world
            .borrow_mut()
            .install_game(
                asterune_game_core::schedule::Role::Server,
                &asterune_core_scripts::native::all(),
                native.unwrap_or(no_game),
            )
            .map_err(|error| anyhow::anyhow!("the game's install failed: {error}"))?;
    }
    let terrain = SentTerrain::of(&world.borrow());
    note_identity(&mut world.borrow_mut(), server_id, bundle.as_ref());
    #[cfg(feature = "astra")]
    let initialized = (|| -> Result<Scripts> {
        let scripts = Scripts::new(world.clone(), game_name)?;
        scripts.run(source, "Server.Main")?;
        Ok(scripts)
    })();
    #[cfg(not(feature = "astra"))]
    let initialized: Result<Scripts> = {
        let _ = (source, &place_key, game_name);
        Ok(Scripts::new(world.clone()))
    };
    let initial_joinable = world
        .borrow()
        .data_model
        .network_settings()
        .join_in_progress;
    let scripts = match initialized {
        Ok(scripts) => {
            let _ = outbound.send(Outbound::Joinable(initial_joinable));
            scripts
        }
        Err(error) => {
            let _ = ready.send(Err(error.to_string()));
            return Err(error);
        }
    };

    let last_scene = world.borrow().scene_snapshot();
    let last_remotes = remote_endpoint_state(&world.borrow());
    let mut runtime = Runtime {
        break_cursor: 0,
        metrics: std::sync::Arc::clone(&metrics),
        unsettled: HashSet::new(),
        last_physics: HashMap::new(),
        motion_round: 0,
        announced_simulation: tuning.simulation,
        last_player_state: HashMap::new(),
        pointed_parts: HashMap::new(),
        terrain,
        last_scene,
        last_scene_rules: 0,
        last_remotes,
        world,
        scripts,
        outbound,
        players: HashMap::new(),
        awaiting_rejoin: {
            let deadline = Instant::now() + rejoin_patience;
            awaiting_rejoin
                .into_iter()
                .map(|player| (player, deadline))
                .collect()
        },
        max_players,
        place_id,
        place_key: place_key.clone(),
        native,
        live_settings: providers.announce(asterune_game_core::live_settings::SessionInfo {
            pid: std::process::id(),
            role: "server".to_owned(),
            project: asterune_env::PROJECT.path(),
            place: place_key.clone(),
        }),
        place_origin: None,
        game_name: game_name.to_owned(),
        server_id: server_id.to_owned(),
        source: source.to_owned(),
        bundle,
        client_place,
        local_blob_players: HashSet::new(),
        replicas,
        instances,
        place_delivery: asterune_game_protocol::PlaceDelivery::FIRST,
        place_arrivals: HashMap::new(),
        session_code,
        schema: SchemaManifest::default(),
        pending_remote_calls: HashMap::new(),
        script_invocations: HashMap::new(),
        inbound_invocations: HashMap::new(),
        rate_limits: HashMap::new(),
        tuning,
        links: HashMap::new(),
        started: Instant::now(),
        providers,
        client_authored_parts: HashSet::new(),
        predictions: HashMap::new(),
        animation_relay: Default::default(),
        animation_inbox: Vec::new(),
        animation_synced: HashSet::new(),
        tick: 0,
        replication_rate: TICK_RATE,
        announced_joinable: Some(initial_joinable),
    };
    runtime.replication_rate = tuning
        .replication_rate
        .unwrap_or(
            runtime
                .world
                .borrow()
                .data_model
                .network_settings()
                .replication_rate,
        )
        .clamp(1, TICK_RATE);

    let step = Duration::from_secs_f64(1.0 / f64::from(TICK_RATE));
    let mut next = Instant::now();
    let mut tick = 0u64;
    let mut budget = TickBudget::default();
    let mut schedule_sent: Option<Instant> = None;
    profiler::listen();
    let mut profile = ServerProfile::new(f32::from(TICK_RATE));
    let mut held: std::collections::VecDeque<Command> = std::collections::VecDeque::new();
    loop {
        let now = Instant::now();
        profile.begin_tick(now);
        runtime.tick = tick + 1;
        let mut frame = Frame::new(step.as_secs_f32(), Role::Server)
            .with_world_step(step.as_secs_f32(), SimulationAuthority::Server);
        let mut host = ServerTick {
            runtime: &mut runtime,
            control_rx: &control_rx,
            held: &mut held,
            gameplay_rx: &gameplay_rx,
            metrics: &metrics,
            now,
            baseline: None,
            shutdown: None,
        };
        run_frame(&mut host, &mut frame);
        if tick == 0 {
            let _ = ready.send(Ok(()));
        }
        if let Some(done) = host.shutdown.take() {
            runtime.shutdown(step);
            let _ = done.send(());
            return Ok(());
        }
        if let Some(prefix) = log_pipe::log_pipe()
            && schedule_sent.is_none_or(|sent| now.duration_since(sent) >= SCHEDULE_EVERY)
        {
            schedule_sent = Some(now);
            #[cfg(feature = "astra")]
            asterune_log::pipe_line(
                prefix,
                serde_json::json!({
                    "schedule": runtime.scripts.schedule_report_for(Role::Server)
                }),
            );
        }
        metrics.record_systems(
            frame
                .timings()
                .rows()
                .map(|(system, ms)| (system.label(), ms)),
        );
        let mut phases = [0.0f32; PHASES.len()];
        for (system, ms) in frame.timings().rows() {
            phases[metrics_phase(system)] += ms;
        }
        for (phase, ms) in phases.into_iter().enumerate() {
            if ms > 0.0 {
                metrics.add_phase(phase, Duration::from_secs_f32(ms / 1000.0));
            }
        }
        tick += 1;

        let cost = now.elapsed();
        if profile.active() {
            let instances = runtime.world.borrow().instances().len();
            profile.record(TickInput {
                tick,
                started: now,
                cost,
                timings: frame.timings(),
                players: runtime.players.len(),
                instances,
                astra_heap: runtime.scripts.used_memory(),
                metrics: &metrics,
            });
        } else {
            profile.idle(now);
        }
        budget.record(cost);
        metrics.record_tick(cost, step);
        metrics.players.store(
            runtime.players.len() as u64,
            std::sync::atomic::Ordering::Relaxed,
        );
        if tick.is_multiple_of(TICK_REPORT_INTERVAL) {
            budget.report(step);
        }

        next += step;
        let now = Instant::now();
        if next > now {
            let idle = next - now;
            metrics
                .sleep_ns
                .fetch_add(idle.as_nanos() as u64, std::sync::atomic::Ordering::Relaxed);
            idle_until(&mut runtime, &control_rx, &mut held, next);
        } else if now.duration_since(next) > step * 5 {
            next = now;
        }
    }
}

fn idle_until(
    runtime: &mut Runtime,
    control_rx: &mpsc::Receiver<Command>,
    held: &mut std::collections::VecDeque<Command>,
    deadline: Instant,
) {
    loop {
        let now = Instant::now();
        if now >= deadline {
            return;
        }
        match control_rx.recv_timeout(deadline - now) {
            Ok(command @ Command::Join(_)) if held.is_empty() => {
                runtime.handle_command(command, Instant::now());
                while Instant::now() < deadline
                    && let Ok(next) = control_rx.try_recv()
                {
                    if !matches!(next, Command::Join(_)) {
                        held.push_back(next);
                        break;
                    }
                    runtime.handle_command(next, Instant::now());
                }
                if !runtime.unsettled.is_empty() {
                    runtime.replicate_world();
                }
            }
            Ok(command) => held.push_back(command),
            Err(mpsc::RecvTimeoutError::Timeout) => return,
            Err(mpsc::RecvTimeoutError::Disconnected) => {
                thread::sleep(deadline - now);
                return;
            }
        }
    }
}

struct ServerTick<'a> {
    runtime: &'a mut Runtime,
    control_rx: &'a mpsc::Receiver<Command>,
    gameplay_rx: &'a mpsc::Receiver<Command>,
    metrics: &'a ServerMetrics,
    now: Instant,
    baseline: Option<Vec<asterune_game_core::world::MotionKey>>,
    shutdown: Option<mpsc::SyncSender<()>>,
    held: &'a mut std::collections::VecDeque<Command>,
}

impl FrameHost for ServerTick<'_> {
    fn scripts(&self) -> Option<&dyn asterune_game_core::schedule::ScriptRuntime> {
        #[cfg(feature = "astra")]
        return Some(&self.runtime.scripts);
        #[cfg(not(feature = "astra"))]
        None
    }

    fn world(&self) -> &WorldRef {
        &self.runtime.world
    }

    fn run(&mut self, system: HostSystem, frame: &mut Frame) {
        let runtime = &mut *self.runtime;
        match system {
            HostSystem::ServerCommands => {
                if let Some(done) = self.commands() {
                    self.shutdown = Some(done);
                    frame.halt();
                }
                self.runtime
                    .step_predictions(asterune_game_core::world::TICK_DT);
                self.runtime.note_silent_players(self.now);
                self.runtime.update_hovers();
            }
            HostSystem::MotionBaseline | HostSystem::LateMotionBaseline => {
                self.baseline = Some(runtime.owned_motion());
            }
            HostSystem::AuthoredMotion | HostSystem::LateAuthoredMotion => {
                if let Some(before) = self.baseline.take() {
                    runtime.replicate_authored_motion(before);
                }
            }
            HostSystem::RemoteImpulses => {
                runtime.replicate_remote_impulses();
                runtime.replicate_camera_impulses();
                runtime.replicate_breaks();
                self.metrics.physics_bodies.store(
                    runtime.world.borrow().physics_body_count() as u64,
                    std::sync::atomic::Ordering::Relaxed,
                );
            }
            HostSystem::ServiceRequests => {
                runtime.flush_script_remotes();
                runtime.flush_script_invocations();
                #[cfg(feature = "astra")]
                for (session, message) in runtime.scripts.take_player_notices() {
                    runtime.reliable(
                        session,
                        ServerMessage::Notice {
                            category: "server".into(),
                            severity: "info".into(),
                            message,
                        },
                    );
                }
                runtime.flush_data_store_requests();
                runtime.flush_content_requests();
                runtime.flush_http_requests();
                runtime.flush_place_requests();
                if let Some(channel) = &mut runtime.live_settings {
                    channel.set_place(&runtime.place_key);
                    channel.poll(&mut runtime.world.borrow_mut());
                }
            }
            HostSystem::Lifecycle => {
                let now = self.now;
                runtime.process_kicks();
                runtime.expire_rejoins(now);
            }
            HostSystem::ServerReplication => {
                let joinable = runtime
                    .world
                    .borrow()
                    .data_model
                    .network_settings()
                    .join_in_progress;
                if runtime.announced_joinable != Some(joinable) {
                    runtime.announced_joinable = Some(joinable);
                    let _ = runtime.outbound.send(Outbound::Joinable(joinable));
                }
                let settings = runtime.world.borrow().simulation_settings();
                if runtime.announced_simulation != settings {
                    runtime.announced_simulation = settings;
                    runtime.broadcast_reliable(&ServerMessage::Simulation {
                        delivery: runtime.replica_delivery(),
                        settings,
                    });
                }
                if publication_due(runtime.tick, runtime.replication_rate) {
                    runtime.replicate_world();
                }
            }
            HostSystem::Broadcast => {
                let configured = runtime.world.borrow().simulation_settings().motion_rate;
                let rate = if configured == 0 {
                    runtime.replication_rate
                } else {
                    configured
                };
                if publication_due(runtime.tick, rate) {
                    runtime.broadcast_physics(runtime.tick, rate);
                }
            }
            HostSystem::ClientInput
            | HostSystem::NetworkPoll
            | HostSystem::GuiFocus
            | HostSystem::RemoteInterpolation
            | HostSystem::CameraBrain
            | HostSystem::WorldSubsteps
            | HostSystem::ClientRemotes
            | HostSystem::ClientReplication
            | HostSystem::PlaceRequests
            | HostSystem::CoreRequests
            | HostSystem::ScriptCamera => {}
        }
    }
}

impl ServerTick<'_> {
    fn commands(&mut self) -> Option<mpsc::SyncSender<()>> {
        let runtime = &mut *self.runtime;
        let now = self.now;
        let before = runtime.owned_motion();
        runtime.client_authored_parts.clear();
        let mut handled = 0u64;
        while let Some(command) = self
            .held
            .pop_front()
            .or_else(|| self.control_rx.try_recv().ok())
        {
            let command = match command {
                Command::Shutdown(done) => return Some(done),
                Command::Snapshot(reply) => {
                    let snapshot = runtime
                        .world
                        .borrow()
                        .capture()
                        .and_then(|snapshot| snapshot.to_bytes())
                        .map_err(|error| error.to_string());
                    let _ = reply.send(snapshot);
                    continue;
                }
                command => command,
            };
            runtime.handle_command(command, now);
            handled += 1;
        }
        if !runtime.unsettled.is_empty() {
            runtime.replicate_world();
        }
        let mut gameplay = 0u64;
        while gameplay < MAX_COMMANDS_PER_TICK && now.elapsed() < COMMAND_TIME_BUDGET {
            let Ok(command) = self.gameplay_rx.try_recv() else {
                break;
            };
            runtime.handle_command(command, now);
            gameplay += 1;
        }
        handled += gameplay;
        if gameplay >= MAX_COMMANDS_PER_TICK || now.elapsed() >= COMMAND_TIME_BUDGET {
            self.metrics
                .command_budget_exhausted
                .fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        }
        runtime.replicate_authored_motion(before);
        runtime.client_authored_parts.clear();
        self.metrics
            .commands_handled
            .fetch_add(handled, std::sync::atomic::Ordering::Relaxed);
        self.metrics
            .command_backlog_max
            .fetch_max(handled, std::sync::atomic::Ordering::Relaxed);
        None
    }
}

fn metrics_phase(system: EngineSystem) -> usize {
    match system {
        EngineSystem::Host(HostSystem::ServerCommands) => PHASE_COMMANDS,
        EngineSystem::World(_)
        | EngineSystem::Script(ScriptSystem::PhysicsStep)
        | EngineSystem::Host(HostSystem::RemoteImpulses) => PHASE_PHYSICS,
        EngineSystem::Script(ScriptSystem::Touches)
        | EngineSystem::Host(HostSystem::LateMotionBaseline) => PHASE_TOUCHES,
        EngineSystem::Host(HostSystem::Lifecycle) => PHASE_LIFECYCLE,
        EngineSystem::Host(HostSystem::ServerReplication) => PHASE_REPLICATION,
        EngineSystem::Host(HostSystem::Broadcast) => PHASE_BROADCAST,
        _ => PHASE_SCRIPTS,
    }
}

#[derive(Default)]
struct TickBudget {
    total: Duration,
    worst: Duration,
    ticks: u32,
}

impl TickBudget {
    fn record(&mut self, cost: Duration) {
        self.total += cost;
        self.worst = self.worst.max(cost);
        self.ticks += 1;
    }

    fn report(&mut self, step: Duration) {
        let sampled = std::mem::take(self);
        if sampled.ticks == 0 {
            return;
        }
        let mean = sampled.total / sampled.ticks;
        if sampled.worst <= step && mean * 2 <= step {
            return;
        }
        tracing::warn!(
            mean_ms = mean.as_secs_f32() * 1000.0,
            worst_ms = sampled.worst.as_secs_f32() * 1000.0,
            budget_ms = step.as_secs_f32() * 1000.0,
            "Server tick near or over budget"
        );
    }
}

pub(super) fn note_identity(
    world: &mut asterune_game_core::world::World,
    server_id: &str,
    bundle: Option<&GameBundle>,
) {
    world.set_server_id(server_id);
    if let Some(bundle) = bundle {
        world.set_game_identity(asterune_game_core::session::GameIdentity {
            game_id: asterune_game_core::game::derive_place_id(&bundle.manifest.project_id, ""),
            place_version: 1,
            ..Default::default()
        });
    }
}

pub(crate) fn no_game(
    _: &mut asterune_game_core::native::App,
) -> asterune_game_core::native::Result {
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn publication_rate_matches_requested_hz() {
        for rate in 1..=60 {
            let ticks: Vec<_> = (1..=60)
                .filter(|&tick| publication_due(tick, rate))
                .collect();
            assert_eq!(ticks.len(), usize::from(rate));
            assert_eq!(ticks.last(), Some(&60));
        }
        let ticks: Vec<_> = (1..=10).filter(|&tick| publication_due(tick, 24)).collect();
        assert_eq!(ticks, [3, 5, 8, 10]);
    }
}
