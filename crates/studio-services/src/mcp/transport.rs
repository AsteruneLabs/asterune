use asterune_platform::time::{Duration, Instant};
use std::io::{BufRead, BufReader, Read, Write};
use std::net::{Ipv4Addr, SocketAddr, TcpListener, TcpStream};

use anyhow::{Context, Result, bail};
use asterune_game_core::Payload;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use super::{MAX_MESSAGE, session};

pub struct BridgeConfig {
    pub port: u16,
    token: String,
}
impl BridgeConfig {
    pub fn generated(port: Option<u16>) -> Self {
        Self {
            port: port.unwrap_or(0),
            token: asterune_env::STUDIO_MCP_TOKEN
                .string()
                .filter(|token| Self::new(0, token.clone()).is_ok())
                .unwrap_or_else(session::token),
        }
    }
    pub fn from_env(port: u16) -> Result<Self> {
        let name = asterune_env::STUDIO_MCP_TOKEN.name();
        let token = asterune_env::STUDIO_MCP_TOKEN.string().with_context(|| {
            format!("set {name} to a random secret of at least 32 characters in Studio and the MCP client")
        })?;
        Self::new(port, token)
    }
    pub fn new(port: u16, token: String) -> Result<Self> {
        if token.len() < 32 || token.len() > 512 || token.chars().any(char::is_control) {
            bail!("MCP token must contain 32..512 bytes without control characters");
        }
        Ok(Self { port, token })
    }
    pub fn token(&self) -> &str {
        &self.token
    }
}

pub struct Announcement {
    pub project: String,
    pub path: String,
    pub place: Option<String>,
}

#[derive(Clone, Debug, Default, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct BridgeStatus {
    pub port: u16,
    pub clients: usize,
    pub served: u64,
    pub last_tool: Option<String>,
    pub last_seconds: Option<u64>,
}

#[derive(Serialize, Deserialize)]
struct Request {
    token: String,
    name: String,
    arguments: Value,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    client: Option<String>,
}
pub enum Reply<T> {
    Ready(Result<Value, String>),
    Pending(T),
}

