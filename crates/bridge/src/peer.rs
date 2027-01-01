use asterune_platform::time::{Duration, Instant, SystemTime, UNIX_EPOCH};
use std::collections::{BTreeMap, HashSet, VecDeque};
use std::net::{TcpStream, ToSocketAddrs};
use std::path::{Path, PathBuf};
use std::sync::mpsc::{self, Receiver, RecvTimeoutError, Sender};
use std::sync::{Arc, Condvar, Mutex};

use anyhow::{Context, Result, anyhow, bail};
use serde::{Deserialize, Serialize};

use crate::crypto::{self, Exchange, Handshake, Pairing};
use crate::discovery::{self, Found};
use crate::launch::{Launch, StudioLink};
use crate::sealed::{self, Reader, Writer};
use crate::wire::{self, DeviceInfo, Frame, Message, PROTOCOL, Role, RunPlan, Stats};

const CONNECT_PATIENCE: Duration = Duration::from_secs(3);
const READ_PATIENCE: Duration = Duration::from_secs(20);

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct StudioInfo {
    pub id: String,
    pub name: String,
    pub project: String,
    pub address: String,
    pub via: String,
}

#[derive(Debug)]
pub enum HandshakeError {
    NeedsCode(StudioInfo),
    Refused(String),
    Failed(anyhow::Error),
}

impl std::fmt::Display for HandshakeError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::NeedsCode(studio) => write!(f, "{} asks for a pairing code", studio.name),
            Self::Refused(reason) => write!(f, "Studio refused: {reason}"),
            Self::Failed(error) => write!(f, "{error:#}"),
        }
    }
}

impl From<anyhow::Error> for HandshakeError {
    fn from(error: anyhow::Error) -> Self {
        Self::Failed(error)
    }
}

impl From<std::io::Error> for HandshakeError {
    fn from(error: std::io::Error) -> Self {
        Self::Failed(error.into())
    }
}

pub struct Handshook {
    pub reader: Reader,
    pub writer: Writer,
    pub studio: StudioInfo,
    pub new_key: Option<String>,
}

fn expect(stream: &mut TcpStream) -> Result<Message, HandshakeError> {
    match wire::read_frame_within(stream, wire::HANDSHAKE_HEADER, wire::HANDSHAKE_BODY)? {
        Some(Frame {
            message: Message::Refused { reason },
            ..
        }) => Err(HandshakeError::Refused(reason)),
        Some(frame) => Ok(frame.message),
        None => Err(HandshakeError::Failed(anyhow!(
            "Studio closed the connection"
        ))),
    }
}

pub fn open(address: &str) -> Result<TcpStream> {
    let target = address
        .to_socket_addrs()
        .with_context(|| format!("{address} is not an address"))?
        .next()
        .ok_or_else(|| anyhow!("{address} resolves to nothing"))?;
    let stream = TcpStream::connect_timeout(&target, CONNECT_PATIENCE)
        .with_context(|| format!("nothing answered at {address}"))?;
    stream.set_nodelay(true)?;
    stream.set_read_timeout(Some(READ_PATIENCE))?;
    Ok(stream)
}

