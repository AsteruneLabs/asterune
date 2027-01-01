use asterune_platform::time::{Duration, Instant, SystemTime, UNIX_EPOCH};
use std::collections::{BTreeMap, HashMap, HashSet, VecDeque};
use std::net::{IpAddr, SocketAddr, TcpListener, TcpStream};
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Condvar, Mutex};

use anyhow::{Context, Result, anyhow, bail};
use serde::{Deserialize, Serialize};

use crate::crypto::{self, Exchange, Handshake, Pairing};
use crate::discovery::{Beacon, Beaconer};
use crate::sealed::{self, Reader, Writer};
use crate::wire::{
    self, BEACON_PORT, DeviceInfo, Frame, Message, PROTOCOL, Role, RunFile, RunPlan, Stats, Stream,
};

pub const CODE_LIFETIME: Duration = Duration::from_secs(10 * 60);
const CODE_ATTEMPTS: u32 = 5;
const READ_PATIENCE: Duration = Duration::from_secs(30);
const MAX_CONNECTIONS: usize = 128;
const MAX_CONNECTIONS_PER_ADDRESS: usize = 16;
const PING_EVERY: Duration = Duration::from_secs(4);
const BEACON_EVERY: Duration = Duration::from_secs(2);

#[derive(Clone, Debug)]
pub struct HostConfig {
    pub studio_id: String,
    pub studio_name: String,
    pub project: String,
    pub pairings: PathBuf,
    pub bind: SocketAddr,
    pub beacon: bool,
    pub beacon_port: u16,
}

impl HostConfig {
    pub fn local(studio_id: &str, studio_name: &str, pairings: PathBuf) -> Self {
        Self {
            studio_id: studio_id.to_owned(),
            studio_name: studio_name.to_owned(),
            project: String::new(),
            pairings,
            bind: SocketAddr::from(([127, 0, 0, 1], wire::DEFAULT_PORT)),
            beacon: false,
            beacon_port: BEACON_PORT,
        }
    }
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PairedDevice {
    pub info: DeviceInfo,
    pub key: String,
    pub paired_at: u64,
    #[serde(default)]
    pub last_seen: u64,
}

#[derive(Default, Serialize, Deserialize)]
struct PairingFile {
    #[serde(default)]
    devices: BTreeMap<String, PairedDevice>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "astra", derive(asterune_luau_contract::AstraType))]
#[serde(rename_all = "camelCase")]
pub struct RunView {
    pub run: String,
    pub name: String,
    /// "sending", "receiving", "starting", "running", "ended", "failed".
    pub state: String,
    pub detail: Option<String>,
    pub progress: Option<f32>,
    pub linked: bool,
    pub started_secs_ago: f32,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "astra", derive(asterune_luau_contract::AstraType))]
#[serde(rename_all = "camelCase")]
pub struct DeviceView {
    pub id: String,
    pub info: DeviceInfo,
    pub paired: bool,
    pub connected: bool,
    pub address: Option<String>,
    /// "usb", "emulator" or "wifi".
    pub via: Option<String>,
    pub stats: Stats,
    pub latency_ms: Option<f32>,
    pub connected_secs: Option<f32>,
    pub last_seen: u64,
    pub run: Option<RunView>,
}

#[derive(Clone, Debug, PartialEq, Serialize)]
#[serde(
    tag = "kind",
    rename_all = "camelCase",
    rename_all_fields = "camelCase"
)]
pub enum HostEvent {
    DevicesChanged,
    Paired {
        device: String,
        name: String,
    },
    PairingFailed {
        reason: String,
    },
    Run {
        run: String,
        device: String,
        state: String,
        detail: Option<String>,
    },
    Screenshot {
        run: String,
        id: u64,
        width: u32,
        height: u32,
        png: Vec<u8>,
    },
    Problem {
        message: String,
    },
}

pub trait RunSink: Send {
    fn line(&mut self, stream: Stream, text: &str);
    fn ended(&mut self, reason: Option<String>);
}

#[derive(Clone)]
pub enum Source {
    Bytes(Arc<Vec<u8>>),
    Path(PathBuf),
}

impl Source {
    fn read(&self) -> Result<Arc<Vec<u8>>> {
        match self {
            Source::Bytes(bytes) => Ok(Arc::clone(bytes)),
            Source::Path(path) => asterune_platform::fs::read(path)
                .map(Arc::new)
                .with_context(|| format!("failed to read {}", path.display())),
        }
    }
}

pub struct RunRequest {
    pub name: String,
    pub files: Vec<(String, Source)>,
    pub game: String,
    pub assets: Option<String>,
    pub place: Option<String>,
    pub connect: Option<String>,
    pub env: BTreeMap<String, String>,
    pub orientation: String,
    pub keep_data: bool,
    pub untrusted: bool,
}

#[derive(Clone)]
struct Link {
    writer: Arc<Mutex<Writer>>,
    socket: Arc<TcpStream>,
    outbox: std::sync::mpsc::Sender<Message>,
}

