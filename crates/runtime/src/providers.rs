pub mod files;
pub mod local_storage;
pub mod native;
pub mod platform;
pub mod simulation;
pub mod sockets;
pub mod system;

use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::{Arc, Mutex};

pub use files::{FileProvider, LocalFiles, MemoryFiles, NoFiles};
pub use local_storage::LocalStorage;
pub use native::NativeModules;
pub use simulation::MemoryStorage;
pub use system::{HeadlessSystem, ScriptedSystem, SystemProvider};

use crate::assets;
use crate::assets::AssetPath;
use crate::session::{
    ContentResponse, DataStoreRequestMessage, DataStoreResponse, HttpEvent, HttpEventKind, HttpOp,
    HttpRequestMessage, HttpResponse, SocketMessage, WebSocketOpenMessage,
};

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ServiceError {
    Unavailable(&'static str),
    Failed(String),
}

pub const UNAVAILABLE_PREFIX: &str = "CapabilityUnavailable";

impl std::fmt::Display for ServiceError {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Unavailable(service) => write!(
                formatter,
                "{UNAVAILABLE_PREFIX}: {service} is not available (no provider registered)"
            ),
            Self::Failed(message) => formatter.write_str(message),
        }
    }
}

impl std::error::Error for ServiceError {}

impl ServiceError {
    pub fn failed(message: impl Into<String>) -> Self {
        Self::Failed(message.into())
    }
}

pub type Answer<T> = std::result::Result<T, ServiceError>;

pub trait StorageProvider: Send {
    fn request(&mut self, request: &DataStoreRequestMessage) -> Answer<DataStoreResponse>;
}

pub use asterune_game_protocol::http::HttpProvider;

pub trait ContentProvider: Send {
    fn load(&mut self, content_id: &str) -> Answer<ContentResponse>;
}

pub trait Clock: Send + Sync {
    fn unix_time(&self) -> f64;
}

pub trait Entropy: Send + Sync {
    fn seed(&self) -> u64;
}

pub trait SessionDirectory: Send {
    fn announce(
        &mut self,
        info: crate::live_settings::SessionInfo,
    ) -> Option<crate::live_settings::SessionChannel>;

    fn sessions(&self) -> Vec<crate::live_settings::SessionInfo>;
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Side {
    Authority,
    Client,
}

pub struct Providers {
    pub storage: Option<Box<dyn StorageProvider>>,
    pub http: Option<Box<dyn HttpProvider>>,
    pub content: Box<dyn ContentProvider>,
    pub clock: Arc<dyn Clock>,
    pub entropy: Arc<dyn Entropy>,
    pub sessions: Option<Box<dyn SessionDirectory>>,
    pub files: Arc<dyn FileProvider>,
    pub system: Arc<dyn SystemProvider>,
    pub natives: Arc<NativeModules>,
    pub sockets: Arc<dyn sockets::SocketProvider>,
    pub platform: Arc<dyn platform::PlatformProvider>,
}

impl std::fmt::Debug for Providers {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("Providers")
            .field("storage", &self.storage.is_some())
            .field("http", &self.http.is_some())
            .field("sessions", &self.sessions.is_some())
            .finish_non_exhaustive()
    }
}

impl Default for Providers {
    fn default() -> Self {
        Self::none()
    }
}

impl Providers {
    pub fn none() -> Self {
        Self {
            storage: None,
            http: None,
            content: Box::new(ProjectContent),
            clock: Arc::new(SystemClock),
            entropy: Arc::new(OsEntropy),
            sessions: None,
            files: Arc::new(NoFiles),
            system: Arc::new(HeadlessSystem),
            natives: Default::default(),
            sockets: Arc::new(sockets::NoSockets),
            platform: Arc::new(platform::NoPlatform),
        }
    }

    pub fn local(storage_root: PathBuf) -> Self {
        Self::none()
            .with_storage(LocalStorage::new(storage_root))
            .with_sessions(LocalSessions)
    }