pub fn handshake(
    address: &str,
    via: &str,
    role: Role,
    device: &DeviceInfo,
    key_for: &dyn Fn(&str) -> Option<String>,
    code: Option<&str>,
) -> Result<Handshook, HandshakeError> {
    let mut stream = open(address)?;
    wire::write_magic(&mut stream)?;
    wire::read_magic(&mut stream)?;
    wire::write_frame(
        &mut stream,
        &Message::Hello {
            protocol: PROTOCOL,
            role: role.clone(),
            device: device.clone(),
        },
        &[],
    )?;
    let Message::Welcome {
        protocol,
        studio_id,
        studio_name,
        project,
        nonce,
        key: studio_key,
        paired,
    } = expect(&mut stream)?
    else {
        return Err(HandshakeError::Failed(anyhow!(
            "Studio did not welcome this device"
        )));
    };
    if protocol != PROTOCOL {
        return Err(HandshakeError::Failed(anyhow!(
            "Studio speaks Bridge protocol {protocol} and this app {PROTOCOL}: update the older one"
        )));
    }
    let studio = StudioInfo {
        id: studio_id.clone(),
        name: studio_name,
        project,
        address: address.to_owned(),
        via: via.to_owned(),
    };
    let held = key_for(&studio_id);
    let mut new_key = None;
    let key = match (&role, held, paired) {
        (Role::Run { .. }, Some(token), _) => token,
        (Role::Run { .. }, None, _) => {
            return Err(HandshakeError::Failed(anyhow!("a run needs its token")));
        }
        (Role::Bridge, Some(key), true) => key,
        (Role::Bridge, _, _) => {
            let Some(code) = code else {
                return Err(HandshakeError::NeedsCode(studio));
            };
            let mut pairing = Pairing::device(code, &device.id, &nonce);
            wire::write_frame(
                &mut stream,
                &Message::PairStart {
                    spake: pairing.message().to_owned(),
                },
                &[],
            )?;
            let Message::PairReply { spake, confirm } = expect(&mut stream)? else {
                return Err(HandshakeError::Failed(anyhow!(
                    "Studio did not answer the pairing"
                )));
            };
            pairing.receive(&spake)?;
            if !pairing.check("studio", &confirm) {
                return Err(HandshakeError::Refused(
                    "that code is not the one Studio shows".into(),
                ));
            }
            wire::write_frame(
                &mut stream,
                &Message::PairConfirm {
                    confirm: pairing.confirm("device")?,
                },
                &[],
            )?;
            let key = pairing.key()?;
            new_key = Some(key.clone());
            key
        }
    };
    let device_nonce = crypto::nonce();
    let exchange = Exchange::new();
    let device_key = exchange.public();
    let said = Handshake {
        device_id: &device.id,
        studio_nonce: &nonce,
        device_nonce: &device_nonce,
        studio_key: &studio_key,
        device_key: &device_key,
    };
    wire::write_frame(
        &mut stream,
        &Message::Auth {
            device_nonce: device_nonce.clone(),
            key: device_key.clone(),
            proof: said.prove(&key, "device"),
        },
        &[],
    )?;
    let Message::Accepted { proof } = expect(&mut stream)? else {
        return Err(HandshakeError::Failed(anyhow!(
            "Studio did not accept or refuse"
        )));
    };
    if !said.check(&key, "studio", &proof) {
        return Err(HandshakeError::Refused(
            "Studio could not prove it holds this pairing".into(),
        ));
    }
    let (reader, writer) = sealed::device(stream, &exchange.agree(&studio_key, &key)?)?;
    Ok(Handshook {
        reader,
        writer,
        studio,
        new_key,
    })
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct KnownStudio {
    pub id: String,
    pub name: String,
    pub key: String,
    #[serde(default)]
    pub address: String,
    #[serde(default)]
    pub via: String,
    #[serde(default)]
    pub project: String,
    #[serde(default)]
    pub paired_at: u64,
    #[serde(default)]
    pub last_seen: u64,
}

#[derive(Default, Serialize, Deserialize)]
struct Known {
    #[serde(default)]
    studios: BTreeMap<String, KnownStudio>,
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

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(
    tag = "command",
    rename_all = "camelCase",
    rename_all_fields = "camelCase"
)]
pub enum Command {
    Connect {
        address: String,
        #[serde(default)]
        via: Option<String>,
        #[serde(default)]
        code: Option<String>,
    },
    Pair {
        code: String,
    },
    CancelPairing,
    Disconnect,
    Forget {
        studio: String,
    },
    Stats {
        stats: Stats,
    },
    RunEnded {
        run: String,
        #[serde(default)]
        reason: Option<String>,
    },
    AutoConnect {
        on: bool,
    },
    Refresh,
    Shutdown,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(
    tag = "event",
    rename_all = "camelCase",
    rename_all_fields = "camelCase"
)]
pub enum Event {
    Status {
        state: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        studio: Option<StudioInfo>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        message: Option<String>,
    },
    Studios {
        found: Vec<FoundStudio>,
        paired: Vec<KnownStudio>,
    },
    Run {
        run: String,
        name: String,
        state: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        progress: Option<f32>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        detail: Option<String>,
    },
    Launch {
        run: String,
        launch: String,
        orientation: String,
    },
    Stop {
        run: String,
    },
    Error {
        message: String,
    },
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct FoundStudio {
    #[serde(flatten)]
    pub found: Found,
    pub paired: bool,
    pub age_ms: u64,
}

#[derive(Clone, Debug)]
pub struct ClientConfig {
    pub files: PathBuf,
    pub device: DeviceInfo,
    pub discover: bool,
    pub beacon_port: u16,
}

enum Input {
    Command(Command),
    Frame(Frame),
    Closed(String),
    Heard(Found),
}

pub struct Client {
    inputs: Sender<Input>,
    events: Arc<(Mutex<VecDeque<Event>>, Condvar)>,
    thread: Option<asterune_platform::thread::JoinHandle<()>>,
}

impl Client {
    pub fn start(config: ClientConfig) -> Result<Self> {
        asterune_platform::fs::create_dir_all(&config.files)?;
        let (inputs, receiver) = mpsc::channel();
        let events: Arc<(Mutex<VecDeque<Event>>, Condvar)> = Arc::default();
        if config.discover {
            let heard = inputs.clone();
            let port = config.beacon_port;
            asterune_platform::thread::Builder::new()
                .name("bridge-discovery".into())
                .spawn(move || match discovery::Listener::on_port(port) {
                    Ok(listener) => loop {
                        if let Some(found) = listener.hear()
                            && heard.send(Input::Heard(found)).is_err()
                        {
                            return;
                        }
                    },
                    Err(error) => {
                        let _ = heard.send(Input::Closed(format!(
                            "discovery: could not listen for Studio on the network ({error})"
                        )));
                    }
                })?;
        }
        let mut worker = Worker::new(config, inputs.clone(), Arc::clone(&events));
        let thread = asterune_platform::thread::Builder::new()
            .name("bridge-client".into())
            .spawn(move || worker.run(receiver))?;
        Ok(Self {
            inputs,
            events,
            thread: Some(thread),
        })
    }

    pub fn command(&self, command: Command) {
        let _ = self.inputs.send(Input::Command(command));
    }

    pub fn command_json(&self, json: &str) -> Result<()> {
        let command: Command =
            serde_json::from_str(json).with_context(|| format!("not a Bridge command: {json}"))?;
        self.command(command);
        Ok(())
    }

    pub fn next_event(&self, patience: Duration) -> Option<Event> {
        let (queue, arrived) = &*self.events;
        let deadline = Instant::now() + patience;
        let mut events = queue.lock().ok()?;
        loop {
            if let Some(event) = events.pop_front() {
                return Some(event);
            }
            let now = Instant::now();
            if now >= deadline {
                return None;
            }
            events = arrived.wait_timeout(events, deadline - now).ok()?.0;
        }
    }
}

impl Drop for Client {
    fn drop(&mut self) {
        let _ = self.inputs.send(Input::Command(Command::Shutdown));
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
    }
}

struct Incoming {
    plan: RunPlan,
    missing: HashSet<String>,
    total: u64,
    received: u64,
}

struct Worker {
    config: ClientConfig,
    inputs: Sender<Input>,
    events: Arc<(Mutex<VecDeque<Event>>, Condvar)>,
    known: Known,
    found: BTreeMap<String, (Found, Instant)>,
    writer: Option<Writer>,
    studio: Option<StudioInfo>,
    awaiting_code: Option<(String, String)>,
    auto_connect: bool,
    next_attempt: Instant,
    last_ping: Instant,
    incoming: Option<Incoming>,
    running: Option<String>,
    epoch: u64,
    last_status: (String, Option<String>),
    last_run: Option<Event>,
}

impl Worker {
    fn new(
        config: ClientConfig,
        inputs: Sender<Input>,
        events: Arc<(Mutex<VecDeque<Event>>, Condvar)>,
    ) -> Self {
        let known = asterune_platform::fs::read(config.files.join("studios.json"))
            .ok()
            .and_then(|bytes| serde_json::from_slice(&bytes).ok())
            .unwrap_or_default();
        Self {
            config,
            inputs,
            events,
            known,
            found: BTreeMap::new(),
            writer: None,
            studio: None,
            awaiting_code: None,
            auto_connect: true,
            next_attempt: Instant::now(),
            last_ping: Instant::now(),
            incoming: None,
            running: None,
            epoch: 0,
            last_status: ("idle".to_owned(), None),
            last_run: None,
        }
    }

    fn emit(&mut self, event: Event) {
        match &event {
            Event::Status { state, message, .. } => {
                self.last_status = (state.clone(), message.clone());
            }
            Event::Run { .. } => self.last_run = Some(event.clone()),
            _ => {}
        }
        let (queue, arrived) = &*self.events;
        if let Ok(mut events) = queue.lock() {
            if events.len() > 1024 {
                events.pop_front();
            }
            events.push_back(event);
            arrived.notify_all();
        }
    }

    fn status(&mut self, state: &str, message: Option<String>) {
        self.emit(Event::Status {
            state: state.to_owned(),
            studio: self.studio.clone(),
            message,
        });
    }

    fn save_known(&self) {
        let path = self.config.files.join("studios.json");
        let bytes = serde_json::to_vec_pretty(&self.known).expect("plain JSON");
        let _ = asterune_fs::atomic::write(&path, &bytes);
    }

    fn studios(&mut self) {
        let now = Instant::now();
        let event = Event::Studios {
            found: self
                .found
                .values()
                .map(|(found, at)| FoundStudio {
                    paired: found
                        .beacon
                        .as_ref()
                        .is_some_and(|beacon| self.known.studios.contains_key(&beacon.studio_id)),
                    found: found.clone(),
                    age_ms: now.duration_since(*at).as_millis() as u64,
                })
                .collect(),
            paired: self
                .known
                .studios
                .values()
                .map(|studio| KnownStudio {
                    key: String::new(),
                    ..studio.clone()
                })
                .collect(),
        };
        self.emit(event);
    }

    fn run(&mut self, receiver: Receiver<Input>) {
        self.status("idle", None);
        self.studios();
        loop {
            match receiver.recv_timeout(Duration::from_millis(500)) {
                Ok(Input::Command(Command::Shutdown)) => {
                    self.drop_connection(None);
                    return;
                }
                Ok(input) => self.handle(input),
                Err(RecvTimeoutError::Timeout) => {}
                Err(RecvTimeoutError::Disconnected) => return,
            }
            self.tick();
        }
    }

    fn tick(&mut self) {
        let now = Instant::now();
        let stale = self
            .found
            .iter()
            .filter(|(_, (_, at))| now.duration_since(*at) > Duration::from_secs(10))
            .map(|(address, _)| address.clone())
            .collect::<Vec<_>>();
        if !stale.is_empty() {
            for address in stale {
                self.found.remove(&address);
            }
            self.studios();
        }
        if self.writer.is_some() {
            if now.duration_since(self.last_ping) > Duration::from_secs(5) {
                self.last_ping = now;
                self.send(&Message::Ping { at: now_ms() }, &[]);
            }
            return;
        }
        if !self.auto_connect || self.awaiting_code.is_some() || now < self.next_attempt {
            return;
        }
        self.next_attempt = now + Duration::from_secs(3);
        if self.known.studios.is_empty() {
            return;
        }
        let mut candidates: Vec<(String, String)> = Vec::new();
        for (found, _) in self.found.values() {
            if found
                .beacon
                .as_ref()
                .is_some_and(|beacon| self.known.studios.contains_key(&beacon.studio_id))
            {
                candidates.push((found.address.clone(), found.via.clone()));
            }
        }
        for found in discovery::usual_addresses(self.config.device.emulator) {
            candidates.push((found.address, found.via));
        }
        for studio in self.known.studios.values() {
            if !studio.address.is_empty() && studio.via != "usb" && studio.via != "emulator" {
                candidates.push((studio.address.clone(), studio.via.clone()));
            }
        }
        let mut seen = HashSet::new();
        for (address, via) in candidates {
            if !seen.insert(address.clone()) {
                continue;
            }
            if self.try_connect(&address, &via, None, true) {
                return;
            }
        }
    }

    fn handle(&mut self, input: Input) {
        match input {
            Input::Command(command) => self.command(command),
            Input::Frame(frame) => {
                if let Err(error) = self.frame(frame) {
                    self.emit(Event::Error {
                        message: format!("{error:#}"),
                    });
                }
            }
            Input::Closed(reason) => {
                if reason.starts_with("discovery:") {
                    self.emit(Event::Error { message: reason });
                } else if self.writer.is_some() {
                    self.drop_connection(Some(reason));
                }
            }
            Input::Heard(found) => {
                let new = !self.found.contains_key(&found.address);
                self.found
                    .insert(found.address.clone(), (found, Instant::now()));
                if new {
                    self.studios();
                }
            }
        }
    }

    fn command(&mut self, command: Command) {
        match command {
            Command::Connect { address, via, code } => {
                self.drop_connection(None);
                self.try_connect(
                    &address,
                    via.as_deref().unwrap_or("manual"),
                    code.as_deref(),
                    false,
                );
            }
            Command::Pair { code } => {
                if let Some((address, via)) = self.awaiting_code.take() {
                    self.try_connect(&address, &via, Some(&code), false);
                }
            }
            Command::CancelPairing => {
                self.awaiting_code = None;
                self.next_attempt = Instant::now() + Duration::from_secs(10);
                self.status("idle", None);
            }
            Command::Disconnect => {
                self.drop_connection(None);
                self.next_attempt = Instant::now() + Duration::from_secs(3600);
            }
            Command::Forget { studio } => {
                if self.known.studios.remove(&studio).is_some() {
                    self.save_known();
                }
                if self
                    .studio
                    .as_ref()
                    .is_some_and(|current| current.id == studio)
                {
                    self.drop_connection(None);
                }
                self.studios();
            }
            Command::Stats { stats } => {
                self.send(&Message::Stats { stats }, &[]);
            }
            Command::RunEnded { run, reason } => {
                if self.running.as_deref() == Some(run.as_str()) {
                    self.running = None;
                }
                self.send(
                    &Message::RunState {
                        run: run.clone(),
                        state: "ended".into(),
                        detail: reason.clone(),
                        progress: None,
                    },
                    &[],
                );
                self.emit(Event::Run {
                    run,
                    name: String::new(),
                    state: "ended".into(),
                    progress: None,
                    detail: reason,
                });
            }
            Command::AutoConnect { on } => {
                self.auto_connect = on;
                self.next_attempt = Instant::now();
            }
            Command::Refresh => {
                let (state, message) = self.last_status.clone();
                self.status(&state, message);
                self.studios();
                if let Some(run) = self.last_run.clone() {
                    self.emit(run);
                }
            }
            Command::Shutdown => {}
        }
    }

    fn try_connect(&mut self, address: &str, via: &str, code: Option<&str>, quiet: bool) -> bool {
        if !quiet {
            self.studio = None;
            self.status("connecting", Some(address.to_owned()));
        }
        let keys = self.known.studios.clone();
        let result = handshake(
            address,
            via,
            Role::Bridge,
            &self.config.device,
            &|id| keys.get(id).map(|studio| studio.key.clone()),
            code,
        );
        match result {
            Ok(done) => {
                self.awaiting_code = None;
                let studio = done.studio.clone();
                let entry = self.known.studios.entry(studio.id.clone()).or_default();
                entry.id = studio.id.clone();
                entry.name = studio.name.clone();
                entry.project = studio.project.clone();
                entry.address = studio.address.clone();
                entry.via = studio.via.clone();
                entry.last_seen = now_secs();
                if let Some(key) = done.new_key {
                    entry.key = key;
                    entry.paired_at = now_secs();
                }
                self.save_known();
                self.attach(done.reader, done.writer);
                self.studio = Some(studio);
                self.status("connected", None);
                self.studios();
                true
            }
            Err(HandshakeError::NeedsCode(studio)) => {
                if quiet {
                    return false;
                }
                self.awaiting_code = Some((address.to_owned(), via.to_owned()));
                self.studio = Some(studio);
                self.status("needsCode", None);
                false
            }
            Err(error) => {
                if !quiet {
                    if let HandshakeError::Refused(_) = error {
                        self.awaiting_code = code.map(|_| (address.to_owned(), via.to_owned()));
                    }
                    let state = if self.awaiting_code.is_some() {
                        "needsCode"
                    } else {
                        "idle"
                    };
                    self.status(state, Some(error.to_string()));
                }
                false
            }
        }
    }

    fn attach(&mut self, mut reader: Reader, writer: Writer) {
        self.epoch += 1;
        let epoch = self.epoch;
        let inputs = self.inputs.clone();
        let _ = asterune_platform::thread::Builder::new()
            .name("bridge-reader".into())
            .spawn(move || {
                loop {
                    match wire::read_frame(&mut reader) {
                        Ok(Some(frame)) => {
                            if inputs.send(Input::Frame(frame)).is_err() {
                                return;
                            }
                        }
                        Ok(None) => {
                            let _ = inputs.send(Input::Closed(format!(
                                "{epoch}:Studio closed the connection"
                            )));
                            return;
                        }
                        Err(error) => {
                            let _ = inputs.send(Input::Closed(format!("{epoch}:{error:#}")));
                            return;
                        }
                    }
                }
            });
        self.writer = Some(writer);
        self.last_ping = Instant::now();
    }

    fn drop_connection(&mut self, reason: Option<String>) {
        if let Some(reason) = &reason
            && let Some((epoch, _)) = reason.split_once(':')
            && epoch.parse::<u64>().is_ok_and(|epoch| epoch != self.epoch)
        {
            return;
        }
        let Some(writer) = self.writer.take() else {
            return;
        };
        writer.close();
        self.incoming = None;
        let message = reason.map(|reason| {
            reason
                .split_once(':')
                .filter(|(epoch, _)| epoch.parse::<u64>().is_ok())
                .map_or(reason.clone(), |(_, rest)| rest.to_owned())
        });
        self.status("idle", message);
        self.studio = None;
        self.next_attempt = Instant::now() + Duration::from_secs(2);
    }

    fn send(&mut self, message: &Message, body: &[u8]) {
        let Some(writer) = self.writer.as_mut() else {
            return;
        };
        if let Err(error) = wire::write_frame(writer, message, body) {
            self.drop_connection(Some(format!("{}:{error:#}", self.epoch)));
        }
    }

    fn blobs(&self) -> PathBuf {
        self.config.files.join("blobs")
    }

    fn frame(&mut self, frame: Frame) -> Result<()> {
        match frame.message {
            Message::Ping { at } => self.send(&Message::Pong { at }, &[]),
            Message::Pong { .. } => {}
            Message::RunOffer { plan } => self.offer(plan)?,
            Message::Blob { sha256 } => self.blob(&sha256, &frame.body)?,
            Message::RunStart { run } => self.start(&run)?,
            Message::Stop { run } => {
                if self
                    .incoming
                    .as_ref()
                    .is_some_and(|incoming| incoming.plan.run == run)
                {
                    let incoming = self.incoming.take().expect("checked");
                    self.emit(Event::Run {
                        run: run.clone(),
                        name: incoming.plan.name,
                        state: "ended".into(),
                        progress: None,
                        detail: Some("stopped from Studio".into()),
                    });
                }
                self.emit(Event::Stop { run });
            }
            Message::Unpair => {
                if let Some(studio) = self.studio.clone() {
                    self.known.studios.remove(&studio.id);
                    self.save_known();
                    self.drop_connection(Some("Studio forgot this device".into()));
                    self.next_attempt = Instant::now() + Duration::from_secs(3600);
                    self.studios();
                }
            }
            other => {
                self.emit(Event::Error {
                    message: format!("Studio sent {} out of turn", other.name()),
                });
            }
        }
        Ok(())
    }

    fn offer(&mut self, plan: RunPlan) -> Result<()> {
        asterune_platform::fs::create_dir_all(self.blobs())?;
        let mut missing = HashSet::new();
        let mut total = 0;
        for file in &plan.files {
            if !valid_hash(&file.sha256) {
                bail!("a run file has a malformed hash");
            }
            if !asterune_platform::fs::is_file(self.blobs().join(&file.sha256))
                && missing.insert(file.sha256.clone())
            {
                total += file.size;
            }
        }
        self.send(
            &Message::RunNeed {
                run: plan.run.clone(),
                missing: missing.iter().cloned().collect(),
            },
            &[],
        );
        self.emit(Event::Run {
            run: plan.run.clone(),
            name: plan.name.clone(),
            state: "receiving".into(),
            progress: Some(if total == 0 { 1.0 } else { 0.0 }),
            detail: Some(format!("{} to receive", human_bytes(total))),
        });
        self.incoming = Some(Incoming {
            plan,
            missing,
            total,
            received: 0,
        });
        Ok(())
    }

    fn blob(&mut self, sha256: &str, body: &[u8]) -> Result<()> {
        let Some(incoming) = self.incoming.as_mut() else {
            return Ok(());
        };
        if !incoming.missing.remove(sha256) {
            return Ok(());
        }
        if crypto::sha256_hex(body) != sha256 {
            bail!("a file arrived damaged (its hash does not match)");
        }
        let path = self.config.files.join("blobs").join(sha256);
        asterune_fs::atomic::Options::default()
            .sync(false)
            .write(&path, body)?;
        incoming.received += body.len() as u64;
        let (run, name, progress) = (
            incoming.plan.run.clone(),
            incoming.plan.name.clone(),
            if incoming.total == 0 {
                1.0
            } else {
                incoming.received as f32 / incoming.total as f32
            },
        );
        let detail = format!(
            "{} of {}",
            human_bytes(incoming.received),
            human_bytes(incoming.total)
        );
        self.emit(Event::Run {
            run: run.clone(),
            name,
            state: "receiving".into(),
            progress: Some(progress),
            detail: Some(detail.clone()),
        });
        self.send(
            &Message::RunState {
                run,
                state: "receiving".into(),
                detail: Some(detail),
                progress: Some(progress),
            },
            &[],
        );
        Ok(())
    }

    fn start(&mut self, run: &str) -> Result<()> {
        let Some(incoming) = self
            .incoming
            .take()
            .filter(|incoming| incoming.plan.run == run)
        else {
            bail!("Studio started a run it never offered");
        };
        if !incoming.missing.is_empty() {
            bail!("Studio started a run before sending all of it");
        }
        let plan = incoming.plan;
        let runs = self.config.files.join("runs");
        if let Ok(entries) = asterune_platform::fs::read_dir(&runs) {
            for entry in entries.flatten() {
                let _ = asterune_platform::fs::remove_dir_all(entry.path());
            }
        }
        let directory = runs.join(safe_name(run));
        asterune_platform::fs::create_dir_all(&directory)?;
        for file in &plan.files {
            let target = directory.join(safe_relative(&file.path)?);
            if let Some(parent) = target.parent() {
                asterune_platform::fs::create_dir_all(parent)?;
            }
            let blob = self.blobs().join(&file.sha256);
            if asterune_platform::fs::hard_link(&blob, &target).is_err() {
                asterune_platform::fs::copy(&blob, &target)?;
            }
        }
        let studio = self.studio.clone().unwrap_or_default();
        let launch = Launch {
            name: plan.name.clone(),
            game: directory.join(safe_relative(&plan.game)?),
            assets: plan
                .assets
                .as_deref()
                .map(|assets| safe_relative(assets).map(|assets| directory.join(assets)))
                .transpose()?,
            place: plan.place.clone(),
            connect: plan.connect.clone(),
            env: plan.env.clone(),
            keep_data: plan.keep_data,
            untrusted: plan.untrusted,
            orientation: plan.orientation.clone(),
            studio: Some(StudioLink {
                address: studio.address,
                run: plan.run.clone(),
                token: plan.token.clone(),
                device: self.config.device.clone(),
            }),
        };
        let launch_file = directory.join("launch.json");
        launch.write(&launch_file)?;
        self.prune_blobs(&plan);
        self.running = Some(plan.run.clone());
        self.send(
            &Message::RunState {
                run: plan.run.clone(),
                state: "starting".into(),
                detail: None,
                progress: None,
            },
            &[],
        );
        self.emit(Event::Run {
            run: plan.run.clone(),
            name: plan.name.clone(),
            state: "starting".into(),
            progress: None,
            detail: None,
        });
        self.emit(Event::Launch {
            run: plan.run,
            launch: launch_file.to_string_lossy().into_owned(),
            orientation: plan.orientation,
        });
        Ok(())
    }

    fn prune_blobs(&self, plan: &RunPlan) {
        const BUDGET: u64 = 2 << 30;
        let keep: HashSet<&str> = plan.files.iter().map(|file| file.sha256.as_str()).collect();
        let Ok(entries) = asterune_platform::fs::read_dir(self.blobs()) else {
            return;
        };
        let mut all: Vec<(SystemTime, u64, PathBuf, bool)> = entries
            .flatten()
            .filter_map(|entry| {
                let meta = entry.metadata().ok()?;
                let name = entry.file_name().to_string_lossy().into_owned();
                Some((
                    meta.modified().unwrap_or(UNIX_EPOCH),
                    meta.len(),
                    entry.path(),
                    keep.contains(name.as_str()),
                ))
            })
            .collect();
        let mut total: u64 = all.iter().map(|(_, size, _, _)| size).sum();
        all.sort();
        for (_, size, path, kept) in all {
            if total <= BUDGET {
                break;
            }
            if !kept && asterune_platform::fs::remove_file(path).is_ok() {
                total -= size;
            }
        }
    }
}

fn valid_hash(text: &str) -> bool {
    text.len() == 64
        && text
            .bytes()
            .all(|byte| byte.is_ascii_hexdigit() && !byte.is_ascii_uppercase())
}

fn safe_name(text: &str) -> String {
    text.chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || c == '-' || c == '_' {
                c
            } else {
                '_'
            }
        })
        .collect()
}

