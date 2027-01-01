use crate::settings;

pub use asterune_player_meta::{AppIcon, ApplicationMetadata};

#[derive(Debug, Clone)]
pub enum LocalPlayer {
    Account {
        username: String,
        user_id: Option<i64>,
    },
    Standalone {
        keep_profile: bool,
    },
}

impl LocalPlayer {
    pub fn named(username: impl Into<String>) -> Self {
        Self::Account {
            username: username.into(),
            user_id: None,
        }
    }

    pub(crate) fn resolve(&self) -> (String, Option<i64>) {
        match self {
            Self::Account { username, user_id } => (username.clone(), *user_id),
            Self::Standalone {
                keep_profile: false,
            } => (
                settings::profile::DEFAULT_NAME.to_owned(),
                Some(settings::profile::DEFAULT_USER_ID),
            ),
            Self::Standalone { keep_profile: true } => {
                let profile = settings::profile::ensure();
                (profile.display_name, Some(profile.local_id))
            }
        }
    }
}

#[derive(Debug, Clone, Default)]
pub struct GameLaunch {
    pub game_name: String,
    pub place_astx: Option<Vec<u8>>,
    pub game_astg: Option<Vec<u8>>,
    pub start_place: Option<String>,
    pub script_source: Option<String>,
    pub join_payload: asterune_game_protocol::RemoteValue,
    pub packages: Option<Vec<String>>,
}

#[derive(Debug, Clone, Default)]
pub enum ConnectionAuth {
    #[default]
    None,
    Token(JoinToken),
}

#[derive(Debug, Clone, Default)]
pub struct JoinToken {
    pub token: String,
    pub binding: Option<ChannelBinding>,
}

impl JoinToken {
    pub fn opaque(token: impl Into<String>) -> Self {
        Self {
            token: token.into(),
            binding: None,
        }
    }
}

#[derive(Clone)]
pub struct ChannelBinding {
    pub session_id: String,
    pub mac_key: [u8; 32],
}

impl std::fmt::Debug for ChannelBinding {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("ChannelBinding")
            .field("session_id", &self.session_id)
            .field("mac_key", &"<redacted>")
            .finish()
    }
}

#[derive(Debug, Clone, Default)]
pub struct NetworkConfig {
    pub endpoint: Option<String>,
    pub auth: ConnectionAuth,
    pub listen_port: Option<u16>,
}

impl NetworkConfig {
    pub fn offline() -> Self {
        Self::default()
    }

    pub fn open(endpoint: impl Into<String>) -> Self {
        Self {
            endpoint: Some(endpoint.into()),
            auth: ConnectionAuth::None,
            listen_port: None,
        }
    }

    pub fn is_networked(&self) -> bool {
        self.endpoint.is_some()
    }
}

#[derive(Debug, Default)]
pub struct EngineConfig {
    pub launch: GameLaunch,
    pub console: Option<asterune_game_core::ConsoleAccess>,
    pub vr: Option<bool>,
    pub vr_required: bool,
    pub application: Option<ApplicationMetadata>,
    pub player: LocalPlayer,
    pub networking: NetworkConfig,
    pub providers: asterune_game_core::providers::Providers,
    pub native: Option<asterune_game_core::native::Install>,
    pub restore: Option<Vec<u8>>,
    pub snapshot_request: Option<std::path::PathBuf>,
    pub shaders: Vec<crate::shaders::ShaderOverride>,
    pub system: SystemOptions,
}

#[derive(Debug, Clone)]
pub struct SystemOptions {
    pub capabilities: asterune_game_core::capabilities::Capabilities,
    pub shipped: asterune_game_core::capabilities::ShippedScripts,
    pub remember_window: bool,
    pub arguments: Vec<String>,
}

impl Default for SystemOptions {
    fn default() -> Self {
        Self {
            capabilities: Default::default(),
            shipped: Default::default(),
            remember_window: true,
            arguments: Vec::new(),
        }
    }
}

impl Default for LocalPlayer {
    fn default() -> Self {
        Self::Standalone {
            keep_profile: false,
        }
    }
}
