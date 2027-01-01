use std::sync::Arc;

use anyhow::{Context, Result};
pub use asterune_game_core::start_physics_workers;
pub use asterune_game_protocol::{
    MotionInterpolation, MotionReplication, PhysicsAuthority, RemoteValue, SimulationSettings,
};
pub use asterune_http::EgressPolicy;
use asterune_net::ServerTransport;

pub use crate::control::{ControlError, PlayerInfo, Reply, ServerControl, ServerInfo};
pub use crate::metrics::ServerMetrics;
pub use crate::plugins::{JoinAttempt, PlayerEntry, PluginContext, ServerPlugin};
use crate::runtime;
pub use crate::runtime::{DevelopmentContent, PlaceSource, RateLimit, RateLimits, TICK_RATE};
pub use crate::session::{
    Admission, JoinPolicy, JoinedPlayer, Pump, Refusal, TokenAuthority, udp_authority,
};

pub use asterune_game_core::native::Install as NativeInstall;

pub const MAX_PLAYERS: usize = 1024;

pub fn load_native_modules(root: &std::path::Path) -> asterune_game_core::providers::NativeModules {
    let list = asterune_env::NATIVES_LIST
        .os()
        .filter(|path| !path.is_empty())
        .map(std::path::PathBuf::from)
        .unwrap_or_else(|| root.join(asterune_game_core::natives::LIST_FILE));
    if !list.is_file() {
        return Default::default();
    }
    let (modules, errors) = load_native_list(&list);
    for error in errors {
        tracing::error!("Native modules: {error}");
    }
    modules
}

pub fn load_native_list(
    list: &std::path::Path,
) -> (asterune_game_core::providers::NativeModules, Vec<String>) {
    use asterune_game_core::natives;
    let libraries = match natives::read_list(list) {
        Ok(libraries) => libraries,
        Err(error) => return (Default::default(), vec![error]),
    };
    let base = list.parent().unwrap_or(std::path::Path::new("."));
    let mine = natives::for_this_platform(&libraries, base);
    if mine.is_empty() && !libraries.is_empty() {
        tracing::warn!("The game's native modules were not built for this platform");
    }
    asterune_game_core::providers::NativeModules::load(&mine)
}

pub struct ServerOptions {
    pub game_name: String,
    pub place: PlaceSource,
    pub max_players: usize,
    pub join: JoinPolicy,
    pub session_id: Option<String>,
    pub http: EgressPolicy,
    pub native: Option<asterune_game_core::native::Install>,
    pub restore: Option<Vec<u8>>,
    pub rejoin_patience: std::time::Duration,
    pub providers: asterune_game_core::providers::Providers,
    pub plugins: Vec<Box<dyn ServerPlugin>>,
    pub rate_limits: RateLimits,
    pub replication_rate: Option<u16>,
    pub simulation: SimulationSettings,
    pub untrusted: bool,
}

pub fn default_providers() -> asterune_game_core::providers::Providers {
    asterune_game_core::providers::Providers::in_memory()
        .with_content(runtime::DevelopmentContent::from_env())
        .with_sessions(asterune_game_core::providers::LocalSessions)
        .with_sockets(asterune_game_core::providers::sockets::LocalSockets)
}

impl Default for ServerOptions {
    fn default() -> Self {
        Self {
            game_name: "Asterune Game".to_owned(),
            place: PlaceSource::default(),
            max_players: 16,
            join: JoinPolicy::Open,
            session_id: None,
            http: EgressPolicy::default(),
            native: None,
            restore: None,
            rejoin_patience: runtime::REJOIN_PATIENCE,
            providers: default_providers(),
            plugins: Vec::new(),
            rate_limits: RateLimits::default(),
            replication_rate: None,
            simulation: SimulationSettings::default(),
            untrusted: false,
        }
    }
}

pub struct Server {
    pump: Pump,
    metrics: Arc<ServerMetrics>,
}

impl Server {
    pub fn start(options: ServerOptions, transport: Box<dyn ServerTransport>) -> Result<Self> {
        let metrics = Arc::new(ServerMetrics::default());
        let pump = Pump::start(options, transport, Arc::clone(&metrics))
            .context("the game runtime failed to start")?;
        Ok(Self { pump, metrics })
    }

    pub fn poll(&mut self) -> bool {
        self.pump.poll()
    }

    pub fn wait(&self, timeout: std::time::Duration) -> bool {
        self.pump.wait(timeout)
    }

    pub fn player_count(&self) -> usize {
        self.pump.player_count()
    }

    pub fn players(&self) -> Vec<PlayerEntry> {
        self.pump.players()
    }

    pub fn control(&self) -> ServerControl {
        self.pump.control().clone()
    }

    pub fn stop_requested(&self) -> bool {
        self.pump.stop_requested()
    }

    pub fn metrics(&self) -> &Arc<ServerMetrics> {
        &self.metrics
    }

    pub fn set_joinable(&mut self, joinable: bool) {
        self.pump.set_joinable(joinable);
    }

    pub fn is_joinable(&self) -> bool {
        self.pump.is_joinable()
    }

    pub fn is_project_joinable(&self) -> bool {
        self.pump.is_project_joinable()
    }

    pub fn snapshot(&mut self, patience: std::time::Duration) -> Result<Vec<u8>> {
        self.pump.snapshot(patience)
    }

    pub fn shutdown(self, patience: std::time::Duration) -> Result<()> {
        self.pump.shutdown(patience)
    }
}

#[cfg(test)]
mod native_list_tests {
    use asterune_game_core::natives::{LIST_FILE, NativeLibrary, platform_key, write_list};

    #[test]
    fn native_library_with_wrong_hash_not_loaded() {
        let folder = tempfile::tempdir().unwrap();
        std::fs::create_dir_all(folder.path().join("natives")).unwrap();
        std::fs::write(
            folder.path().join("natives/noise.so"),
            b"not the library that was built",
        )
        .unwrap();
        let list = folder.path().join(LIST_FILE);
        write_list(
            &list,
            &[NativeLibrary {
                name: "noise".into(),
                platform: platform_key().unwrap().into(),
                file: "natives/noise.so".into(),
                sha256: "0".repeat(64),
            }],
        )
        .unwrap();
        let (modules, errors) = super::load_native_list(&list);
        assert!(modules.is_empty());
        assert!(
            errors.iter().any(|error| error.contains("SHA-256 differs")),
            "{errors:?}"
        );
    }

    #[test]
    fn missing_module_list_skips_native_loading() {
        let folder = tempfile::tempdir().unwrap();
        assert!(super::load_native_modules(folder.path()).is_empty());
    }
}