impl Link {
    fn new(writer: Writer) -> Result<Self> {
        let socket = Arc::new(writer.socket()?);
        let writer = Arc::new(Mutex::new(writer));
        let (outbox, queued) = std::sync::mpsc::channel::<Message>();
        let sender = Arc::clone(&writer);
        asterune_platform::thread::Builder::new()
            .name("bridge-outbox".into())
            .spawn(move || {
                for message in queued {
                    let Ok(mut writer) = sender.lock() else {
                        return;
                    };
                    if wire::write_frame(&mut *writer, &message, &[]).is_err() {
                        return;
                    }
                }
            })?;
        Ok(Self {
            writer,
            socket,
            outbox,
        })
    }

    fn send(&self, message: &Message, body: &[u8]) -> Result<()> {
        let mut stream = self
            .writer
            .lock()
            .map_err(|_| anyhow!("a connection lock is poisoned"))?;
        wire::write_frame(&mut *stream, message, body)
    }

    fn close(&self) {
        let _ = self.socket.shutdown(std::net::Shutdown::Both);
    }

    /// Queues frames for the connection's own thread, which sends them in
    /// the order queued: whoever asks (Studio's interface) must not wait
    /// while the connection carries a game's files.
    fn send_soon(&self, messages: Vec<Message>) {
        for message in messages {
            let _ = self.outbox.send(message);
        }
    }
}

struct Session {
    link: Link,
    info: DeviceInfo,
    address: SocketAddr,
    connected_at: Instant,
    stats: Stats,
    latency_ms: Option<f32>,
    epoch: u64,
}

struct RunSlot {
    device: String,
    token: String,
    plan: RunPlan,
    sources: HashMap<String, Source>,
    state: String,
    detail: Option<String>,
    progress: Option<f32>,
    started: Instant,
    link: Option<Link>,
    sink: Option<Box<dyn RunSink>>,
    over: bool,
}

struct PairingCode {
    code: String,
    until: Instant,
    attempts: u32,
}

struct State {
    config: HostConfig,
    paired: PairingFile,
    code: Option<PairingCode>,
    sessions: HashMap<String, Session>,
    runs: HashMap<String, RunSlot>,
    next_epoch: u64,
    next_screenshot: u64,
}

type Events = Arc<(Mutex<VecDeque<HostEvent>>, Condvar)>;

pub struct Host {
    state: Arc<Mutex<State>>,
    events: Events,
    stop: Arc<AtomicBool>,
    address: SocketAddr,
    threads: Mutex<Vec<asterune_platform::thread::JoinHandle<()>>>,
}

fn now_secs() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|elapsed| elapsed.as_secs())
        .unwrap_or_default()
}

fn now_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|elapsed| elapsed.as_millis() as u64)
        .unwrap_or_default()
}

fn push(events: &Events, event: HostEvent) {
    let (queue, arrived) = &**events;
    if let Ok(mut queue) = queue.lock() {
        if event == HostEvent::DevicesChanged && queue.contains(&HostEvent::DevicesChanged) {
            return;
        }
        if queue.len() > 512 {
            queue.pop_front();
        }
        queue.push_back(event);
        arrived.notify_all();
    }
}

pub fn via_of(address: &SocketAddr, info: &DeviceInfo) -> &'static str {
    if address.ip().is_loopback() {
        if info.emulator { "emulator" } else { "usb" }
    } else {
        "wifi"
    }
}

impl State {
    fn save(&self) {
        let path = &self.config.pairings;
        if let Some(parent) = path.parent() {
            let _ = asterune_platform::fs::create_dir_all(parent);
        }
        let bytes = serde_json::to_vec_pretty(&self.paired).expect("plain JSON");
        let _ = asterune_fs::atomic::write_private(path, &bytes);
    }

    fn open_code(&mut self) -> Option<&mut PairingCode> {
        if self
            .code
            .as_ref()
            .is_some_and(|code| Instant::now() >= code.until)
        {
            self.code = None;
        }
        self.code.as_mut()
    }

    fn run_view(&self, device: &str) -> Option<RunView> {
        self.runs
            .iter()
            .filter(|(_, slot)| slot.device == device)
            .max_by_key(|(_, slot)| slot.started)
            .map(|(run, slot)| RunView {
                run: run.clone(),
                name: slot.plan.name.clone(),
                state: slot.state.clone(),
                detail: slot.detail.clone(),
                progress: slot.progress,
                linked: slot.link.is_some(),
                started_secs_ago: slot.started.elapsed().as_secs_f32(),
            })
    }
}