fn safe_relative(path: &str) -> Result<PathBuf> {
    let relative = Path::new(path);
    if path.is_empty()
        || relative.is_absolute()
        || relative
            .components()
            .any(|part| !matches!(part, std::path::Component::Normal(_)))
    {
        bail!("Studio named a file outside the run: {path}");
    }
    Ok(relative.to_path_buf())
}

pub fn human_bytes(bytes: u64) -> String {
    const UNITS: [&str; 4] = ["B", "KB", "MB", "GB"];
    let mut value = bytes as f64;
    let mut unit = 0;
    while value >= 1024.0 && unit + 1 < UNITS.len() {
        value /= 1024.0;
        unit += 1;
    }
    if unit == 0 {
        format!("{bytes} B")
    } else {
        format!("{value:.1} {}", UNITS[unit])
    }
}

#[derive(Clone)]
pub struct RunLink {
    writer: Arc<Mutex<Writer>>,
}

impl RunLink {
    pub fn connect(link: &StudioLink) -> Result<(Self, Reader)> {
        let token = link.token.clone();
        let done = handshake(
            &link.address,
            "run",
            Role::Run {
                run: link.run.clone(),
            },
            &link.device,
            &move |_| Some(token.clone()),
            None,
        )
        .map_err(|error| anyhow!("{error}"))?;
        done.reader.set_read_timeout(None)?;
        Ok((
            Self {
                writer: Arc::new(Mutex::new(done.writer)),
            },
            done.reader,
        ))
    }

