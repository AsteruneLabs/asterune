use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};

use anyhow::{Context, Result};
use asterune_server_core::{ControlError, Reply, ServerControl, ServerMetrics};
use tokio::io::{AsyncReadExt, AsyncWriteExt};

pub struct Status {
    ready: Arc<AtomicBool>,
    players: Arc<AtomicUsize>,
}

impl Status {
    pub fn set_ready(&self, ready: bool) {
        self.ready.store(ready, Ordering::Relaxed);
    }

    pub fn set_players(&self, players: usize) {
        self.players.store(players, Ordering::Relaxed);
    }
}

#[derive(Clone)]
pub struct Admin {
    pub token: String,
    pub control: ServerControl,
}

pub fn serve(
    bind: Option<&str>,
    metrics: Arc<ServerMetrics>,
    admin: Option<Admin>,
) -> Result<Status> {
    let ready = Arc::new(AtomicBool::new(true));
    let players = Arc::new(AtomicUsize::new(0));
    let Some(bind) = bind else {
        if admin.is_some() {
            tracing::warn!(
                "An admin token is set but no status port (--status): the admin endpoints are off"
            );
        }
        return Ok(Status { ready, players });
    };
    let listener = std::net::TcpListener::bind(bind)
        .with_context(|| format!("failed to bind the status endpoint to {bind}"))?;
    listener.set_nonblocking(true)?;
    let address = listener.local_addr()?;
    let listener = tokio::net::TcpListener::from_std(listener)?;
    if admin.is_some() {
        tracing::info!(%address, "Status endpoints listening: /health /ready /metrics, and /admin/...");
    } else {
        tracing::info!(%address, "Status endpoints listening: /health /ready /metrics");
    }

    let shared = Arc::new(Shared {
        ready: Arc::clone(&ready),
        players: Arc::clone(&players),
        metrics,
        admin,
    });
    tokio::spawn(async move {
        loop {
            let Ok((stream, _)) = listener.accept().await else {
                continue;
            };
            let shared = Arc::clone(&shared);
            tokio::spawn(async move {
                let _ = tokio::time::timeout(REQUEST_PATIENCE, answer(stream, &shared)).await;
            });
        }
    });
    Ok(Status { ready, players })
}

struct Shared {
    ready: Arc<AtomicBool>,
    players: Arc<AtomicUsize>,
    metrics: Arc<ServerMetrics>,
    admin: Option<Admin>,
}

const MAX_HEAD_BYTES: usize = 8 * 1024;
const MAX_BODY_BYTES: usize = 16 * 1024;
const REQUEST_PATIENCE: std::time::Duration = std::time::Duration::from_secs(10);
const ADMIN_PATIENCE: std::time::Duration = std::time::Duration::from_secs(5);

struct Request {
    method: String,
    path: String,
    authorization: Option<String>,
    body: Vec<u8>,
}

async fn read_request(stream: &mut tokio::net::TcpStream) -> Result<Option<Request>> {
    let mut buffer = Vec::with_capacity(1024);
    let mut chunk = [0u8; 2048];
    let head_end = loop {
        if let Some(at) = buffer.windows(4).position(|window| window == b"\r\n\r\n") {
            break at;
        }
        if buffer.len() > MAX_HEAD_BYTES {
            return Ok(None);
        }
        let read = stream.read(&mut chunk).await?;
        if read == 0 {
            if buffer.is_empty() {
                return Ok(None);
            }
            break buffer.len();
        }
        buffer.extend_from_slice(&chunk[..read]);
    };
    let head = String::from_utf8_lossy(&buffer[..head_end]).into_owned();
    let mut lines = head.split("\r\n");
    let mut words = lines.next().unwrap_or_default().split_whitespace();
    let method = words.next().unwrap_or_default().to_owned();
    let target = words.next().unwrap_or_default();
    let path = target.split('?').next().unwrap_or(target).to_owned();
    let mut authorization = None;
    let mut length = 0usize;
    for line in lines {
        let Some((name, value)) = line.split_once(':') else {
            continue;
        };
        let value = value.trim();
        if name.eq_ignore_ascii_case("authorization") {
            authorization = Some(value.to_owned());
        } else if name.eq_ignore_ascii_case("content-length") {
            length = value.parse().unwrap_or(usize::MAX);
        }
    }
    if length > MAX_BODY_BYTES {
        return Ok(None);
    }
    let mut body: Vec<u8> = buffer.get(head_end + 4..).unwrap_or_default().to_vec();
    while body.len() < length {
        let read = stream.read(&mut chunk).await?;
        if read == 0 {
            break;
        }
        body.extend_from_slice(&chunk[..read]);
    }
    body.truncate(length);
    Ok(Some(Request {
        method,
        path,
        authorization,
        body,
    }))
}