impl Host {
    pub fn start(config: HostConfig) -> Result<Self> {
        let listener = TcpListener::bind(config.bind)
            .with_context(|| format!("could not listen for devices on {}", config.bind))?;
        let address = listener.local_addr()?;
        listener.set_nonblocking(true)?;
        let paired: PairingFile = asterune_platform::fs::read(&config.pairings)
            .ok()
            .and_then(|bytes| serde_json::from_slice(&bytes).ok())
            .unwrap_or_default();
        let beacon = config.beacon;
        let state = Arc::new(Mutex::new(State {
            config,
            paired,
            code: None,
            sessions: HashMap::new(),
            runs: HashMap::new(),
            next_epoch: 0,
            next_screenshot: 0,
        }));
        let events: Events = Arc::default();
        let stop = Arc::new(AtomicBool::new(false));
        let mut threads = Vec::new();
        {
            let (state, events, stop) = (state.clone(), events.clone(), stop.clone());
            threads.push(
                asterune_platform::thread::Builder::new()
                    .name("bridge-listener".into())
                    .spawn(move || accept_loop(listener, state, events, stop))?,
            );
        }
        {
            let (state, stop) = (state.clone(), stop.clone());
            threads.push(
                asterune_platform::thread::Builder::new()
                    .name("bridge-heartbeat".into())
                    .spawn(move || heartbeat(state, stop, beacon, address.port()))?,
            );
        }
        Ok(Self {
            state,
            events,
            stop,
            address,
            threads: Mutex::new(threads),
        })
    }

    pub fn address(&self) -> SocketAddr {
        self.address
    }

    pub fn set_project(&self, project: &str) {
        if let Ok(mut state) = self.state.lock() {
            state.config.project = project.to_owned();
        }
    }

    pub fn open_pairing(&self) -> String {
        let code = crypto::pairing_code();
        if let Ok(mut state) = self.state.lock() {
            state.code = Some(PairingCode {
                code: code.clone(),
                until: Instant::now() + CODE_LIFETIME,
                attempts: 0,
            });
        }
        code
    }

    pub fn pairing(&self) -> Option<(String, Duration)> {
        let mut state = self.state.lock().ok()?;
        let code = state.open_code()?;
        Some((
            code.code.clone(),
            code.until.saturating_duration_since(Instant::now()),
        ))
    }

    pub fn close_pairing(&self) {
        if let Ok(mut state) = self.state.lock() {
            state.code = None;
        }
    }

    pub fn devices(&self) -> Vec<DeviceView> {
        let Ok(state) = self.state.lock() else {
            return Vec::new();
        };
        let mut ids: Vec<&String> = state.paired.devices.keys().collect();
        for id in state.sessions.keys() {
            if !state.paired.devices.contains_key(id) {
                ids.push(id);
            }
        }
        let mut views: Vec<DeviceView> = ids
            .into_iter()
            .map(|id| {
                let paired = state.paired.devices.get(id);
                let session = state.sessions.get(id);
                let info = session
                    .map(|session| session.info.clone())
                    .or_else(|| paired.map(|paired| paired.info.clone()))
                    .unwrap_or_default();
                DeviceView {
                    id: id.clone(),
                    paired: paired.is_some(),
                    connected: session.is_some(),
                    address: session.map(|session| session.address.to_string()),
                    via: session.map(|session| via_of(&session.address, &info).to_owned()),
                    stats: session
                        .map(|session| session.stats.clone())
                        .unwrap_or_default(),
                    latency_ms: session.and_then(|session| session.latency_ms),
                    connected_secs: session
                        .map(|session| session.connected_at.elapsed().as_secs_f32()),
                    last_seen: paired.map(|paired| paired.last_seen).unwrap_or_default(),
                    run: state.run_view(id),
                    info,
                }
            })
            .collect();
        views.sort_by(|a, b| {
            b.connected
                .cmp(&a.connected)
                .then_with(|| a.info.name.to_lowercase().cmp(&b.info.name.to_lowercase()))
        });
        views
    }

    pub fn forget(&self, device: &str) {
        let Ok(mut state) = self.state.lock() else {
            return;
        };
        let session = state.sessions.remove(device);
        if state.paired.devices.remove(device).is_some() {
            state.save();
        }
        drop(state);
        if let Some(session) = session {
            let link = session.link;
            let _ = asterune_platform::thread::Builder::new()
                .name("bridge-forget".into())
                .spawn(move || {
                    let _ = link.send(&Message::Unpair, &[]);
                    link.close();
                });
        }
        push(&self.events, HostEvent::DevicesChanged);
    }

    pub fn run(&self, device: &str, request: RunRequest, sink: Box<dyn RunSink>) -> Result<String> {
        let mut files = Vec::new();
        let mut sources = HashMap::new();
        for (path, source) in &request.files {
            let bytes = source.read()?;
            let sha256 = crypto::sha256_hex(&bytes);
            files.push(RunFile {
                path: path.clone(),
                size: bytes.len() as u64,
                sha256: sha256.clone(),
            });
            sources.insert(sha256, Source::Bytes(bytes));
        }
        if !request.files.iter().any(|(path, _)| *path == request.game) {
            bail!(
                "the run's game file {} is not among its files",
                request.game
            );
        }
        let run = format!("r{}", &crypto::nonce()[..12]);
        let token = crypto::secret();
        let plan = RunPlan {
            run: run.clone(),
            token: token.clone(),
            name: request.name,
            game: request.game,
            assets: request.assets,
            place: request.place,
            connect: request.connect,
            env: request.env,
            files,
            orientation: request.orientation,
            keep_data: request.keep_data,
            untrusted: request.untrusted,
        };
        let mut state = self
            .state
            .lock()
            .map_err(|_| anyhow!("the host is poisoned"))?;
        let session = state
            .sessions
            .get(device)
            .ok_or_else(|| anyhow!("that device is not connected"))?;
        let link = session.link.clone();
        let previous: Vec<String> = state
            .runs
            .iter()
            .filter(|(_, slot)| slot.device == device && !slot.over)
            .map(|(run, _)| run.clone())
            .collect();
        let mut messages = Vec::new();
        for old in previous {
            finish_run(&mut state, &old, Some("replaced by a new run".into()));
            messages.push(Message::Stop { run: old });
        }
        state
            .runs
            .retain(|_, slot| !slot.over || slot.device != device);
        state.runs.insert(
            run.clone(),
            RunSlot {
                device: device.to_owned(),
                token,
                plan: plan.clone(),
                sources,
                state: "sending".into(),
                detail: None,
                progress: Some(0.0),
                started: Instant::now(),
                link: None,
                sink: Some(sink),
                over: false,
            },
        );
        drop(state);
        messages.push(Message::RunOffer { plan });
        link.send_soon(messages);
        push(&self.events, HostEvent::DevicesChanged);
        Ok(run)
    }