    pub fn doubles() -> Self {
        Self {
            storage: Some(Box::new(MemoryStorage::default())),
            http: Some(Box::new(ScriptedHttp::new())),
            content: Box::new(MemoryContent::default()),
            clock: Arc::new(FixedClock::at(1_700_000_000.0)),
            entropy: Arc::new(FixedEntropy::new(0x5EED)),
            sessions: None,
            files: Arc::new(MemoryFiles::default()),
            system: Arc::new(ScriptedSystem::default()),
            natives: Default::default(),
            sockets: Arc::new(sockets::NoSockets),
            platform: Arc::new(platform::NoPlatform),
        }
    }

    pub fn in_memory() -> Self {
        Self::none().with_storage(MemoryStorage::default())
    }

    pub fn with_storage(mut self, storage: impl StorageProvider + 'static) -> Self {
        self.storage = Some(Box::new(storage));
        self
    }

    pub fn with_http(mut self, http: impl HttpProvider + 'static) -> Self {
        self.http = Some(Box::new(http));
        self
    }

    pub fn with_content(mut self, content: impl ContentProvider + 'static) -> Self {
        self.content = Box::new(content);
        self
    }

    pub fn with_clock(mut self, clock: impl Clock + 'static) -> Self {
        self.clock = Arc::new(clock);
        self
    }

    pub fn with_entropy(mut self, entropy: impl Entropy + 'static) -> Self {
        self.entropy = Arc::new(entropy);
        self
    }

    pub fn with_files(mut self, files: impl FileProvider + 'static) -> Self {
        self.files = Arc::new(files);
        self
    }

    pub fn with_system(mut self, system: impl SystemProvider + 'static) -> Self {
        self.system = Arc::new(system);
        self
    }

    pub fn with_sockets(mut self, sockets: impl sockets::SocketProvider + 'static) -> Self {
        self.sockets = Arc::new(sockets);
        self
    }

    pub fn with_platform(mut self, platform: Arc<dyn platform::PlatformProvider>) -> Self {
        self.platform = platform;
        self
    }

    pub fn with_native_modules(mut self, natives: NativeModules) -> Self {
        self.natives = Arc::new(natives);
        self
    }

    pub fn with_local_files(self, app_dir: &std::path::Path) -> Self {
        self.with_files(LocalFiles::new(app_dir))
    }

    pub fn with_sessions(mut self, sessions: impl SessionDirectory + 'static) -> Self {
        self.sessions = Some(Box::new(sessions));
        self
    }

    pub fn attach(&self, world: &mut crate::world::World) {
        world.use_time_and_entropy(Arc::clone(&self.clock), Arc::clone(&self.entropy));
        world.use_system_providers(Arc::clone(&self.files), Arc::clone(&self.system));
        world.use_native_modules(Arc::clone(&self.natives));
        world.use_sockets(Arc::clone(&self.sockets));
        world.use_platform(Arc::clone(&self.platform));
    }

    pub fn announce(
        &mut self,
        info: crate::live_settings::SessionInfo,
    ) -> Option<crate::live_settings::SessionChannel> {
        self.sessions.as_mut()?.announce(info)
    }

    pub fn settle(&mut self, world: &mut crate::world::World, side: Side) {
        self.settle_storage(world, side);
        self.settle_content(world);
        self.settle_http(world);
        world.collect_system_jobs();
    }

    pub fn settle_storage(&mut self, world: &mut crate::world::World, side: Side) {
        for request in world.drain_data_store_requests() {
            let answer = match (side, &mut self.storage) {
                (Side::Client, _) => {
                    Err("data stores are the server's: ask from the server's code".to_owned())
                }
                (Side::Authority, Some(provider)) => provider
                    .request(&request)
                    .map_err(|error| error.to_string()),
                (Side::Authority, None) => Err(ServiceError::Unavailable("Storage").to_string()),
            };
            world.complete_data_store_request(request.call_id, answer);
        }
    }

    pub fn settle_content(&mut self, world: &mut crate::world::World) {
        for request in world.drain_content_requests() {
            let answer = self.content.load(&request.content_id);
            world.complete_content_request(&request, answer.map_err(|error| error.to_string()));
        }
        for request in world.drain_picture_requests() {
            let failed = request.pictures.iter().filter_map(|picture| {
                let error = self.content.load(picture).err()?;
                Some((picture.clone(), error.to_string()))
            });
            let failed = failed.collect();
            world.complete_picture_request(&request, failed);
        }
    }