type Answer = (u16, serde_json::Value);

fn error(status: u16, message: impl Into<String>) -> Answer {
    (status, serde_json::json!({ "error": message.into() }))
}

async fn answer(mut stream: tokio::net::TcpStream, shared: &Shared) -> Result<()> {
    let (status, body, head_only) = match read_request(&mut stream).await? {
        None => {
            let (status, body) = error(400, "the request could not be read");
            (status, body, false)
        }
        Some(request) => {
            let head_only = request.method == "HEAD";
            let (status, body) = route(&request, shared).await;
            (status, body, head_only)
        }
    };
    let reason = match status {
        200 => "OK",
        400 => "Bad Request",
        401 => "Unauthorized",
        404 => "Not Found",
        405 => "Method Not Allowed",
        _ => "Service Unavailable",
    };
    let body = body.to_string();
    let head = format!(
        "HTTP/1.1 {status} {reason}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nCache-Control: no-store\r\nConnection: close\r\n\r\n",
        body.len()
    );
    stream.write_all(head.as_bytes()).await?;
    if !head_only {
        stream.write_all(body.as_bytes()).await?;
    }
    stream.shutdown().await?;
    Ok(())
}

async fn route(request: &Request, shared: &Shared) -> Answer {
    let method = request.method.as_str();
    let path = request.path.as_str();
    if path == "/admin" || path.starts_with("/admin/") {
        return admin(request, shared).await;
    }
    match (method, path) {
        ("GET" | "HEAD", "/health") => (200, serde_json::json!({ "status": "ok" })),
        ("GET" | "HEAD", "/ready") => {
            let ready = shared.ready.load(Ordering::Relaxed);
            (
                if ready { 200 } else { 503 },
                serde_json::json!({ "ready": ready, "players": shared.players.load(Ordering::Relaxed) }),
            )
        }
        ("GET" | "HEAD", "/metrics") => {
            let mut report = shared.metrics.json();
            if let Some(object) = report.as_object_mut() {
                object.insert(
                    "players".into(),
                    shared.players.load(Ordering::Relaxed).into(),
                );
                object.insert("ready".into(), shared.ready.load(Ordering::Relaxed).into());
            }
            (200, report)
        }
        ("GET" | "HEAD", _) => error(404, "no such endpoint"),
        _ => error(405, "only GET"),
    }
}

fn authorized(given: Option<&str>, token: &str) -> bool {
    let Some(given) = given.and_then(|header| header.strip_prefix("Bearer ")) else {
        return false;
    };
    let (given, token) = (given.trim().as_bytes(), token.as_bytes());
    let mut difference = given.len() ^ token.len();
    for (index, byte) in token.iter().enumerate() {
        difference |= usize::from(byte ^ given.get(index).copied().unwrap_or(0));
    }
    difference == 0
}

fn control_failed(error: ControlError) -> Answer {
    match error {
        ControlError::NoSuchPlayer(_) | ControlError::UnknownCommand(_) => {
            error_answer(404, &error)
        }
        ControlError::Refused(_) => error_answer(400, &error),
        ControlError::Stopped => error_answer(503, &error),
    }
}

