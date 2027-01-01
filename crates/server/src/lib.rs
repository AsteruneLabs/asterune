mod config;
mod status;

pub use asterune_server_core as core;

use std::time::{Duration, Instant};

use anyhow::{Context, Result};
use asterune_net_udp::{ServerConfig, Timing, UdpServer, WebConfig};
use asterune_server_core::{MAX_PLAYERS, Server, ServerOptions, ServerPlugin, profiles};

const CLOSE_PATIENCE: Duration = Duration::from_secs(20);

const IDLE_WAIT: Duration = Duration::from_millis(20);

const SNAPSHOT_CHECK: Duration = Duration::from_millis(100);

const EXIT_START_FAILED: i32 = 1;
const EXIT_SESSION_FAILED: i32 = 2;

pub fn main(native: Option<asterune_server_core::NativeInstall>) -> ! {
    main_with(native, Vec::new())
}

pub fn main_with(
    native: Option<asterune_server_core::NativeInstall>,
    plugins: Vec<Box<dyn ServerPlugin>>,
) -> ! {
    main_with_hooks(
        native,
        ServerHooks {
            plugins,
            ..Default::default()
        },
    )
}

#[derive(Default)]
pub struct ServerHooks {
    pub join: core::JoinPolicy,
    pub plugins: Vec<Box<dyn ServerPlugin>>,
}

impl ServerHooks {
    fn into_options(self) -> ServerOptions {
        ServerOptions {
            join: self.join,
            plugins: self.plugins,
            ..ServerOptions::default()
        }
    }
}

pub fn main_with_hooks(native: Option<core::NativeInstall>, hooks: ServerHooks) -> ! {
    let code = match run(native, hooks) {
        Ok(()) => 0,
        Err(error) => {
            if asterune_log::is_active() {
                tracing::error!("Server stopped: {error:#}");
            } else {
                eprintln!("asterune-server: {error:#}");
            }
            asterune_log::finish();
            error
                .downcast_ref::<SessionFailed>()
                .map_or(EXIT_START_FAILED, |_| EXIT_SESSION_FAILED)
        }
    };
    std::process::exit(code);
}

#[derive(Debug)]
struct SessionFailed(String);

impl std::fmt::Display for SessionFailed {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter.write_str(&self.0)
    }
}

impl std::error::Error for SessionFailed {}

async fn bind_udp(
    bind: String,
    web: Option<WebConfig>,
    timing: Timing,
    options: &ServerOptions,
) -> Result<UdpServer> {
    UdpServer::bind(
        ServerConfig {
            bind,
            max_sessions: MAX_PLAYERS + 1,
            timing,
            web,
            ..ServerConfig::default()
        },
        asterune_server_core::udp_authority(options.join.clone()),
    )
    .await
}