    pub fn stop(&self, run: &str) {
        let Ok(state) = self.state.lock() else {
            return;
        };
        let Some(slot) = state.runs.get(run) else {
            return;
        };
        let run_link = slot.link.clone();
        let session = state
            .sessions
            .get(&slot.device)
            .map(|session| session.link.clone());
        drop(state);
        if let Some(link) = run_link {
            let _ = link.send(
                &Message::Stop {
                    run: run.to_owned(),
                },
                &[],
            );
        }
        if let Ok(mut state) = self.state.lock() {
            finish_run(&mut state, run, Some("stopped from Studio".into()));
        }
        if let Some(session) = session {
            session.send_soon(vec![Message::Stop {
                run: run.to_owned(),
            }]);
        }
        push(&self.events, HostEvent::DevicesChanged);
    }

    pub fn control(&self, run: &str, line: &str) -> bool {
        let link = self
            .state
            .lock()
            .ok()
            .and_then(|state| state.runs.get(run).and_then(|slot| slot.link.clone()));
        link.is_some_and(|link| {
            link.send(
                &Message::Control {
                    line: line.to_owned(),
                },
                &[],
            )
            .is_ok()
        })
    }

    pub fn screenshot(&self, run: &str) -> Result<u64> {
        let mut state = self
            .state
            .lock()
            .map_err(|_| anyhow!("the host is poisoned"))?;
        let link = state
            .runs
            .get(run)
            .and_then(|slot| slot.link.clone())
            .ok_or_else(|| anyhow!("that run is not connected yet"))?;
        state.next_screenshot += 1;
        let id = state.next_screenshot;
        drop(state);
        link.send(&Message::Screenshot { id }, &[])?;
        Ok(id)
    }

    pub fn drain_events(&self) -> Vec<HostEvent> {
        let (queue, _) = &*self.events;
        queue
            .lock()
            .map(|mut queue| queue.drain(..).collect())
            .unwrap_or_default()
    }

    pub fn wait_event(&self, patience: Duration) -> bool {
        let (queue, arrived) = &*self.events;
        let Ok(guard) = queue.lock() else {
            return false;
        };
        if !guard.is_empty() {
            return true;
        }
        arrived
            .wait_timeout(guard, patience)
            .map(|(guard, _)| !guard.is_empty())
            .unwrap_or(false)
    }
}

impl Host {
    pub fn shutdown(&self) {
        self.close("Studio stopped listening for devices");
    }

    fn close(&self, reason: &str) {
        self.stop.store(true, Ordering::SeqCst);
        if let Ok(mut state) = self.state.lock() {
            let runs: Vec<String> = state.runs.keys().cloned().collect();
            for run in runs {
                finish_run(&mut state, &run, Some(reason.to_owned()));
            }
            for (_, session) in state.sessions.drain() {
                session.link.close();
            }
        }
        let threads = self
            .threads
            .lock()
            .map(|mut threads| std::mem::take(&mut *threads))
            .unwrap_or_default();
        for thread in threads {
            let _ = thread.join();
        }
    }
}

impl Drop for Host {
    fn drop(&mut self) {
        self.close("Studio closed");
    }
}

fn finish_run(state: &mut State, run: &str, reason: Option<String>) {
    let Some(slot) = state.runs.get_mut(run) else {
        return;
    };
    if slot.over {
        return;
    }
    slot.over = true;
    slot.state = "ended".into();
    slot.detail = reason.clone();
    if let Some(link) = slot.link.take() {
        link.close();
    }
    if let Some(mut sink) = slot.sink.take() {
        sink.ended(reason);
    }
}

#[derive(Clone, Default)]
struct Connections(Arc<Mutex<HashMap<IpAddr, usize>>>);

struct Seat {
    connections: Connections,
    address: IpAddr,
}

