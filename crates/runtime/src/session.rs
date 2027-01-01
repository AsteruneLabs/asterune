use crate::instance::InstanceId;

pub use asterune_game_protocol::http::{
    HttpEvent, HttpEventKind, HttpOp, HttpRequestMessage, HttpResponse, SocketMessage,
    WebSocketOpenMessage,
};

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct GameIdentity {
    pub game_id: i64,
    pub place_version: i32,
    pub private_server_id: String,
    pub private_server_owner_id: i64,
}

#[derive(Clone, Debug)]
pub struct RemoteScriptMessage {
    pub instance_id: InstanceId,
    pub player_id: Option<i64>,
    pub to_server: bool,
    pub function: bool,
    pub call_id: u64,
    pub arguments: Vec<asterune_game_protocol::RemoteValue>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PlaceDescriptor {
    pub key: String,
    pub place_id: i64,
    pub name: String,
    pub summary: String,
    pub tags: Vec<String>,
    pub meta: serde_json::Value,
}

impl PlaceDescriptor {
    pub fn lone(name: &str, place_id: i64) -> Self {
        Self {
            key: String::new(),
            place_id,
            name: name.to_owned(),
            summary: String::new(),
            tags: Vec::new(),
            meta: serde_json::Value::Object(serde_json::Map::new()),
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PlaceRequestMessage {
    pub players: Vec<i64>,
    pub place_id: i64,
    pub place_key: String,
    pub spawn: Option<String>,
    pub session: Option<String>,
    pub data_json: Option<String>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct SessionInfo {
    pub code: Option<String>,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct ChatMessage {
    pub origin_id: InstanceId,
    pub message: String,
    pub color: u8,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum CoreActionRequest {
    LeaveGame,
    Rejoin,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub enum SessionSwitch {
    Join { address: String },
    Host { port: u16 },
}

#[derive(Clone, Debug, PartialEq)]
pub struct CoreSettingRequest {
    pub name: String,
    pub value: CoreSettingValue,
}

#[derive(Clone, Debug, PartialEq)]
pub enum CoreSettingValue {
    Bool(bool),
    Number(f64),
    Text(String),
}

#[derive(Clone, Debug, PartialEq)]
pub struct DataStoreRequestMessage {
    pub call_id: u64,
    pub place_id: i64,
    pub store_name: String,
    pub scope: String,
    pub key: String,
    pub kind: DataStoreRequestKind,
}

#[derive(Clone, Debug, PartialEq)]
pub enum DataStoreRequestKind {
    Get,
    Set {
        value: serde_json::Value,
    },
    CompareAndSwap {
        expected_version: u64,
        value: serde_json::Value,
    },
    Increment {
        delta: i64,
    },
    Delete,
}

#[derive(Clone, Debug, PartialEq)]
pub enum DataStoreResponse {
    Value {
        value: serde_json::Value,
        version: u64,
    },
    Conflict {
        value: serde_json::Value,
        version: u64,
    },
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct ContentRequestMessage {
    pub request_id: u64,
    pub content_id: String,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct ContentResponse {
    pub bytes: Vec<u8>,
    pub content_type: Option<String>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct StatsReportMessage {
    pub category: String,
    pub data: serde_json::Value,
}

pub fn peer_ip(address: &str) -> Option<std::net::IpAddr> {
    address
        .parse::<std::net::SocketAddr>()
        .map(|socket| socket.ip())
        .or_else(|_| address.parse())
        .ok()
        .map(|ip| ip.to_canonical())
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct NetworkConnectionStats {
    pub peer: String,
    pub player_id: Option<i64>,
    pub bytes_sent: u64,
    pub bytes_received: u64,
    pub ping_ms: f32,
    pub packet_loss_percent: f32,
    pub jitter_ms: f32,
    pub retransmission_percent: f32,
}

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub enum NetworkMode {
    #[default]
    Offline,
    Client,
    ListenServer,
    DedicatedServer,
}

impl NetworkMode {
    pub const fn key(self) -> &'static str {
        match self {
            Self::Offline => "Offline",
            Self::Client => "Client",
            Self::ListenServer => "ListenServer",
            Self::DedicatedServer => "DedicatedServer",
        }
    }
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct NetworkRuntimeStats {
    pub port: u16,
    pub connections: Vec<NetworkConnectionStats>,
    pub mode: NetworkMode,
    pub transport: String,
    pub server_time: f64,
    pub connected: bool,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, serde::Serialize, serde::Deserialize)]
pub enum JoinStage {
    Connect,
    Join,
    Stream,
}

impl JoinStage {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Connect => "connect",
            Self::Join => "join",
            Self::Stream => "stream",
        }
    }
}

#[derive(Clone, Debug, Default, PartialEq)]
pub enum SessionStatus {
    Loading {
        stage: JoinStage,
        progress: Option<f32>,
    },
    #[default]
    Playing,
    Failed {
        reason: String,
        entered: bool,
        retry: bool,
    },
}

impl SessionStatus {
    pub fn to_json(&self) -> String {
        match self {
            Self::Loading { stage, progress } => serde_json::json!({
                "phase": "loading",
                "stage": stage.as_str(),
                "progress": progress,
            }),
            Self::Playing => serde_json::json!({ "phase": "playing" }),
            Self::Failed {
                reason,
                entered,
                retry,
            } => serde_json::json!({
                "phase": "failed",
                "reason": reason.chars().take(500).collect::<String>(),
                "entered": entered,
                "retry": retry,
            }),
        }
        .to_string()
    }
}

pub fn notice_text(text: &str) -> Option<String> {
    let text: String = text
        .trim()
        .chars()
        .filter(|character| !character.is_control() || *character == '\n')
        .take(500)
        .collect();
    (!text.is_empty()).then_some(text)
}