    pub fn settle_http(&mut self, world: &mut crate::world::World) {
        let ops = world.drain_http_ops();
        let inspected = crate::log_pipe::log_pipe();
        if let Some(prefix) = inspected {
            for op in &ops {
                http_inspector::op(prefix, op);
            }
        }
        match &mut self.http {
            Some(http) => {
                for op in ops {
                    http.submit(op);
                }
                for event in http.poll() {
                    if let Some(prefix) = inspected {
                        http_inspector::event(prefix, &event);
                    }
                    world.deliver_http(event);
                }
            }
            None => {
                for op in ops {
                    if let Some(event) = refusal(&op, ServiceError::Unavailable("Http").to_string())
                    {
                        world.deliver_http(event);
                    }
                }
            }
        }
    }

    pub fn forget_in_flight(&mut self) {
        if let Some(http) = &mut self.http {
            http.forget();
        }
    }
}

#[derive(Clone, Copy, Debug, Default)]
pub struct SystemClock;

impl Clock for SystemClock {
    fn unix_time(&self) -> f64 {
        asterune_platform::time::SystemTime::now()
            .duration_since(asterune_platform::time::UNIX_EPOCH)
            .map(|since| since.as_secs_f64())
            .unwrap_or(0.0)
    }
}

#[derive(Clone, Debug)]
pub struct FixedClock(Arc<Mutex<f64>>);

impl FixedClock {
    pub fn at(unix_time: f64) -> Self {
        Self(Arc::new(Mutex::new(unix_time)))
    }

    pub fn set(&self, unix_time: f64) {
        *self
            .0
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner()) = unix_time;
    }

    pub fn advance(&self, seconds: f64) {
        *self
            .0
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner()) += seconds;
    }
}

impl Clock for FixedClock {
    fn unix_time(&self) -> f64 {
        *self
            .0
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
    }
}

#[derive(Clone, Copy, Debug, Default)]
pub struct OsEntropy;

impl Entropy for OsEntropy {
    fn seed(&self) -> u64 {
        use std::hash::{BuildHasher, Hasher};
        static COUNT: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
        let mut hasher = std::collections::hash_map::RandomState::new().build_hasher();
        hasher.write_u64(COUNT.fetch_add(1, std::sync::atomic::Ordering::Relaxed));
        hasher.write_u128(
            asterune_platform::time::SystemTime::now()
                .duration_since(asterune_platform::time::UNIX_EPOCH)
                .map(|since| since.as_nanos())
                .unwrap_or_default(),
        );
        hasher.finish() | 1
    }
}

#[derive(Debug)]
pub struct FixedEntropy(std::sync::atomic::AtomicU64);

impl FixedEntropy {
    pub fn new(start: u64) -> Self {
        Self(std::sync::atomic::AtomicU64::new(start))
    }
}

impl Entropy for FixedEntropy {
    fn seed(&self) -> u64 {
        let n = self.0.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        (n.wrapping_mul(0x9E37_79B9_7F4A_7C15) ^ 0xD1B5_4A32_D192_ED03) | 1
    }
}

#[derive(Clone, Copy, Debug, Default)]
pub struct ProjectContent;

impl ContentProvider for ProjectContent {
    fn load(&mut self, content_id: &str) -> Answer<ContentResponse> {
        read_project_asset(content_id)
    }
}

#[derive(Clone, Debug, Default)]
pub struct MemoryContent(HashMap<String, ContentResponse>);

impl MemoryContent {
    pub fn with(mut self, content_id: impl Into<String>, bytes: impl Into<Vec<u8>>) -> Self {
        self.0.insert(
            content_id.into(),
            ContentResponse {
                bytes: bytes.into(),
                content_type: None,
            },
        );
        self
    }
}

impl ContentProvider for MemoryContent {
    fn load(&mut self, content_id: &str) -> Answer<ContentResponse> {
        self.0
            .get(content_id)
            .cloned()
            .ok_or_else(|| ServiceError::failed(format!("{content_id}: no such content")))
    }
}