fn run(native: Option<core::NativeInstall>, hooks: ServerHooks) -> Result<()> {
    let cli = config::Cli::parse(std::env::args().skip(1))?;
    if cli.help {
        println!("{}", config::USAGE);
        return Ok(());
    }
    if cli.version {
        println!("asterune-server {}", asterune_version::VERSION);
        return Ok(());
    }

    let root = std::env::current_exe()
        .ok()
        .and_then(|path| path.parent().map(std::path::Path::to_path_buf))
        .unwrap_or_else(|| std::path::PathBuf::from("."));
    let list_profiles = cli.list_profiles;
    let restore = match &cli.restore {
        Some(path) => Some(
            std::fs::read(path)
                .with_context(|| format!("failed to read the snapshot {}", path.display()))?,
        ),
        None => None,
    };
    let snapshot_request = cli.snapshot_request.clone();
    let untrusted = cli.untrusted;
    let settings = config::resolve(cli, &root)?;
    install_logging(settings.log_json, settings.log_dir.clone());

    if list_profiles {
        for profile in &settings.settings.profiles {
            println!(
                "{:<16} {:<24} {} players · {} · {}",
                profile.id,
                profile.label,
                profile.max_players,
                profile.lifecycle.key(),
                profile.join_policy.key()
            );
        }
        return Ok(());
    }

    let place = settings.place_source()?;
    if matches!(hooks.join, core::JoinPolicy::Open)
        && let Some(warning) = settings.join_warning()
    {
        tracing::warn!("{warning}");
    }

    let network = profiles::network_settings(&place);
    let max_players = if settings.max_players_named || !settings.profile.builtin {
        settings.max_players
    } else {
        usize::from(network.max_players_default).clamp(1, MAX_PLAYERS)
    };
    let timing = Timing::sane(
        Duration::from_secs_f32(network.connection_timeout),
        Duration::from_secs_f32(network.keepalive_interval),
    );

    let game_name = if settings.name_named {
        settings.name.clone()
    } else {
        profiles::game_name(&place).unwrap_or_else(|| settings.name.clone())
    };

    let options = ServerOptions {
        game_name: game_name.clone(),
        place,
        max_players,
        session_id: settings.session_id.clone(),
        http: settings.http_policy(),
        native,
        restore,
        untrusted,
        rate_limits: settings.rate_limits,
        replication_rate: settings.replication_rate,
        simulation: settings.simulation,
        providers: if untrusted {
            asterune_server_core::default_providers()
        } else {
            asterune_server_core::default_providers()
                .with_native_modules(asterune_server_core::load_native_modules(&root))
        },
        ..hooks.into_options()
    };

    let async_threads = asterune_env::ASYNC_THREADS
        .parse::<usize>()
        .filter(|count| *count > 0)
        .unwrap_or(4);
    let tokio = tokio::runtime::Builder::new_multi_thread()
        .worker_threads(async_threads)
        .enable_all()
        .thread_name("asterune-server-async")
        .build()
        .context("failed to start the async runtime")?;
    let _guard = tokio.enter();

    asterune_server_core::start_physics_workers("asterune-server-physics");

    let transport = tokio.block_on(bind_udp(
        settings.listen.clone(),
        settings.web.clone(),
        timing,
        &options,
    ))?;
    let listening = transport.local_addr();
    if let Some(address) = transport.web_addr() {
        let encrypted = settings
            .web
            .as_ref()
            .is_some_and(|web| web.certificate.is_some());
        tracing::info!(%address, encrypted, "Web pages can connect");
    }

    let mut server = Server::start(options, Box::new(transport))?;
    let admin = settings.admin_token.clone().map(|token| status::Admin {
        token,
        control: server.control(),
    });
    let status = status::serve(
        settings.status_listen.as_deref(),
        server.metrics().clone(),
        admin,
    )?;

    tracing::info!(
        game = %game_name,
        profile = %settings.profile.id,
        place = settings.place.as_deref().unwrap_or("<start place>"),
        listen = %listening,
        max_players,
        replication_hz = settings.replication_rate.unwrap_or(network.replication_rate),
        timeout_s = network.connection_timeout,
        session = settings.session_id.as_deref().unwrap_or("<none>"),
        "Server listening"
    );

    let stopping = install_signals()?;
    let idle_shutdown = settings
        .profile
        .idle_shutdown_seconds
        .map(Duration::from_secs);
    let mut empty_since: Option<Instant> = Some(Instant::now());
    let mut snapshot_checked = Instant::now();

    loop {
        server.wait(IDLE_WAIT);
        if !server.poll() {
            return Err(SessionFailed("the session ended".to_owned()).into());
        }
        status.set_players(server.player_count());

        if let Some(path) = &snapshot_request
            && snapshot_checked.elapsed() >= SNAPSHOT_CHECK
        {
            snapshot_checked = Instant::now();
            let request = path.with_extension("request");
            if request.exists() {
                let _ = std::fs::remove_file(&request);
                let snapshot = server.snapshot(CLOSE_PATIENCE)?;
                let partial = path.with_extension("partial");
                std::fs::write(&partial, snapshot)
                    .and_then(|()| std::fs::rename(&partial, path))
                    .with_context(|| format!("failed to write the snapshot {}", path.display()))?;
                tracing::info!("Snapshot written; stopping for the rebuilt game");
                break;
            }
        }

        if stopping.load(std::sync::atomic::Ordering::Relaxed) || server.stop_requested() {
            tracing::info!(
                players = server.player_count(),
                "Stop requested; not accepting new players"
            );
            break;
        }

        if let Some(patience) = idle_shutdown {
            if server.player_count() == 0 {
                let since = *empty_since.get_or_insert_with(Instant::now);
                if since.elapsed() >= patience {
                    tracing::info!(
                        seconds = patience.as_secs(),
                        "Stopping: session idle with no players"
                    );
                    break;
                }
            } else {
                empty_since = None;
            }
        }
    }

    status.set_ready(false);
    server.shutdown(CLOSE_PATIENCE)?;
    tracing::info!("Server stopped");
    asterune_log::finish();
    Ok(())
}