struct Client<T> {
    pending: Option<(Request, T)>,
    stream: TcpStream,
    input: Vec<u8>,
    output: Vec<u8>,
    sent: usize,
    handled: bool,
    started: Instant,
}
pub struct Bridge<T = ()> {
    listener: TcpListener,
    token: String,
    clients: Vec<Client<T>>,
    session: Option<session::Registration>,
    beat: Instant,
    served: u64,
    last: Option<(String, Instant)>,
}
impl<T> Bridge<T> {
    pub fn bind(config: BridgeConfig) -> Result<Self> {
        let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, config.port))
            .context("could not start Studio MCP bridge")?;
        listener.set_nonblocking(true)?;
        Ok(Self {
            listener,
            token: config.token,
            clients: Vec::new(),
            session: None,
            beat: Instant::now(),
            served: 0,
            last: None,
        })
    }
    pub fn announce(&mut self, about: Announcement) -> Result<&std::path::Path> {
        let session = session::Registration::publish(session::Session {
            port: self.port(),
            token: self.token.clone(),
            project: about.project,
            path: about.path,
            place: about.place,
            pid: asterune_platform::process_id(),
            started: session::now(),
            heartbeat: session::now(),
            file: std::path::PathBuf::new(),
        })?;
        Ok(self.session.insert(session).path())
    }
    pub fn port(&self) -> u16 {
        self.listener.local_addr().expect("bound listener").port()
    }
    pub fn status(&self) -> BridgeStatus {
        BridgeStatus {
            port: self.port(),
            clients: self.clients.len(),
            served: self.served,
            last_tool: self.last.as_ref().map(|(name, _)| name.clone()),
            last_seconds: self.last.as_ref().map(|(_, at)| at.elapsed().as_secs()),
        }
    }
    pub fn activity(&self) -> (usize, Option<u64>) {
        (
            self.clients.len(),
            self.last
                .as_ref()
                .map(|(_, at)| at.elapsed().as_millis().min(u128::from(u64::MAX)) as u64),
        )
    }
    pub fn poll_with(
        &mut self,
        mut call: impl FnMut(&str, &Value, Option<&str>, Option<T>) -> Reply<T>,
    ) {
        if self.beat.elapsed() >= Duration::from_secs(5) {
            self.beat = Instant::now();
            if let Some(session) = self.session.as_mut() {
                session.touch();
            }
        }
        for _ in 0..8 {
            match self.listener.accept() {
                Ok((stream, _)) => {
                    if self.clients.len() >= 8 || stream.set_nonblocking(true).is_err() {
                        continue;
                    }
                    self.clients.push(Client {
                        pending: None,
                        stream,
                        input: Vec::new(),
                        output: Vec::new(),
                        sent: 0,
                        handled: false,
                        started: Instant::now(),
                    });
                }
                Err(_) => break,
            }
        }
        let busy = self.clients.iter().any(|client| client.pending.is_some());
        let mut executed = None;
        self.clients.retain_mut(|client| {
            if client.started.elapsed() > Duration::from_secs(30) {
                return false;
            }
            if !client.handled {
                let request = if let Some((request, state)) = client.pending.take() {
                    Ok((request, Some(state)))
                } else {
                    let mut chunk = [0; 16384];
                    for _ in 0..16 {
                        if client.input.contains(&b'\n') {
                            break;
                        }
                        match client.stream.read(&mut chunk) {
                            Ok(0) => return false,
                            Ok(n) => client.input.extend_from_slice(&chunk[..n]),
                            Err(e) if e.kind() == std::io::ErrorKind::WouldBlock => break,
                            Err(_) => return false,
                        }
                        if client.input.len() > MAX_MESSAGE {
                            return false;
                        }
                    }
                    if busy || executed.is_some() {
                        return true;
                    }
                    let Some(end) = client.input.iter().position(|b| *b == b'\n') else {
                        return true;
                    };
                    match serde_json::from_slice::<Request>(&client.input[..end]) {
                        Ok(request) if secret_equal(&request.token, &self.token) => {
                            executed = Some(request.name.clone());
                            let checked = if request.name == "project_language" {
                                Ok(())
                            } else {
                                super::validate(&request.name, &request.arguments)
                            };
                            checked.map(|()| (request, None))
                        }
                        _ => Err(REFUSED.into()),
                    }
                };
                let result = match request {
                    Ok((request, state)) => match call(
                        &request.name,
                        &request.arguments,
                        request.client.as_deref(),
                        state,
                    ) {
                        Reply::Ready(result) => result,
                        Reply::Pending(state) => {
                            client.pending = Some((request, state));
                            return true;
                        }
                    },
                    Err(error) => Err(error),
                };
                let response = match result {
                    Ok(value) => json!({"result":value}),
                    Err(message) => json!({"error":message}),
                };
                client.output = serde_json::to_vec(&response).expect("JSON value");
                if client.output.len() > MAX_MESSAGE {
                    client.output =
                        br#"{"error":"Response exceeds 4 MiB; request a smaller page or preview"}"#
                            .to_vec();
                }
                client.output.push(b'\n');
                client.handled = true;
            }
            if client.handled {
                let end = (client.sent + 262144).min(client.output.len());
                match client.stream.write(&client.output[client.sent..end]) {
                    Ok(0) => return false,
                    Ok(n) => client.sent += n,
                    Err(e) if e.kind() == std::io::ErrorKind::WouldBlock => {}
                    Err(_) => return false,
                }
                if client.sent == client.output.len() {
                    return false;
                }
            }
            true
        });
        if let Some(name) = executed.filter(|name| name != "project_language") {
            self.served += 1;
            self.last = Some((name, Instant::now()));
        }
    }
}
impl Bridge {
    pub fn poll(
        &mut self,
        mut call: impl FnMut(&str, &Value, Option<&str>) -> Result<Value, String>,
    ) {
        self.poll_with(|name, args, client, _| Reply::Ready(call(name, args, client)));
    }
}

const REFUSED: &str = "Invalid or unauthenticated Studio MCP request";

fn secret_equal(a: &str, b: &str) -> bool {
    let mut diff = a.len() ^ b.len();
    for (i, byte) in b.bytes().enumerate() {
        diff |= usize::from(byte ^ a.as_bytes().get(i).copied().unwrap_or(0));
    }
    diff == 0
}
fn call_at(
    port: u16,
    token: &str,
    name: &str,
    arguments: &Value,
    client: Option<&str>,
) -> Result<Value> {
    let request = Request {
        token: token.to_owned(),
        name: name.into(),
        arguments: arguments.clone(),
        client: client.map(str::to_owned),
    };
    match send(port, &request) {
        Err(error) if request.client.is_some() && error.to_string() == REFUSED => send(
            port,
            &Request {
                client: None,
                ..request
            },
        ),
        result => result,
    }
}