pub fn refusal(op: &HttpOp, why: String) -> Option<HttpEvent> {
    let kind = match op {
        HttpOp::Request(request) if request.stream => HttpEventKind::Head(Err(why)),
        HttpOp::Request(_) => HttpEventKind::Answered(Err(why)),
        HttpOp::Connect(_) => HttpEventKind::Closed {
            code: 1006,
            reason: why,
        },
        _ => return None,
    };
    Some(HttpEvent::new(op.call_id(), kind))
}

#[derive(Clone, Debug)]
enum Scripted {
    Answer(HttpResponse, Vec<String>),
    Fail(String),
}

#[derive(Clone, Debug, Default)]
pub struct ScriptedHttp {
    answers: Arc<Mutex<HashMap<String, Scripted>>>,
    sockets: Arc<Mutex<HashMap<String, Vec<String>>>>,
    asked: Arc<Mutex<Vec<HttpOp>>>,
    open: HashMap<u64, String>,
    ready: Vec<HttpEvent>,
}

fn locked<T>(mutex: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    mutex
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
}

impl ScriptedHttp {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn answer(self, url: impl Into<String>, status: u16, body: impl Into<String>) -> Self {
        let body = body.into();
        self.respond(
            url,
            HttpResponse {
                status_code: status,
                body: body.clone(),
                ..HttpResponse::default()
            },
            vec![body],
        )
    }

    pub fn respond(
        self,
        url: impl Into<String>,
        response: HttpResponse,
        chunks: Vec<String>,
    ) -> Self {
        locked(&self.answers).insert(url.into(), Scripted::Answer(response, chunks));
        self
    }

    pub fn events(self, url: impl Into<String>, events: &[(&str, &str)]) -> Self {
        let chunks = events
            .iter()
            .map(|(name, data)| format!("event: {name}\ndata: {data}\n\n"))
            .collect();
        self.respond(
            url,
            HttpResponse {
                status_code: 200,
                status_message: "OK".into(),
                headers: vec![("content-type".into(), "text/event-stream".into())],
                body: String::new(),
            },
            chunks,
        )
    }

    pub fn fail(self, url: impl Into<String>, error: impl Into<String>) -> Self {
        locked(&self.answers).insert(url.into(), Scripted::Fail(error.into()));
        self
    }

    pub fn socket(self, url: impl Into<String>, greeting: &[&str]) -> Self {
        locked(&self.sockets).insert(
            url.into(),
            greeting.iter().map(|text| (*text).to_owned()).collect(),
        );
        self
    }

    pub fn requests(&self) -> Vec<HttpRequestMessage> {
        locked(&self.asked)
            .iter()
            .filter_map(|op| match op {
                HttpOp::Request(request) => Some(request.clone()),
                _ => None,
            })
            .collect()
    }

    pub fn ops(&self) -> Vec<HttpOp> {
        locked(&self.asked).clone()
    }

    pub fn sent(&self) -> Vec<SocketMessage> {
        locked(&self.asked)
            .iter()
            .filter_map(|op| match op {
                HttpOp::Send { message, .. } => Some(message.clone()),
                _ => None,
            })
            .collect()
    }

    fn request(&mut self, request: &HttpRequestMessage) {
        let call = request.call_id;
        let scripted = locked(&self.answers).get(&request.url).cloned();
        let (response, chunks) = match scripted {
            Some(Scripted::Answer(response, chunks)) => (response, chunks),
            Some(Scripted::Fail(why)) => {
                self.ready
                    .extend(refusal(&HttpOp::Request(request.clone()), why));
                return;
            }
            None => (
                HttpResponse {
                    status_code: 404,
                    status_message: "Not Found".into(),
                    ..HttpResponse::default()
                },
                Vec::new(),
            ),
        };
        if request.stream {
            self.ready.push(HttpEvent::new(
                call,
                HttpEventKind::Head(Ok(HttpResponse {
                    body: String::new(),
                    ..response
                })),
            ));
            for chunk in chunks {
                self.ready
                    .push(HttpEvent::new(call, HttpEventKind::Chunk(chunk)));
            }
            self.ready
                .push(HttpEvent::new(call, HttpEventKind::Ended(Ok(()))));
        } else {
            let body = if chunks.is_empty() {
                response.body.clone()
            } else {
                chunks.concat()
            };
            self.ready.push(HttpEvent::new(
                call,
                HttpEventKind::Answered(Ok(HttpResponse { body, ..response })),
            ));
        }
    }