impl Connections {
    fn seat(&self, address: IpAddr) -> Option<Seat> {
        let mut open = self.0.lock().unwrap_or_else(|held| held.into_inner());
        if open.values().sum::<usize>() >= MAX_CONNECTIONS {
            return None;
        }
        let from_here = open.entry(address).or_default();
        if *from_here >= MAX_CONNECTIONS_PER_ADDRESS {
            return None;
        }
        *from_here += 1;
        Some(Seat {
            connections: self.clone(),
            address,
        })
    }
}

impl Drop for Seat {
    fn drop(&mut self) {
        let mut open = self
            .connections
            .0
            .lock()
            .unwrap_or_else(|held| held.into_inner());
        if let Some(count) = open.get_mut(&self.address) {
            *count -= 1;
            if *count == 0 {
                open.remove(&self.address);
            }
        }
    }
}

fn accept_loop(
    listener: TcpListener,
    state: Arc<Mutex<State>>,
    events: Events,
    stop: Arc<AtomicBool>,
) {
    let connections = Connections::default();
    while !stop.load(Ordering::SeqCst) {
        match listener.accept() {
            Ok((stream, address)) => {
                let Some(seat) = connections.seat(address.ip()) else {
                    continue;
                };
                let (state, events) = (state.clone(), events.clone());
                let _ = asterune_platform::thread::Builder::new()
                    .name("bridge-connection".into())
                    .spawn(move || {
                        let _seat = seat;
                        if let Err(error) = serve(stream, address, &state, &events) {
                            let message = format!("{error:#}");
                            if !message.contains("closed") {
                                push(
                                    &events,
                                    HostEvent::Problem {
                                        message: format!("device at {address}: {message}"),
                                    },
                                );
                            }
                        }
                    });
            }
            Err(error) if error.kind() == std::io::ErrorKind::WouldBlock => {
                asterune_platform::thread::sleep(Duration::from_millis(50));
            }
            Err(_) => asterune_platform::thread::sleep(Duration::from_millis(200)),
        }
    }
}

fn heartbeat(state: Arc<Mutex<State>>, stop: Arc<AtomicBool>, beacon: bool, port: u16) {
    let beaconer = if beacon { Beaconer::new().ok() } else { None };
    let mut last_ping = Instant::now();
    let mut last_beacon = Instant::now() - BEACON_EVERY;
    while !stop.load(Ordering::SeqCst) {
        asterune_platform::thread::sleep(Duration::from_millis(100));
        if last_ping.elapsed() >= PING_EVERY {
            last_ping = Instant::now();
            let links: Vec<Link> = state
                .lock()
                .map(|state| {
                    state
                        .sessions
                        .values()
                        .map(|session| session.link.clone())
                        .collect()
                })
                .unwrap_or_default();
            for link in links {
                if let Ok(mut stream) = link.writer.try_lock() {
                    let _ = wire::write_frame(&mut *stream, &Message::Ping { at: now_ms() }, &[]);
                }
            }
        }
        if let Some(beaconer) = &beaconer
            && last_beacon.elapsed() >= BEACON_EVERY
        {
            last_beacon = Instant::now();
            let message = state.lock().ok().map(|state| {
                Beacon::new(
                    &state.config.studio_id,
                    &state.config.studio_name,
                    &state.config.project,
                    port,
                )
            });
            if let Some(message) = message {
                let _ = beaconer.send(&message);
            }
        }
    }
}

fn read(stream: &mut TcpStream) -> Result<Frame> {
    wire::read_frame_within(stream, wire::HANDSHAKE_HEADER, wire::HANDSHAKE_BODY)?
        .ok_or_else(|| anyhow!("the device closed the connection"))
}

fn refuse(stream: &mut TcpStream, reason: &str) -> anyhow::Error {
    let _ = wire::write_frame(
        stream,
        &Message::Refused {
            reason: reason.to_owned(),
        },
        &[],
    );
    anyhow!("refused: {reason}")
}

fn serve(
    mut stream: TcpStream,
    address: SocketAddr,
    state: &Arc<Mutex<State>>,
    events: &Events,
) -> Result<()> {
    stream.set_nonblocking(false)?;
    stream.set_nodelay(true)?;
    stream.set_read_timeout(Some(READ_PATIENCE))?;
    wire::read_magic(&mut stream)?;
    wire::write_magic(&mut stream)?;
    let Message::Hello {
        protocol,
        role,
        device,
    } = read(&mut stream)?.message
    else {
        return Err(refuse(&mut stream, "a device says hello first"));
    };
    if protocol != PROTOCOL {
        return Err(refuse(
            &mut stream,
            &format!(
                "this Studio speaks Bridge protocol {PROTOCOL}; update the Bridge app or Studio"
            ),
        ));
    }
    if device.id.trim().is_empty() {
        return Err(refuse(&mut stream, "a device must say who it is"));
    }
    let nonce = crypto::nonce();
    let exchange = Exchange::new();
    let (studio_id, studio_name, project, paired) = {
        let state = state.lock().map_err(|_| anyhow!("poisoned"))?;
        (
            state.config.studio_id.clone(),
            state.config.studio_name.clone(),
            state.config.project.clone(),
            state.paired.devices.contains_key(&device.id),
        )
    };
    wire::write_frame(
        &mut stream,
        &Message::Welcome {
            protocol: PROTOCOL,
            studio_id,
            studio_name,
            project,
            nonce: nonce.clone(),
            key: exchange.public(),
            paired: paired || matches!(role, Role::Run { .. }),
        },
        &[],
    )?;
    match role {
        Role::Bridge => serve_bridge(stream, address, device, nonce, exchange, state, events),
        Role::Run { run } => serve_run(stream, run, device, nonce, exchange, state, events),
    }
}

