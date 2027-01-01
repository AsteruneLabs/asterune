use asterune_platform::time::Duration;
use std::net::SocketAddr;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use anyhow::{Context, Result, anyhow};
use asterune_net_udp::{ServerConfig, Timing, UdpServer};
use asterune_server_core::{MAX_PLAYERS, PlaceSource, Server, ServerOptions, profiles};

const CLOSE_PATIENCE: Duration = Duration::from_secs(2);

pub(crate) struct HostedServer {
    stop: Arc<AtomicBool>,
    thread: Option<asterune_platform::thread::JoinHandle<()>>,
    pub(crate) listening: SocketAddr,
}

impl HostedServer {
    pub(crate) fn start(
        place: PlaceSource,
        port: u16,
        native: Option<asterune_game_core::native::Install>,
    ) -> Result<Self> {
        let network = profiles::network_settings(&place);
        let options = ServerOptions {
            game_name: profiles::game_name(&place).unwrap_or_else(|| "Asterune Game".to_owned()),
            max_players: usize::from(network.max_players_default).clamp(1, MAX_PLAYERS),
            place,
            native,
            ..ServerOptions::default()
        };
        let timing = Timing::sane(
            Duration::from_secs_f32(network.connection_timeout),
            Duration::from_secs_f32(network.keepalive_interval),
        );
        let stop = Arc::new(AtomicBool::new(false));
        let (ready_tx, ready_rx) = std::sync::mpsc::sync_channel::<Result<SocketAddr>>(1);
        let stopping = Arc::clone(&stop);
        let thread = asterune_platform::thread::Builder::new()
            .name("asterune-hosted-server".into())
            .spawn(move || serve(options, port, timing, &stopping, &ready_tx))
            .context("failed to start the hosted server's thread")?;
        let listening = ready_rx
            .recv()
            .map_err(|_| anyhow!("the hosted server stopped before it listened"))??;
        tracing::info!(%listening, "Hosting the game: others join at this machine's address");
        Ok(Self {
            stop,
            thread: Some(thread),
            listening,
        })
    }

    pub(crate) fn port(&self) -> u16 {
        self.listening.port()
    }

    pub(crate) fn local_endpoint(&self) -> String {
        format!("127.0.0.1:{}", self.listening.port())
    }
}

impl Drop for HostedServer {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
    }
}

fn serve(
    options: ServerOptions,
    port: u16,
    timing: Timing,
    stop: &AtomicBool,
    ready: &std::sync::mpsc::SyncSender<Result<SocketAddr>>,
) {
    let started = (|| -> Result<(tokio::runtime::Runtime, Server, SocketAddr)> {
        let tokio = tokio::runtime::Builder::new_multi_thread()
            .worker_threads(2)
            .enable_all()
            .thread_name("asterune-hosted-async")
            .build()
            .context("failed to start the hosted server's async runtime")?;
        let transport = {
            let _guard = tokio.enter();
            tokio
                .block_on(UdpServer::bind(
                    ServerConfig {
                        bind: format!("0.0.0.0:{port}"),
                        max_sessions: MAX_PLAYERS + 1,
                        timing,
                        ..ServerConfig::default()
                    },
                    asterune_server_core::udp_authority(options.join.clone()),
                ))
                .with_context(|| format!("cannot listen on port {port}"))?
        };
        let listening = transport.local_addr();
        let server = {
            let _guard = tokio.enter();
            Server::start(options, Box::new(transport))?
        };
        Ok((tokio, server, listening))
    })();
    let (tokio, mut server, listening) = match started {
        Ok(started) => started,
        Err(error) => {
            let _ = ready.send(Err(error));
            return;
        }
    };
    let _guard = tokio.enter();
    let _ = ready.send(Ok(listening));
    while !stop.load(Ordering::Relaxed) {
        server.wait(Duration::from_millis(20));
        if !server.poll() {
            tracing::error!("The hosted server's session ended");
            return;
        }
    }
    if let Err(error) = server.shutdown(CLOSE_PATIENCE) {
        tracing::warn!("Hosted server shutdown failed: {error:#}");
    }
}

#[cfg(test)]
mod tests {
    use asterune_platform::time::{Duration, Instant};

    use asterune_game_protocol::{
        ConnectRequest, HANDSHAKE_PUBLIC_KEY_BYTES, PROTOCOL_VERSION, ProtocolCapabilities,
        ServerMessage, decode,
    };
    use asterune_net::{ClientEvent, ClientTransport};
    use asterune_net_udp::{Connect, Timing, UdpClient};

    use super::{HostedServer, PlaceSource};

    fn packed_game() -> Vec<u8> {
        let root = std::env::temp_dir().join(format!("asterune-host-{}", std::process::id()));
        let write = |path: &str, text: &str| {
            let path = root.join(path);
            asterune_platform::fs::create_dir_all(path.parent().unwrap()).unwrap();
            asterune_platform::fs::write(path, text).unwrap();
        };
        write(
            asterune_game_core::game::MANIFEST_FILE,
            r#"{ "format": 1, "projectId": "8c4f3a2e-0f5e-4f7e-9a51-2b0d6a1c3e77", "name": "Hosted", "start": "lobby" }"#,
        );
        write("scenes/lobby/scene.json", r#"{ "class": "Folder" }"#);
        write("scenes/lobby/Lobby.server.astra", "print('hosted lobby')");
        let bytes = asterune_game_core::game::pack_game(&root).unwrap();
        asterune_platform::fs::remove_dir_all(root).unwrap();
        bytes
    }

    #[test]
    fn hosted_game_admits_player() {
        let hosted = HostedServer::start(
            PlaceSource {
                bundle_bytes: Some(packed_game().into()),
                ..PlaceSource::default()
            },
            0,
            None,
        )
        .unwrap();
        assert_ne!(hosted.listening.port(), 0, "a free port is chosen");
        let tokio = tokio::runtime::Builder::new_multi_thread()
            .worker_threads(1)
            .enable_all()
            .build()
            .unwrap();
        let _guard = tokio.enter();
        let client = UdpClient::connect(Connect {
            endpoint: hosted.local_endpoint(),
            request: ConnectRequest {
                protocol_version: PROTOCOL_VERSION,
                capabilities: ProtocolCapabilities::CURRENT,
                join_token: "Guest".into(),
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
        .unwrap();
        let deadline = Instant::now() + Duration::from_secs(10);
        loop {
            match client.poll() {
                Some(ClientEvent::Disconnected { reason }) => panic!("refused: {reason}"),
                Some(ClientEvent::Payload(bytes))
                    if matches!(decode(&bytes), Ok(ServerMessage::JoinDataPage { .. })) =>
                {
                    break;
                }
                Some(_) => {}
                None => asterune_platform::thread::sleep(Duration::from_millis(2)),
            }
            assert!(
                Instant::now() < deadline,
                "the hosted game never sent its join data"
            );
        }
        let stopped = Instant::now();
        drop(hosted);
        assert!(
            stopped.elapsed() < Duration::from_secs(5),
            "the server stops with the player"
        );
    }
}