fn error_answer(status: u16, error: &ControlError) -> Answer {
    self::error(status, error.to_string())
}

async fn settle<T: serde::Serialize>(reply: Reply<T>) -> Answer {
    match tokio::time::timeout(ADMIN_PATIENCE, reply.wait()).await {
        Ok(Ok(value)) => (200, serde_json::to_value(value).unwrap_or_default()),
        Ok(Err(error)) => control_failed(error),
        Err(_) => error(503, "the server did not answer in time"),
    }
}

fn body<T: serde::de::DeserializeOwned + Default>(request: &Request) -> Result<T, Answer> {
    if request.body.iter().all(u8::is_ascii_whitespace) {
        return Ok(T::default());
    }
    serde_json::from_slice(&request.body).map_err(|problem| {
        error(
            400,
            format!("the body is not what this endpoint takes: {problem}"),
        )
    })
}

#[derive(Default, serde::Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct TextBody {
    #[serde(default)]
    text: String,
}

#[derive(Default, serde::Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct KickBody {
    #[serde(default)]
    reason: String,
}

#[derive(Default, serde::Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct TeleportBody {
    position: Option<[f32; 3]>,
}

#[derive(Default, serde::Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct JoinableBody {
    joinable: Option<bool>,
}

#[derive(Default, serde::Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct MaxPlayersBody {
    max_players: Option<usize>,
}

async fn admin(request: &Request, shared: &Shared) -> Answer {
    let Some(admin) = &shared.admin else {
        return error(
            404,
            "the admin endpoints are off: give the server an admin token",
        );
    };
    if !authorized(request.authorization.as_deref(), &admin.token) {
        tracing::warn!(path = %request.path, "Admin request refused: wrong or missing token");
        return error(
            401,
            "an admin request needs `Authorization: Bearer <token>`",
        );
    }
    let control = &admin.control;
    let segments: Vec<&str> = request
        .path
        .trim_start_matches("/admin")
        .split('/')
        .filter(|segment| !segment.is_empty())
        .collect();
    let player = |segment: &str| segment.parse::<i64>().ok();
    let outcome: Result<Answer, Answer> = async {
        Ok(match (request.method.as_str(), segments.as_slice()) {
            ("GET", ["info"]) => settle(control.info()).await,
            ("POST", ["commands", name]) => {
                let args = body::<serde_json::Value>(request)?;
                settle(control.command(*name, args)).await
            }
            ("GET", ["players"]) => settle(control.players()).await,
            ("POST", ["players", id, "kick"]) => {
                let id = player(id).ok_or_else(|| error(400, "a player is named by their ID"))?;
                let KickBody { reason } = body(request)?;
                tracing::info!(player_id = id, %reason, "Admin kick");
                settle(control.kick(id, reason)).await
            }
            ("POST", ["players", id, "message"]) => {
                let id = player(id).ok_or_else(|| error(400, "a player is named by their ID"))?;
                let TextBody { text } = body(request)?;
                settle(control.message(Some(id), text)).await
            }
            ("POST", ["players", id, "teleport"]) => {
                let id = player(id).ok_or_else(|| error(400, "a player is named by their ID"))?;
                let TeleportBody { position } = body(request)?;
                let position = position.ok_or_else(|| error(400, "`position` is [x, y, z]"))?;
                settle(control.teleport(id, position)).await
            }
            ("POST", ["announce"]) => {
                let TextBody { text } = body(request)?;
                settle(control.message(None, text)).await
            }
            ("POST", ["joinable"]) => {
                let JoinableBody { joinable } = body(request)?;
                let joinable = joinable.ok_or_else(|| error(400, "`joinable` is true or false"))?;
                settle(control.set_joinable(joinable)).await
            }
            ("POST", ["max-players"]) => {
                let MaxPlayersBody { max_players } = body(request)?;
                let max_players =
                    max_players.ok_or_else(|| error(400, "`maxPlayers` is a number"))?;
                settle(control.set_max_players(max_players)).await
            }
            ("PUT", ["simulation"]) => {
                let settings = serde_json::from_slice(&request.body).map_err(|problem| {
                    error(400, format!("invalid simulation settings: {problem}"))
                })?;
                settle(control.set_simulation_settings(settings)).await
            }
            ("POST", ["stop"]) => {
                tracing::info!("Admin asked the server to stop");
                settle(control.stop()).await
            }
            (
                _,
                [
                    "info" | "players" | "announce" | "joinable" | "max-players" | "simulation"
                    | "stop",
                ],
            )
            | (_, ["commands", _])
            | (_, ["players", _, _]) => error(405, "that endpoint takes another method"),
            _ => error(404, "no such admin endpoint"),
        })
    }
    .await;
    outcome.unwrap_or_else(|answer| answer)
}