    fn connect(&mut self, open: &WebSocketOpenMessage) {
        let greeting = locked(&self.sockets).get(&open.url).cloned();
        let Some(greeting) = greeting else {
            self.ready.extend(refusal(
                &HttpOp::Connect(open.clone()),
                format!("no WebSocket answers at {}", open.url),
            ));
            return;
        };
        self.open.insert(open.call_id, open.url.clone());
        self.ready.push(HttpEvent::new(
            open.call_id,
            HttpEventKind::Opened {
                protocol: open.protocols.first().cloned(),
            },
        ));
        for text in greeting {
            self.ready.push(HttpEvent::new(
                open.call_id,
                HttpEventKind::Message(SocketMessage::Text(text)),
            ));
        }
    }
}

impl HttpProvider for ScriptedHttp {
    fn submit(&mut self, op: HttpOp) {
        locked(&self.asked).push(op.clone());
        match &op {
            HttpOp::Request(request) => self.request(request),
            HttpOp::Connect(open) => self.connect(open),
            HttpOp::Send { call_id, message } if self.open.contains_key(call_id) => {
                self.ready.push(HttpEvent::new(
                    *call_id,
                    HttpEventKind::Message(message.clone()),
                ));
            }
            HttpOp::Close {
                call_id,
                code,
                reason,
            } if self.open.remove(call_id).is_some() => {
                self.ready.push(HttpEvent::new(
                    *call_id,
                    HttpEventKind::Closed {
                        code: *code,
                        reason: reason.clone(),
                    },
                ));
            }
            HttpOp::Cancel { call_id } => {
                self.open.remove(call_id);
                self.ready.retain(|event| event.call_id != *call_id);
            }
            _ => {}
        }
    }

    fn poll(&mut self) -> Vec<HttpEvent> {
        std::mem::take(&mut self.ready)
    }

    fn forget(&mut self) {
        self.ready.clear();
        self.open.clear();
    }
}

pub mod http_inspector {
    use crate::session::{HttpEvent, HttpEventKind, HttpOp, HttpResponse, SocketMessage};
    use serde_json::{Value, json};

    pub const PREVIEW_BYTES: usize = 64 * 1024;

    fn now_ms() -> f64 {
        asterune_platform::time::SystemTime::now()
            .duration_since(asterune_platform::time::UNIX_EPOCH)
            .map(|since| since.as_secs_f64() * 1000.0)
            .unwrap_or(0.0)
    }

    fn preview(text: &str) -> &str {
        if text.len() <= PREVIEW_BYTES {
            return text;
        }
        let mut end = PREVIEW_BYTES;
        while !text.is_char_boundary(end) {
            end -= 1;
        }
        &text[..end]
    }

    fn headers(headers: &[(String, String)]) -> Value {
        headers
            .iter()
            .map(|(name, value)| json!([name, value]))
            .collect()
    }

    fn message(message: &SocketMessage) -> (bool, String, usize) {
        (
            matches!(message, SocketMessage::Binary(_)),
            preview(&message.text()).to_owned(),
            message.len(),
        )
    }

    fn response(record: &mut serde_json::Map<String, Value>, response: &HttpResponse) {
        record.insert("status".into(), json!(response.status_code));
        record.insert("statusMessage".into(), json!(response.status_message));
        record.insert("headers".into(), headers(&response.headers));
    }