fn install_signals() -> Result<std::sync::Arc<std::sync::atomic::AtomicBool>> {
    let stopping = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
    let flag = std::sync::Arc::clone(&stopping);
    tokio::spawn(async move {
        #[cfg(unix)]
        {
            let mut term = match tokio::signal::unix::signal(
                tokio::signal::unix::SignalKind::terminate(),
            ) {
                Ok(term) => term,
                Err(error) => {
                    tracing::warn!(%error, "Cannot install SIGTERM handler; Ctrl-C still stops the server");
                    let _ = tokio::signal::ctrl_c().await;
                    flag.store(true, std::sync::atomic::Ordering::Relaxed);
                    return;
                }
            };
            tokio::select! {
                _ = term.recv() => {}
                _ = tokio::signal::ctrl_c() => {}
            }
        }
        #[cfg(not(unix))]
        {
            let _ = tokio::signal::ctrl_c().await;
        }
        flag.store(true, std::sync::atomic::Ordering::Relaxed);
    });
    Ok(stopping)
}

fn install_logging(json: bool, directory: Option<std::path::PathBuf>) {
    let filter = std::env::var("RUST_LOG")
        .ok()
        .filter(|spec| asterune_log::filter::is_valid(spec));
    asterune_log::init(asterune_log::Config {
        program: "server".into(),
        product: format!("asterune-server {}", asterune_version::VERSION),
        directory,
        header: Vec::new(),
        filter,
        console: if json {
            asterune_log::Console::Json
        } else {
            asterune_log::Console::Auto
        },
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    use asterune_game_protocol::{
        ConnectRequest, HANDSHAKE_PUBLIC_KEY_BYTES, PROTOCOL_VERSION, ProtocolCapabilities,
        ServerMessage, decode,
    };
    use asterune_net::{ClientEvent, ClientTransport};
    use asterune_net_udp::{Connect, UdpClient};

    fn connect(endpoint: &str, token: &str) -> UdpClient {
        UdpClient::connect(Connect {
            endpoint: endpoint.into(),
            request: ConnectRequest {
                protocol_version: PROTOCOL_VERSION,
                capabilities: ProtocolCapabilities::CURRENT,
                join_token: token.into(),
                join_payload: Default::default(),
                client_public_key: [0; HANDSHAKE_PUBLIC_KEY_BYTES],
                binding_session: None,
                binding_proof: None,
                local_blobs: None,
                blob_cache: false,
            },
            binding: None,
            timing: Timing::default(),
        })
        .unwrap()
    }

    #[tokio::test]
    async fn plugin_sees_authorized_identity() {
        use crate::core::{
            Admission, JoinAttempt, JoinedPlayer, PluginContext, Refusal, TokenAuthority,
        };
        use std::pin::Pin;
        use std::sync::{Arc, mpsc};

        struct Authority;
        impl TokenAuthority for Authority {
            fn authorize(
                &self,
                token: String,
                _: Option<String>,
                _: std::net::SocketAddr,
            ) -> Pin<Box<dyn Future<Output = Result<Admission, Refusal>> + Send>> {
                Box::pin(async move {
                    if token != "ticket" {
                        return Err(Refusal::new("invalid", "Unknown ticket"));
                    }
                    Ok(Admission {
                        player: JoinedPlayer {
                            player_id: 42,
                            username: "Alice".into(),
                            join_payload: core::RemoteValue::Number(91.0),
                            ..Default::default()
                        },
                        accept_key: None,
                    })
                })
            }
        }

        struct Observe(mpsc::Sender<JoinAttempt>);
        impl ServerPlugin for Observe {
            fn admit(
                &mut self,
                attempt: &JoinAttempt,
                _: &mut PluginContext<'_>,
            ) -> Result<(), Refusal> {
                self.0.send(attempt.clone()).unwrap();
                Ok(())
            }
        }

        let (tx, rx) = mpsc::channel();
        let options = ServerHooks {
            join: core::JoinPolicy::Token(Arc::new(Authority)),
            plugins: vec![Box::new(Observe(tx))],
        }
        .into_options();
        let transport = bind_udp("127.0.0.1:0".into(), None, Timing::default(), &options)
            .await
            .unwrap();
        let endpoint = transport.local_addr().to_string();
        let mut server = Server::start(options, Box::new(transport)).unwrap();
        let _client = connect(&endpoint, "ticket");
        let deadline = Instant::now() + Duration::from_secs(5);
        let attempt = loop {
            assert!(server.poll());
            if let Ok(attempt) = rx.try_recv() {
                break attempt;
            }
            assert!(Instant::now() < deadline, "no admission attempt");
            tokio::time::sleep(Duration::from_millis(2)).await;
        };
        assert_eq!(attempt.player_id, 42);
        assert_eq!(attempt.username, "Alice");
        assert_eq!(attempt.join_payload, core::RemoteValue::Number(91.0));
        let ip = Some(std::net::IpAddr::V4(std::net::Ipv4Addr::LOCALHOST));
        assert_eq!(attempt.ip, ip);
        while server.player_count() == 0 {
            assert!(server.poll());
            assert!(Instant::now() < deadline);
            tokio::time::sleep(Duration::from_millis(2)).await;
        }
        let entry = &server.players()[0];
        assert_eq!(entry.ip, ip);
        let mut reply = server.control().players();
        let players = loop {
            assert!(server.poll());
            if let Some(answer) = reply.try_take() {
                break answer.unwrap();
            }
            assert!(Instant::now() < deadline);
            tokio::time::sleep(Duration::from_millis(2)).await;
        };
        assert_eq!(players[0].connection_id, entry.connection_id);
        assert_eq!(players[0].ip, ip);
        assert_eq!(players[0].address, attempt.address);
        server.shutdown(Duration::from_secs(5)).unwrap();
    }

    #[tokio::test]
    async fn udp_admits_players_after_limit_increase() {
        let options = ServerOptions {
            max_players: 1,
            ..Default::default()
        };
        let transport = bind_udp("127.0.0.1:0".into(), None, Timing::default(), &options)
            .await
            .unwrap();
        let endpoint = transport.local_addr().to_string();
        let mut server = Server::start(options, Box::new(transport)).unwrap();
        let mut clients = Vec::new();
        for name in ["Alice", "Bob"] {
            let client = connect(&endpoint, name);
            let deadline = Instant::now() + Duration::from_secs(5);
            loop {
                assert!(server.poll());
                match client.poll() {
                    Some(ClientEvent::Disconnected { reason }) => panic!("{name}: {reason}"),
                    Some(ClientEvent::Payload(bytes))
                        if matches!(decode(&bytes), Ok(ServerMessage::JoinDataPage { .. })) =>
                    {
                        break;
                    }
                    _ => {}
                }
                assert!(Instant::now() < deadline, "{name} never joined");
                tokio::time::sleep(Duration::from_millis(2)).await;
            }
            clients.push(client);
            if name == "Alice" {
                let reply = server.control().set_max_players(2);
                assert!(server.poll());
                reply.wait().await.unwrap();
            }
        }
        assert_eq!(server.player_count(), 2);
        server.shutdown(Duration::from_secs(5)).unwrap();
    }
}