#[cfg(test)]
mod tests {
    use super::*;

    async fn get(address: std::net::SocketAddr, path: &str) -> (u16, String) {
        let mut stream = tokio::net::TcpStream::connect(address).await.unwrap();
        stream
            .write_all(format!("GET {path} HTTP/1.1\r\nHost: x\r\n\r\n").as_bytes())
            .await
            .unwrap();
        let mut answer = String::new();
        stream.read_to_string(&mut answer).await.unwrap();
        let status: u16 = answer.split_whitespace().nth(1).unwrap().parse().unwrap();
        let body = answer
            .split("\r\n\r\n")
            .nth(1)
            .unwrap_or_default()
            .to_owned();
        (status, body)
    }

    #[tokio::test]
    async fn draining_server_health_status() {
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let address = listener.local_addr().unwrap();
        drop(listener);
        let status = serve(Some(&address.to_string()), Arc::default(), None).unwrap();
        status.set_players(3);

        let (code, body) = get(address, "/health").await;
        assert_eq!(code, 200);
        assert!(body.contains("\"ok\""), "{body}");

        let (code, body) = get(address, "/ready").await;
        assert_eq!(code, 200);
        assert!(body.contains("\"players\":3"), "{body}");

        status.set_ready(false);
        let (code, body) = get(address, "/ready").await;
        assert_eq!(code, 503, "a draining server must not be sent players");
        assert!(body.contains("\"ready\":false"), "{body}");
        assert_eq!(get(address, "/health").await.0, 200);

        let (code, body) = get(address, "/metrics").await;
        assert_eq!(code, 200);
        assert!(body.contains("\"players\":3"), "{body}");

        assert_eq!(get(address, "/nothing").await.0, 404);
    }

    async fn call(
        address: std::net::SocketAddr,
        method: &str,
        path: &str,
        token: Option<&str>,
        body: &str,
    ) -> (u16, serde_json::Value) {
        let mut stream = tokio::net::TcpStream::connect(address).await.unwrap();
        let authorization = token
            .map(|token| format!("Authorization: Bearer {token}\r\n"))
            .unwrap_or_default();
        stream
            .write_all(
                format!(
                    "{method} {path} HTTP/1.1\r\nHost: x\r\n{authorization}Content-Length: {}\r\n\r\n{body}",
                    body.len()
                )
                .as_bytes(),
            )
            .await
            .unwrap();
        let mut answer = String::new();
        stream.read_to_string(&mut answer).await.unwrap();
        let status: u16 = answer.split_whitespace().nth(1).unwrap().parse().unwrap();
        let body = answer.split("\r\n\r\n").nth(1).unwrap_or_default();
        (
            status,
            serde_json::from_str(body).unwrap_or(serde_json::Value::Null),
        )
    }