fn send(port: u16, request: &Request) -> Result<Value> {
    let address = SocketAddr::from((Ipv4Addr::LOCALHOST, port));
    let mut stream = TcpStream::connect_timeout(&address, Duration::from_secs(3))
        .with_context(|| format!("no editor is listening on 127.0.0.1:{port}"))?;
    stream.set_read_timeout(Some(Duration::from_secs(35)))?;
    stream.set_write_timeout(Some(Duration::from_secs(5)))?;
    let mut bytes = serde_json::to_vec(request)?;
    bytes.push(b'\n');
    if bytes.len() > MAX_MESSAGE {
        bail!("Bridge request exceeds 4 MiB");
    }
    stream.write_all(&bytes)?;
    let mut line = Vec::new();
    BufReader::new(stream).take((MAX_MESSAGE + 1) as u64).read_until(b'\n', &mut line)
        .context("Studio timed out or disconnected. Check the scene before retrying. The edit may have succeeded")?;
    if line.len() > MAX_MESSAGE || !line.ends_with(b"\n") {
        bail!("Incomplete response from Studio. Check the scene before retrying the edit");
    }
    let response: Value = serde_json::from_slice(&line)?;
    if let Some(message) = response.text("error") {
        bail!("{message}");
    }
    response
        .get("result")
        .cloned()
        .context("Invalid Studio bridge response")
}

pub enum Target {
    Open { project: Option<String> },
    Pinned(BridgeConfig),
}

struct Editor {
    target: Target,
    current: Option<session::Session>,
}

impl Editor {
    fn candidates(&self) -> Vec<session::Session> {
        let Target::Open { project } = &self.target else {
            return Vec::new();
        };
        let filter = project.as_deref().unwrap_or_default();
        let mut open: Vec<_> = session::live()
            .into_iter()
            .filter(|session| session.matches(filter))
            .collect();
        if let Some(index) = self
            .current
            .as_ref()
            .and_then(|current| open.iter().position(|session| session.pid == current.pid))
        {
            open.swap(0, index);
        }
        open
    }

    fn call(&mut self, name: &str, arguments: &Value, client: Option<&str>) -> Result<Value> {
        if let Target::Pinned(config) = &self.target {
            return call_at(config.port, config.token(), name, arguments, client);
        }
        let candidates = self.candidates();
        let mut refused = None;
        for session in candidates {
            match call_at(session.port, &session.token, name, arguments, client) {
                Err(error) if is_unreachable(&error) => refused = Some(error),
                result => {
                    self.current = Some(session);
                    return result;
                }
            }
        }
        self.current = None;
        Err(anyhow::anyhow!("{}", self.nothing_open(refused)))
    }

    fn nothing_open(&self, refused: Option<anyhow::Error>) -> String {
        let open = session::live();
        if let (
            Target::Open {
                project: Some(project),
            },
            false,
        ) = (&self.target, open.is_empty())
        {
            return format!(
                "No open Asterune Studio project matches {project:?}. Open now: {}. \
                 Remove the --project argument to use whichever is open.",
                open.iter()
                    .map(session::Session::label)
                    .collect::<Vec<_>>()
                    .join("; ")
            );
        }
        let mut message = String::from(
            "No Asterune Studio window is open with agent access enabled. Open a project in Studio \
             (verify Settings > AI Agents is enabled) and retry. \
             Studio and the MCP client must run as the same user on the same machine.",
        );
        if let Some(error) = refused {
            message.push_str(&format!(" Last attempt: {error:#}"));
        }
        message
    }
}

fn is_unreachable(error: &anyhow::Error) -> bool {
    format!("{error:#}").contains("no editor is listening")
}