fn serve_bridge(
    mut stream: TcpStream,
    address: SocketAddr,
    device: DeviceInfo,
    nonce: String,
    exchange: Exchange,
    state: &Arc<Mutex<State>>,
    events: &Events,
) -> Result<()> {
    let mut frame = read(&mut stream)?;
    if let Message::PairStart { spake } = &frame.message {
        let code = {
            let mut state = state.lock().map_err(|_| anyhow!("poisoned"))?;
            let code = state.open_code().map(|open| {
                open.attempts += 1;
                (open.code.clone(), open.attempts >= CODE_ATTEMPTS)
            });
            if let Some((_, last)) = &code
                && *last
            {
                state.code = None;
            }
            code.map(|(code, _)| code)
        };
        let Some(code) = code else {
            push(
                events,
                HostEvent::PairingFailed {
                    reason: format!("{} asked to pair, but no code is open", device.name),
                },
            );
            return Err(refuse(
                &mut stream,
                "Studio is not pairing right now: open Devices and choose Pair a device",
            ));
        };
        let mut pairing = Pairing::studio(&code, &device.id, &nonce);
        pairing.receive(spake)?;
        wire::write_frame(
            &mut stream,
            &Message::PairReply {
                spake: pairing.message().to_owned(),
                confirm: pairing.confirm("studio")?,
            },
            &[],
        )?;
        let confirmed = match read(&mut stream) {
            Ok(Frame {
                message: Message::PairConfirm { confirm },
                ..
            }) => pairing.check("device", &confirm),
            _ => false,
        };
        if !confirmed {
            push(
                events,
                HostEvent::PairingFailed {
                    reason: format!("{} typed a code that is not this one", device.name),
                },
            );
            return Err(refuse(&mut stream, "that is not the code Studio shows"));
        }
        let key = pairing.key()?;
        {
            let mut state = state.lock().map_err(|_| anyhow!("poisoned"))?;
            if state.code.as_ref().is_some_and(|open| open.code == code) {
                state.code = None;
            }
            state.paired.devices.insert(
                device.id.clone(),
                PairedDevice {
                    info: device.clone(),
                    key,
                    paired_at: now_secs(),
                    last_seen: now_secs(),
                },
            );
            state.save();
        }
        push(
            events,
            HostEvent::Paired {
                device: device.id.clone(),
                name: device.name.clone(),
            },
        );
        frame = read(&mut stream)?;
    }
    let Message::Auth {
        device_nonce,
        key: device_key,
        proof,
    } = frame.message
    else {
        return Err(refuse(
            &mut stream,
            "a device proves who it is before anything else",
        ));
    };
    let key = state
        .lock()
        .map_err(|_| anyhow!("poisoned"))?
        .paired
        .devices
        .get(&device.id)
        .map(|paired| paired.key.clone());
    let Some(key) = key else {
        return Err(refuse(
            &mut stream,
            "Studio does not know this device: pair it again",
        ));
    };
    let studio_key = exchange.public();
    let said = Handshake {
        device_id: &device.id,
        studio_nonce: &nonce,
        device_nonce: &device_nonce,
        studio_key: &studio_key,
        device_key: &device_key,
    };
    if !said.check(&key, "device", &proof) {
        return Err(refuse(
            &mut stream,
            "this device's pairing does not match: pair it again",
        ));
    }
    let keys = exchange.agree(&device_key, &key)?;
    let (mut reader, writer) = sealed::studio(stream.try_clone()?, &keys)?;
    let link = Link::new(writer)?;
    let epoch = {
        let mut state = state.lock().map_err(|_| anyhow!("poisoned"))?;
        wire::write_frame(
            &mut stream,
            &Message::Accepted {
                proof: said.prove(&key, "studio"),
            },
            &[],
        )?;
        state.next_epoch += 1;
        let epoch = state.next_epoch;
        if let Some(old) = state.sessions.remove(&device.id) {
            old.link.close();
        }
        state.sessions.insert(
            device.id.clone(),
            Session {
                link: link.clone(),
                info: device.clone(),
                address,
                connected_at: Instant::now(),
                stats: Stats::default(),
                latency_ms: None,
                epoch,
            },
        );
        if let Some(paired) = state.paired.devices.get_mut(&device.id) {
            paired.info = device.clone();
            paired.last_seen = now_secs();
        }
        state.save();
        epoch
    };
    push(events, HostEvent::DevicesChanged);
    let result = bridge_session(&mut reader, &link, &device.id, state, events);
    {
        let mut state = state.lock().map_err(|_| anyhow!("poisoned"))?;
        if state
            .sessions
            .get(&device.id)
            .is_some_and(|session| session.epoch == epoch)
        {
            state.sessions.remove(&device.id);
        }
        if let Some(paired) = state.paired.devices.get_mut(&device.id) {
            paired.last_seen = now_secs();
        }
        let stranded: Vec<String> = state
            .runs
            .iter()
            .filter(|(_, slot)| slot.device == device.id && slot.link.is_none() && !slot.over)
            .filter(|(_, slot)| matches!(slot.state.as_str(), "sending" | "receiving"))
            .map(|(run, _)| run.clone())
            .collect();
        for run in stranded {
            finish_run(&mut state, &run, Some("the device disconnected".into()));
        }
    }
    push(events, HostEvent::DevicesChanged);
    result
}