    #[test]
    fn bearer_token_requires_exact_match() {
        assert!(authorized(Some("Bearer s3cret"), "s3cret"));
        assert!(!authorized(Some("Bearer s3cre"), "s3cret"));
        assert!(!authorized(Some("Bearer s3crets"), "s3cret"));
        assert!(!authorized(Some("s3cret"), "s3cret"));
        assert!(!authorized(None, "s3cret"));
    }

    #[tokio::test]
    async fn admin_endpoints_off_without_token() {
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let address = listener.local_addr().unwrap();
        drop(listener);
        let _status = serve(Some(&address.to_string()), Arc::default(), None).unwrap();
        let (code, body) = call(address, "GET", "/admin/players", Some("anything"), "").await;
        assert_eq!(code, 404);
        assert!(body["error"].as_str().unwrap().contains("off"), "{body}");
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn admin_endpoints_control_server() {
        use asterune_game_protocol::{ServerMessage, decode, encode};
        use asterune_net::{ClientEvent, ClientTransport};
        use asterune_server_core::{JoinedPlayer, PlaceSource, Server, ServerOptions};

        struct Roster;
        impl asterune_server_core::ServerPlugin for Roster {
            fn admin_command(
                &mut self,
                name: &str,
                args: &serde_json::Value,
                server: &mut asterune_server_core::PluginContext<'_>,
            ) -> Option<Result<serde_json::Value, String>> {
                if name != "lookup" {
                    return None;
                }
                let Some(id) = args["id"].as_i64() else {
                    return Some(Err("Missing id".into()));
                };
                Some(Ok(serde_json::json!(
                    server.player(id).map(|p| &p.username)
                )))
            }
        }

        let root = asterune_testkit::scratch("server-admin");
        let script = root.join("game.astra");
        std::fs::write(&script, "-- an empty game\n").unwrap();
        let transport = asterune_net_loopback::LoopbackServer::new();
        let listener = transport.listener();
        let (control_tx, control_rx) = std::sync::mpsc::channel();
        let serving = std::thread::spawn(move || {
            let mut server = Server::start(
                ServerOptions {
                    plugins: vec![Box::new(Roster)],
                    place: PlaceSource {
                        script_path: Some(script.display().to_string()),
                        ..PlaceSource::default()
                    },
                    ..ServerOptions::default()
                },
                Box::new(transport),
            )
            .unwrap();
            control_tx.send(server.control()).unwrap();
            let deadline = std::time::Instant::now() + std::time::Duration::from_secs(60);
            while !server.stop_requested() && std::time::Instant::now() < deadline {
                server.wait(std::time::Duration::from_millis(5));
                assert!(server.poll());
            }
            let stopped = server.stop_requested();
            server.shutdown(std::time::Duration::from_secs(5)).unwrap();
            stopped
        });
        let control = control_rx.recv().unwrap();

        let tcp = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let address = tcp.local_addr().unwrap();
        drop(tcp);
        let _status = serve(
            Some(&address.to_string()),
            Arc::default(),
            Some(Admin {
                token: "s3cret".into(),
                control,
            }),
        )
        .unwrap();
        let token = Some("s3cret");

        let alice = JoinedPlayer::open("Alice", Default::default());
        let client = listener.connect(encode(&alice).unwrap(), Vec::new());
        let mut players = serde_json::Value::Null;
        for _ in 0..500 {
            let (code, body) = call(address, "GET", "/admin/players", token, "").await;
            assert_eq!(code, 200, "{body}");
            if body.as_array().is_some_and(|list| !list.is_empty()) {
                players = body;
                break;
            }
            tokio::time::sleep(std::time::Duration::from_millis(10)).await;
        }
        assert_eq!(players[0]["username"], "Alice", "{players}");
        assert_eq!(players[0]["playerId"], alice.player_id);
        assert_eq!(players[0]["address"], "loopback");
        assert!(players[0]["ip"].is_null());

        let lookup = "/admin/commands/lookup";
        let args = format!(r#"{{"id":{}}}"#, alice.player_id);
        assert_eq!(call(address, "POST", lookup, None, &args).await.0, 401);
        assert_eq!(call(address, "POST", lookup, token, "{}").await.0, 400);
        assert_eq!(call(address, "GET", lookup, token, "").await.0, 405);
        assert_eq!(
            call(address, "POST", "/admin/commands/other", token, "")
                .await
                .0,
            404
        );
        assert_eq!(
            call(address, "POST", lookup, token, &args).await,
            (200, serde_json::json!("Alice"))
        );

        assert_eq!(
            call(address, "GET", "/admin/players", None, "").await.0,
            401
        );
        assert_eq!(
            call(address, "GET", "/admin/players", Some("guess"), "")
                .await
                .0,
            401
        );
        assert_eq!(
            call(address, "GET", "/admin/nothing", token, "").await.0,
            404
        );
        assert_eq!(
            call(address, "GET", "/admin/announce", token, "").await.0,
            405
        );

        let (code, info) = call(address, "GET", "/admin/info", token, "").await;
        assert_eq!(code, 200);
        assert_eq!(info["players"], 1);
        assert_eq!(info["simulation"]["physicsAuthority"], "Server");
        let path = "/admin/simulation";
        let settings = r#"{"motionRate":45,"playerCollisions":false}"#;
        assert_eq!(call(address, "PUT", path, None, settings).await.0, 401);
        assert_eq!(call(address, "PUT", path, token, settings).await.0, 200);
        for invalid in ["", r#"{"motionRate":61}"#, r#"{"playerCollision":true}"#] {
            assert_eq!(call(address, "PUT", path, token, invalid).await.0, 400);
        }
        let (_, info) = call(address, "GET", "/admin/info", token, "").await;
        assert_eq!(info["simulation"]["motionRate"], 45);
        assert_eq!(info["simulation"]["playerCollisions"], false);

        let (code, _) = call(
            address,
            "POST",
            "/admin/announce",
            token,
            r#"{"text": "Hello all"}"#,
        )
        .await;
        assert_eq!(code, 200);
        let (code, body) = call(
            address,
            "POST",
            "/admin/announce",
            token,
            r#"{"txt": "typo"}"#,
        )
        .await;
        assert_eq!(code, 400, "{body}");
        let (code, _) = call(
            address,
            "POST",
            "/admin/max-players",
            token,
            r#"{"maxPlayers": 0}"#,
        )
        .await;
        assert_eq!(code, 400);
        let (code, _) = call(address, "POST", "/admin/players/12/kick", token, "").await;
        assert_eq!(code, 404, "nobody is player 12");

        let path = format!("/admin/players/{}/kick", alice.player_id);
        let reason = r#"{"reason": "Session ended"}"#;
        assert_eq!(call(address, "POST", &path, token, reason).await.0, 200);

        let mut heard = Vec::new();
        for _ in 0..500 {
            while let Some(event) = client.poll() {
                if let ClientEvent::Payload(bytes) = event
                    && let Ok(message) = decode::<ServerMessage>(&bytes)
                {
                    heard.push(message);
                }
            }
            if heard
                .iter()
                .any(|message| matches!(message, ServerMessage::Error { .. }))
            {
                break;
            }
            tokio::time::sleep(std::time::Duration::from_millis(10)).await;
        }
        assert!(heard.iter().any(|message| matches!(
            message,
            ServerMessage::Notice { message, .. } if message == "Hello all"
        )));
        assert!(heard.iter().any(|message| matches!(
            message,
            ServerMessage::Error { code, message } if code == "kicked" && message == "Session ended"
        )));

        assert_eq!(call(address, "POST", "/admin/stop", token, "").await.0, 200);
        let stopped = tokio::task::spawn_blocking(move || serving.join().unwrap())
            .await
            .unwrap();
        assert!(stopped, "the server heard the stop");
        std::fs::remove_dir_all(root).unwrap();
    }
}