    pub fn send(&self, message: &Message, body: &[u8]) -> Result<()> {
        let mut writer = self
            .writer
            .lock()
            .map_err(|_| anyhow!("the link is poisoned"))?;
        wire::write_frame(&mut *writer, message, body)
    }

    pub fn close(&self) {
        if let Ok(writer) = self.writer.lock() {
            writer.close();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn run_paths_reject_traversal() {
        assert!(safe_relative("game.astg").is_ok());
        assert!(safe_relative("assets/images/sky.png").is_ok());
        for bad in ["", "/etc/passwd", "../outside", "assets/../../x", "./x"] {
            assert!(safe_relative(bad).is_err(), "{bad} was let through");
        }
        assert_eq!(safe_name("r-1/../x"), "r-1____x");
    }

    #[test]
    fn hashes_are_lowercase_hex_of_sha256_length() {
        assert!(valid_hash(&crypto::sha256_hex(b"x")));
        assert!(!valid_hash("ABC"));
        assert!(!valid_hash(&"g".repeat(64)));
        assert!(!valid_hash(&crypto::sha256_hex(b"x").to_uppercase()));
    }

    #[test]
    fn commands_and_events_are_tagged_json() {
        let command: Command = serde_json::from_str(
            r#"{"command":"connect","address":"10.0.2.2:47460","code":"123456"}"#,
        )
        .unwrap();
        assert_eq!(
            command,
            Command::Connect {
                address: "10.0.2.2:47460".into(),
                via: None,
                code: Some("123456".into())
            }
        );
        let json = serde_json::to_value(Event::Launch {
            run: "r".into(),
            launch: "/x/launch.json".into(),
            orientation: "landscape".into(),
        })
        .unwrap();
        assert_eq!(json["event"], "launch");
        assert_eq!(human_bytes(1536), "1.5 KB");
        assert_eq!(human_bytes(12), "12 B");
    }
}