fn bridge_session(
    reader: &mut Reader,
    link: &Link,
    device: &str,
    state: &Arc<Mutex<State>>,
    events: &Events,
) -> Result<()> {
    loop {
        let frame = match wire::read_frame(reader) {
            Ok(Some(frame)) => frame,
            Ok(None) => return Ok(()),
            Err(error) => return Err(error),
        };
        match frame.message {
            Message::Ping { at } => {
                if let Ok(mut stream) = link.writer.try_lock() {
                    wire::write_frame(&mut *stream, &Message::Pong { at }, &[])?;
                }
            }
            Message::Pong { at } => {
                let latency = now_ms().saturating_sub(at) as f32;
                if let Ok(mut state) = state.lock()
                    && let Some(session) = state.sessions.get_mut(device)
                {
                    session.latency_ms = Some(latency);
                }
            }
            Message::Stats { stats } => {
                if let Ok(mut state) = state.lock()
                    && let Some(session) = state.sessions.get_mut(device)
                {
                    merge_stats(&mut session.stats, stats);
                }
                push(events, HostEvent::DevicesChanged);
            }
            Message::RunNeed { run, missing } if owns_run(state, device, &run) => {
                let (link, state, events) = (link.clone(), Arc::clone(state), Arc::clone(events));
                let _ = asterune_platform::thread::Builder::new()
                    .name("bridge-send".into())
                    .spawn(move || {
                        if let Err(error) = send_run(&link, &state, &run, missing) {
                            push(
                                &events,
                                HostEvent::Problem {
                                    message: format!("sending the game: {error:#}"),
                                },
                            );
                            if let Ok(mut state) = state.lock() {
                                finish_run(&mut state, &run, Some(format!("{error:#}")));
                            }
                            push(&events, HostEvent::DevicesChanged);
                        }
                    });
            }
            Message::RunState {
                run,
                state: progress_state,
                detail,
                progress,
            } if owns_run(state, device, &run) => {
                let mut ended = None;
                if let Ok(mut state) = state.lock()
                    && let Some(slot) = state.runs.get_mut(&run)
                    && !slot.over
                {
                    if progress_state == "ended" || progress_state == "failed" {
                        ended = Some(detail.clone());
                    } else if slot.link.is_none() || progress_state != "starting" {
                        slot.state = progress_state.clone();
                        slot.detail = detail.clone();
                        slot.progress = progress;
                    }
                    if let Some(reason) = ended.clone() {
                        finish_run(&mut state, &run, reason.or(Some(progress_state.clone())));
                    }
                }
                push(
                    events,
                    HostEvent::Run {
                        run,
                        device: device.to_owned(),
                        state: progress_state,
                        detail,
                    },
                );
                push(events, HostEvent::DevicesChanged);
            }
            Message::RunNeed { .. } | Message::RunState { .. } => {}
            other => {
                push(
                    events,
                    HostEvent::Problem {
                        message: format!("a device sent {} out of turn", other.name()),
                    },
                );
            }
        }
    }
}

fn owns_run(state: &Arc<Mutex<State>>, device: &str, run: &str) -> bool {
    state.lock().is_ok_and(|state| {
        state
            .runs
            .get(run)
            .is_some_and(|slot| slot.device == device)
    })
}

fn send_run(link: &Link, state: &Arc<Mutex<State>>, run: &str, missing: Vec<String>) -> Result<()> {
    let wanted: HashSet<String> = missing.into_iter().collect();
    let (sources, plan) = {
        let state = state.lock().map_err(|_| anyhow!("poisoned"))?;
        match state.runs.get(run) {
            Some(slot) if !slot.over => (slot.sources.clone(), slot.plan.clone()),
            _ => return Ok(()),
        }
    };
    let send_while_live = |message: &Message, body: &[u8]| -> Result<bool> {
        let mut stream = link
            .writer
            .lock()
            .map_err(|_| anyhow!("a connection lock is poisoned"))?;
        let live = state
            .lock()
            .is_ok_and(|state| state.runs.get(run).is_some_and(|slot| !slot.over));
        if live {
            wire::write_frame(&mut *stream, message, body)?;
        }
        Ok(live)
    };
    let mut sent = HashSet::new();
    for file in &plan.files {
        if !wanted.contains(&file.sha256) || !sent.insert(&file.sha256) {
            continue;
        }
        let Some(source) = sources.get(&file.sha256) else {
            continue;
        };
        let bytes = source.read()?;
        let blob = Message::Blob {
            sha256: file.sha256.clone(),
        };
        if !send_while_live(&blob, &bytes)? {
            return Ok(());
        }
    }
    send_while_live(
        &Message::RunStart {
            run: run.to_owned(),
        },
        &[],
    )?;
    Ok(())
}