pub fn run_stdio(target: Target) -> Result<()> {
    let mut editor = Editor {
        target,
        current: None,
    };
    super::serve_stdio(
        std::io::stdin().lock(),
        std::io::stdout().lock(),
        |name, args, client| {
            editor
                .call(name, args, client)
                .map_err(|error| format!("{error:#}"))
        },
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn bridge_authenticates_secret() {
        let mut bridge = Bridge::bind(BridgeConfig::new(0, "a".repeat(32)).unwrap()).unwrap();
        let port = bridge.port();
        let worker = asterune_platform::thread::spawn(move || {
            let bad = call_at(port, &"b".repeat(32), "get_scene", &json!({}), None);
            assert!(bad.unwrap_err().to_string().contains("unauthenticated"));
            call_at(
                port,
                &"a".repeat(32),
                "get_scene",
                &json!({}),
                Some("claude-code"),
            )
            .unwrap()
        });
        let deadline = Instant::now() + Duration::from_secs(5);
        let mut calls = Vec::new();
        while !worker.is_finished() && Instant::now() < deadline {
            bridge.poll(|_, _, client| {
                calls.push(client.map(str::to_owned));
                Ok(json!({"ok":true}))
            });
            asterune_platform::thread::sleep(Duration::from_millis(1));
        }
        assert!(worker.is_finished());
        assert_eq!(worker.join().unwrap(), json!({"ok":true}));
        assert_eq!(
            calls,
            [Some("claude-code".to_owned())],
            "one call, in its client's name"
        );
    }
    #[test]
    fn pending_reply_resumes_on_original_connection() {
        let mut bridge = Bridge::bind(BridgeConfig::new(0, "a".repeat(32)).unwrap()).unwrap();
        let port = bridge.port();
        let worker = asterune_platform::thread::spawn(move || {
            call_at(
                port,
                &"a".repeat(32),
                "get_scene",
                &json!({"limit": 2}),
                Some("tester"),
            )
            .unwrap()
        });
        let deadline = Instant::now() + Duration::from_secs(5);
        let mut calls = Vec::new();
        while !worker.is_finished() && Instant::now() < deadline {
            bridge.poll_with(|name, args, client, state| {
                assert_eq!(
                    (name, args, client),
                    ("get_scene", &json!({"limit": 2}), Some("tester"))
                );
                calls.push(state);
                match state {
                    None => Reply::Pending(1),
                    Some(1) => Reply::Pending(2),
                    Some(_) => Reply::Ready(Ok(json!({"done": true}))),
                }
            });
            asterune_platform::thread::sleep(Duration::from_millis(1));
        }
        assert!(worker.is_finished());
        assert_eq!(worker.join().unwrap(), json!({"done": true}));
        assert_eq!(calls, [None, Some(1), Some(2)]);
        assert_eq!(bridge.status().served, 1);
    }

    #[test]
    fn bridge_activity_ignores_project_language() {
        let mut bridge = Bridge::bind(BridgeConfig::new(0, "a".repeat(32)).unwrap()).unwrap();
        let port = bridge.port();
        let drive = |name: &'static str, bridge: &mut Bridge| {
            let worker = asterune_platform::thread::spawn(move || {
                call_at(port, &"a".repeat(32), name, &json!({}), None).unwrap()
            });
            let deadline = Instant::now() + Duration::from_secs(5);
            while !worker.is_finished() && Instant::now() < deadline {
                bridge.poll(|_, _, _| Ok(Value::Null));
                asterune_platform::thread::sleep(Duration::from_millis(1));
            }
            worker.join().unwrap();
        };
        drive("project_language", &mut bridge);
        assert_eq!(bridge.activity().1, None);
        assert_eq!(bridge.served, 0);
        drive("get_scene", &mut bridge);
        assert!(bridge.activity().1.is_some());
        assert_eq!(bridge.served, 1);
    }
    #[test]
    fn call_at_drops_client_for_old_editor() {
        let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).unwrap();
        let port = listener.local_addr().unwrap().port();
        let editor = asterune_platform::thread::spawn(move || {
            let mut seen = Vec::new();
            for _ in 0..2 {
                let (stream, _) = listener.accept().unwrap();
                let mut line = String::new();
                BufReader::new(&stream).read_line(&mut line).unwrap();
                let request: Value = serde_json::from_str(&line).unwrap();
                let named = request.get("client").is_some();
                seen.push(named);
                let reply = if named {
                    json!({ "error": REFUSED })
                } else {
                    json!({ "result": { "ok": true } })
                };
                let mut bytes = serde_json::to_vec(&reply).unwrap();
                bytes.push(b'\n');
                (&stream).write_all(&bytes).unwrap();
            }
            seen
        });
        let answer = call_at(port, "t", "get_scene", &json!({}), Some("codex-mcp-client"));
        assert_eq!(answer.unwrap(), json!({ "ok": true }));
        assert_eq!(editor.join().unwrap(), [true, false]);
    }
    #[test]
    fn stalled_clients_non_blocking() {
        let mut bridge = Bridge::bind(BridgeConfig::new(0, "a".repeat(32)).unwrap()).unwrap();
        let port = bridge.port();
        let mut stalled = TcpStream::connect((Ipv4Addr::LOCALHOST, port)).unwrap();
        stalled.write_all(b"{").unwrap();
        let worker = asterune_platform::thread::spawn(move || {
            call_at(port, &"a".repeat(32), "get_scene", &json!({}), None).unwrap()
        });
        let deadline = Instant::now() + Duration::from_secs(5);
        while !worker.is_finished() && Instant::now() < deadline {
            bridge.poll(|_, _, _| Ok(Value::Null));
            asterune_platform::thread::sleep(Duration::from_millis(1));
        }
        assert!(worker.is_finished());
        assert_eq!(worker.join().unwrap(), Value::Null);
        bridge.poll(|_, _, _| unreachable!());
        assert_eq!(bridge.clients.len(), 1);
        bridge.clients[0].input = vec![b'x'; MAX_MESSAGE + 1];
        stalled.write_all(b"x").unwrap();
        bridge.poll(|_, _, _| unreachable!());
        assert!(bridge.clients.is_empty());
    }
}