    pub fn op_record(op: &HttpOp) -> Value {
        let mut record = match op {
            HttpOp::Request(request) => json!({
                "op": if request.stream { "stream" } else { "request" },
                "method": request.method,
                "url": request.url,
                "headers": headers(&request.headers),
                "body": request.body.as_deref().map(preview),
                "size": request.body.as_ref().map_or(0, String::len),
                "timeout": request.timeout,
                "retries": request.retries,
            }),
            HttpOp::Connect(open) => json!({
                "op": "connect",
                "method": "GET",
                "url": open.url,
                "headers": headers(&open.headers),
                "protocols": open.protocols,
            }),
            HttpOp::Send { message: sent, .. } => {
                let (binary, data, size) = message(sent);
                json!({ "op": "send", "binary": binary, "data": data, "size": size })
            }
            HttpOp::Close { code, reason, .. } => {
                json!({ "op": "close", "code": code, "reason": reason })
            }
            HttpOp::Cancel { .. } => json!({ "op": "cancel" }),
        };
        if let Some(object) = record.as_object_mut() {
            object.insert("id".into(), json!(op.call_id()));
            object.insert("t".into(), json!(now_ms()));
        }
        record
    }

    pub fn event_record(event: &HttpEvent) -> Value {
        let mut record = serde_json::Map::new();
        let name = match &event.kind {
            HttpEventKind::Answered(Ok(answer)) => {
                response(&mut record, answer);
                record.insert("body".into(), json!(preview(&answer.body)));
                record.insert("size".into(), json!(answer.body.len()));
                "answered"
            }
            HttpEventKind::Head(Ok(head)) => {
                response(&mut record, head);
                "head"
            }
            HttpEventKind::Answered(Err(why)) | HttpEventKind::Head(Err(why)) => {
                record.insert("error".into(), json!(why));
                "failed"
            }
            HttpEventKind::Chunk(text) => {
                record.insert("data".into(), json!(preview(text)));
                record.insert("size".into(), json!(text.len()));
                "chunk"
            }
            HttpEventKind::Ended(result) => {
                if let Err(why) = result {
                    record.insert("error".into(), json!(why));
                }
                "ended"
            }
            HttpEventKind::Opened { protocol } => {
                record.insert("protocol".into(), json!(protocol));
                "opened"
            }
            HttpEventKind::Message(received) => {
                let (binary, data, size) = message(received);
                record.insert("binary".into(), json!(binary));
                record.insert("data".into(), json!(data));
                record.insert("size".into(), json!(size));
                "message"
            }
            HttpEventKind::Closed { code, reason } => {
                record.insert("code".into(), json!(code));
                record.insert("reason".into(), json!(reason));
                "closed"
            }
        };
        record.insert("event".into(), json!(name));
        record.insert("id".into(), json!(event.call_id));
        record.insert("t".into(), json!(now_ms()));
        Value::Object(record)
    }

    pub(super) fn op(prefix: &str, op: &HttpOp) {
        asterune_log::pipe_line(prefix, json!({ "http": op_record(op) }));
    }

    pub(super) fn event(prefix: &str, event: &HttpEvent) {
        asterune_log::pipe_line(prefix, json!({ "http": event_record(event) }));
    }
}

#[derive(Clone, Copy, Debug, Default)]
pub struct LocalSessions;

impl SessionDirectory for LocalSessions {
    fn announce(
        &mut self,
        info: crate::live_settings::SessionInfo,
    ) -> Option<crate::live_settings::SessionChannel> {
        crate::live_settings::SessionChannel::open(info)
    }

    fn sessions(&self) -> Vec<crate::live_settings::SessionInfo> {
        crate::live_settings::sessions()
    }
}

pub(crate) fn read_project_asset(content_id: &str) -> Answer<ContentResponse> {
    let path = AssetPath::parse(content_id)
        .map_err(|error| ServiceError::failed(format!("{content_id}: {error}")))?;
    let located = match assets::locate(&path) {
        Err(assets::AssetError::NoProject) => {
            return Err(ServiceError::Unavailable("Assets:Preload"));
        }
        result => result.map_err(|error| ServiceError::failed(format!("{content_id}: {error}")))?,
    };
    let bytes = located
        .read(path.kind().max_bytes())
        .map_err(|error| ServiceError::failed(format!("{content_id}: {error}")))?;
    Ok(ContentResponse {
        bytes,
        content_type: None,
    })
}