fn merge_stats(into: &mut Stats, stats: Stats) {
    macro_rules! take {
        ($($field:ident),*) => {$(
            if stats.$field.is_some() {
                into.$field = stats.$field;
            }
        )*};
    }
    take!(
        fps, frame_ms, memory_mb, battery, charging, thermal, gpu, resolution
    );
}

fn serve_run(
    mut stream: TcpStream,
    run: String,
    device: DeviceInfo,
    nonce: String,
    exchange: Exchange,
    state: &Arc<Mutex<State>>,
    events: &Events,
) -> Result<()> {
    let Message::Auth {
        device_nonce,
        key: device_key,
        proof,
    } = read(&mut stream)?.message
    else {
        return Err(refuse(&mut stream, "a run proves itself first"));
    };
    let token = {
        let state = state.lock().map_err(|_| anyhow!("poisoned"))?;
        match state.runs.get(&run) {
            Some(slot) if !slot.over && slot.device == device.id && slot.link.is_none() => {
                Some(slot.token.clone())
            }
            _ => None,
        }
    };
    let Some(token) = token else {
        return Err(refuse(&mut stream, "Studio is not waiting for that run"));
    };
    let studio_key = exchange.public();
    let said = Handshake {
        device_id: &device.id,
        studio_nonce: &nonce,
        device_nonce: &device_nonce,
        studio_key: &studio_key,
        device_key: &device_key,
    };
    if !said.check(&token, "device", &proof) {
        return Err(refuse(&mut stream, "that run's token does not match"));
    }
    let keys = exchange.agree(&device_key, &token)?;
    wire::write_frame(
        &mut stream,
        &Message::Accepted {
            proof: said.prove(&token, "studio"),
        },
        &[],
    )?;
    let (mut reader, writer) = sealed::studio(stream, &keys)?;
    let link = Link::new(writer)?;
    {
        let mut state = state.lock().map_err(|_| anyhow!("poisoned"))?;
        if let Some(slot) = state.runs.get_mut(&run) {
            slot.link = Some(link.clone());
            slot.state = "running".into();
            slot.detail = None;
            slot.progress = None;
        }
    }
    push(
        events,
        HostEvent::Run {
            run: run.clone(),
            device: device.id.clone(),
            state: "running".into(),
            detail: None,
        },
    );
    push(events, HostEvent::DevicesChanged);
    reader.set_read_timeout(None)?;
    let mut reason: Option<String> = Some("the game's connection dropped".into());
    loop {
        let frame = match wire::read_frame(&mut reader) {
            Ok(Some(frame)) => frame,
            Ok(None) | Err(_) => break,
        };
        match frame.message {
            Message::Lines { lines } => {
                let mut state = state.lock().map_err(|_| anyhow!("poisoned"))?;
                if let Some(slot) = state.runs.get_mut(&run)
                    && let Some(sink) = slot.sink.as_mut()
                {
                    for line in lines {
                        sink.line(line.stream, &line.text);
                    }
                }
            }
            Message::Stats { stats } => {
                if let Ok(mut state) = state.lock()
                    && let Some(session) = state.sessions.get_mut(&device.id)
                {
                    merge_stats(&mut session.stats, stats);
                }
                push(events, HostEvent::DevicesChanged);
            }
            Message::ScreenshotTaken { id, width, height } => {
                push(
                    events,
                    HostEvent::Screenshot {
                        run: run.clone(),
                        id,
                        width,
                        height,
                        png: frame.body,
                    },
                );
            }
            Message::Ended { reason: said } => {
                reason = said;
                break;
            }
            Message::Ping { at } => {
                let _ = link.send(&Message::Pong { at }, &[]);
            }
            _ => {}
        }
    }
    if let Ok(mut state) = state.lock() {
        finish_run(&mut state, &run, reason.clone());
    }
    push(
        events,
        HostEvent::Run {
            run,
            device: device.id,
            state: "ended".into(),
            detail: reason,
        },
    );
    push(events, HostEvent::DevicesChanged);
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn per_address_limit_releases_closed_connections() {
        let connections = Connections::default();
        let (one, other) = ([10, 0, 0, 1].into(), [10, 0, 0, 2].into());
        let mut seats: Vec<Seat> = (0..MAX_CONNECTIONS_PER_ADDRESS)
            .map(|_| connections.seat(one).unwrap())
            .collect();
        assert!(connections.seat(one).is_none());
        assert!(connections.seat(other).is_some(), "another device connects");
        seats.pop();
        assert!(connections.seat(one).is_some(), "an ended one makes room");
    }

    #[test]
    fn connections_are_capped_in_all() {
        let connections = Connections::default();
        let seats: Vec<Seat> = (0..=255_u8)
            .filter_map(|host| connections.seat([10, 0, 0, host].into()))
            .collect();
        assert_eq!(seats.len(), MAX_CONNECTIONS);
    }
}
