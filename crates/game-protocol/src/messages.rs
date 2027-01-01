use serde::{Deserialize, Serialize};

use crate::{
    BodyImpulse, BodyMotion, BreakNotice, CameraImpulse, InstanceId, PlaceDescriptorSnapshot,
    PlayerId, PlayerSnapshot, RemoteEndpointSnapshot, RemoteInvocation, RemoteValue, ReplicaUpdate,
    SceneSnapshot, SchemaManifest,
};

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub enum ClientMessage {
    Inputs {
        delivery: u32,
        object: InstanceId,
        inputs: Vec<crate::TickInput>,
    },
    RemoteEvent(RemoteInvocation),
    RemoteFunction(RemoteInvocation),
    RemoteFunctionResult {
        call_id: u64,
        result: Result<Vec<RemoteValue>, String>,
    },
    OwnedPhysics {
        delivery: u32,
        sequence: u32,
        bodies: Vec<BodyMotion>,
    },
    ClickPart {
        part_id: InstanceId,
    },
    HoverPart {
        part_id: Option<InstanceId>,
    },
    Ping(u64),
    Prompt {
        prompt: InstanceId,
        holding: bool,
    },
    BlobRequest {
        blobs: Vec<BlobId>,
    },
    Animation(Vec<crate::GraphUpdate>),
}

pub type BlobId = (u8, [u8; 16]);

pub const MAX_BLOB_REQUEST: usize = 256;

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub enum InstanceUpdate {
    Create {
        id: InstanceId,
        parent: Option<InstanceId>,
    },
    Change {
        id: InstanceId,
        properties: Vec<String>,
    },
    Parent {
        id: InstanceId,
        parent: Option<InstanceId>,
    },
    Destroy {
        id: InstanceId,
    },
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub enum ServerMessage {
    Schema(SchemaManifest),
    JoinData {
        gravity: f32,
        remotes: Vec<RemoteEndpointSnapshot>,
        players: Vec<PlayerSnapshot>,
    },
    JoinDataPage {
        join_id: u64,
        page_index: u16,
        page_count: u16,
        gravity: Option<f32>,
        remotes: Vec<RemoteEndpointSnapshot>,
        players: Vec<PlayerSnapshot>,
    },
    SceneChanged {
        delivery: u32,
        scene: SceneSnapshot,
    },
    AuthoritativeMotion {
        delivery: u32,
        bodies: Vec<BodyMotion>,
    },
    Impulses {
        delivery: u32,
        impulses: Vec<BodyImpulse>,
    },
    CameraImpulses(Vec<CameraImpulse>),
    Breaks(Vec<BreakNotice>),
    NewRemote(RemoteEndpointSnapshot),
    DeleteInstances(Vec<InstanceId>),
    PlayerJoined(PlayerSnapshot),
    PlayerLeft(PlayerId),
    RemoteEvent(RemoteInvocation),
    RemoteFunction(RemoteInvocation),
    RemoteFunctionResult {
        call_id: u64,
        result: Result<Vec<RemoteValue>, String>,
    },
    Predicted {
        delivery: u32,
        object: InstanceId,
        state: crate::ObjectState,
    },
    Physics {
        delivery: u32,
        server_tick: u64,
        bodies: Vec<BodyMotion>,
    },
    PlayerStateChanged(PlayerSnapshot),
    Error {
        code: String,
        message: String,
    },
    Pong(u64),
    Notice {
        category: String,
        severity: String,
        message: String,
    },
    PlaceContent {
        place_id: i64,
        place_key: String,
        delivery: u32,
        chunk_index: u16,
        chunk_count: u16,
        arrival_data: Option<String>,
        arrival_spawn: Option<String>,
        from_place: Option<String>,
        session: Option<String>,
        places: Vec<PlaceDescriptorSnapshot>,
        content_ids: Vec<InstanceId>,
        bytes: Vec<u8>,
        #[serde(default)]
        blobs: Vec<BlobId>,
        #[serde(default)]
        packages: Option<Vec<String>>,
        #[serde(default)]
        natives_left_out: Vec<String>,
    },
    Components {
        delivery: u32,
        update: ReplicaUpdate,
    },
    Instances {
        delivery: u32,
        updates: Vec<InstanceUpdate>,
        records: Vec<InstanceId>,
        bytes: Vec<u8>,
        #[serde(default)]
        blobs: Vec<BlobId>,
    },
    TerrainTiles {
        delivery: u32,
        tiles: Vec<u8>,
    },
    Water {
        delivery: u32,
        bodies: Vec<(InstanceId, Vec<u8>)>,
    },
    Replicated {
        delivery: u32,
    },
    Piece {
        lane: u8,
        index: u32,
        count: u32,
        bytes: Vec<u8>,
    },
    Entities {
        delivery: u32,
        bytes: Vec<u8>,
    },
    Animation {
        delivery: u32,
        graphs: Vec<crate::GraphUpdate>,
    },
    Simulation {
        delivery: u32,
        settings: crate::SimulationSettings,
    },
    Blob {
        blob: BlobId,
        chunk_index: u32,
        chunk_count: u32,
        bytes: Vec<u8>,
    },
}
