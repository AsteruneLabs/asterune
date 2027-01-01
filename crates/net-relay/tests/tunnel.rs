use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use asterune_game_protocol::{
    ConnectAccept, ConnectRequest, HANDSHAKE_PUBLIC_KEY_BYTES, PROTOCOL_VERSION,
    ProtocolCapabilities,
};
use asterune_net::{
    ClientEvent, ClientTransport, Delivery, Lane, PeerId, ServerEvent, ServerTransport,
};
use asterune_net_relay::{HostTunnel, PlayerTunnel};
use asterune_net_udp::{
    Accepted, Connect, JoinAuthority, OpenToAll, ServerConfig, UdpClient, UdpServer,
};

fn request(token: &str) -> ConnectRequest {
    ConnectRequest {
        protocol_version: PROTOCOL_VERSION,
        capabilities: ProtocolCapabilities::CURRENT,
        join_token: token.to_owned(),
        join_payload: Default::default(),
        client_public_key: [0u8; HANDSHAKE_PUBLIC_KEY_BYTES],
        binding_session: None,
        binding_proof: None,
        local_blobs: None,
        blob_cache: false,
    }
}

fn open_server() -> Arc<dyn JoinAuthority> {
    Arc::new(OpenToAll(|request: &ConnectRequest, _from| Accepted {
        accept: ConnectAccept {
            player_id: request.join_token.len() as i64,
            tick_rate: asterune_game_protocol::SERVER_TICK_RATE as u16,
            capabilities: ProtocolCapabilities::CURRENT,
            server_public_key: [0u8; HANDSHAKE_PUBLIC_KEY_BYTES],
            accept_proof: None,
        },
        accept_key: None,
        identity: request.join_token.as_bytes().to_vec(),
    }))
}

fn relay(mut host: HostTunnel, players: Vec<PlayerTunnel>, lose: Option<usize>) -> Arc<AtomicBool> {
    let running = Arc::new(AtomicBool::new(true));
    let going = Arc::clone(&running);
    std::thread::spawn(move || {
        let mut count = 0usize;
        let mut lost = |_: &[u8]| {
            count += 1;
            lose.is_some_and(|every| count.is_multiple_of(every))
        };
        while going.load(Ordering::Relaxed) {
            for (index, player) in players.iter().enumerate() {
                for datagram in player.take() {
                    if !lost(&datagram) {
                        host.deliver(index as u64 + 1, &datagram).unwrap();
                    }
                }
            }
            for (peer, datagram) in host.take() {
                if !lost(&datagram) {
                    players[peer as usize - 1].deliver(&datagram).unwrap();
                }
            }
            std::thread::sleep(Duration::from_millis(1));
        }
    });
    running
}

async fn poll_until<T>(mut f: impl FnMut() -> Option<T>) -> T {
    for _ in 0..2_000 {
        if let Some(value) = f() {
            return value;
        }
        tokio::time::sleep(Duration::from_millis(5)).await;
    }
    panic!("nothing arrived in ten seconds");
}

async fn server() -> UdpServer {
    let config = ServerConfig {
        bind: "127.0.0.1:0".into(),
        ..ServerConfig::default()
    };
    UdpServer::bind(config, open_server()).await.unwrap()
}

async fn connect(endpoint: String, name: &'static str) -> UdpClient {
    let client = tokio::task::spawn_blocking(move || {
        UdpClient::connect(Connect {
            endpoint,
            request: request(name),
            binding: None,
            timing: Default::default(),
        })
    })
    .await
    .unwrap()
    .unwrap();
    let connected = poll_until(|| client.poll()).await;
    assert!(
        matches!(connected, ClientEvent::Connected { .. }),
        "{connected:?}"
    );
    client
}

async fn joined(server: &mut UdpServer) -> (PeerId, Vec<u8>) {
    match poll_until(|| server.poll()).await {
        ServerEvent::Connected { peer, hello } => (peer, hello),
        other => panic!("not a join: {other:?}"),
    }
}

async fn payloads_from(server: &mut UdpServer, count: usize) -> Vec<(PeerId, Vec<u8>)> {
    let mut out = Vec::new();
    while out.len() < count {
        if let ServerEvent::Payload { peer, bytes } = poll_until(|| server.poll()).await {
            out.push((peer, bytes));
        }
    }
    out
}

async fn payloads_to(client: &UdpClient, count: usize) -> Vec<Vec<u8>> {
    let mut out = Vec::new();
    while out.len() < count {
        if let ClientEvent::Payload(bytes) = poll_until(|| client.poll()).await {
            out.push(bytes);
        }
    }
    out
}

#[tokio::test(flavor = "multi_thread")]
async fn playtest_session_uses_relay_tunnel() {
    let mut server = server().await;
    let host = HostTunnel::new(server.local_addr());
    let player = PlayerTunnel::open().unwrap();
    let endpoint = player.endpoint().to_string();
    let running = relay(host, vec![player], None);

    let client = connect(endpoint, "ana").await;
    let (peer, hello) = joined(&mut server).await;
    assert_eq!(hello, b"ana");
    assert!(server.peer_address(peer).unwrap().starts_with("127.0.0.1:"));

    client
        .send(b"jump", Delivery::ReliableOrdered(Lane::GAMEPLAY))
        .unwrap();
    assert_eq!(
        payloads_from(&mut server, 1).await,
        vec![(peer, b"jump".to_vec())]
    );
    server
        .send(peer, b"landed", Delivery::ReliableOrdered(Lane::GAMEPLAY))
        .unwrap();
    assert_eq!(payloads_to(&client, 1).await, vec![b"landed".to_vec()]);
    running.store(false, Ordering::Relaxed);
}

#[tokio::test(flavor = "multi_thread")]
async fn tunnel_distinguishes_players() {
    let mut server = server().await;
    let host = HostTunnel::new(server.local_addr());
    let (ana, bea) = (PlayerTunnel::open().unwrap(), PlayerTunnel::open().unwrap());
    let (to_ana, to_bea) = (ana.endpoint().to_string(), bea.endpoint().to_string());
    let running = relay(host, vec![ana, bea], None);

    let ana = connect(to_ana, "ana").await;
    let first = joined(&mut server).await;
    let bea = connect(to_bea, "bea").await;
    let second = joined(&mut server).await;
    let (ana_peer, bea_peer) = match (first.1.as_slice(), second.1.as_slice()) {
        (b"ana", b"bea") => (first.0, second.0),
        _ => panic!("joins: {first:?} {second:?}"),
    };
    assert_ne!(ana_peer, bea_peer);

    bea.send(b"from bea", Delivery::ReliableOrdered(Lane::GAMEPLAY))
        .unwrap();
    assert_eq!(
        payloads_from(&mut server, 1).await,
        vec![(bea_peer, b"from bea".to_vec())]
    );
    server
        .send(
            ana_peer,
            b"to ana",
            Delivery::ReliableOrdered(Lane::GAMEPLAY),
        )
        .unwrap();
    assert_eq!(payloads_to(&ana, 1).await, vec![b"to ana".to_vec()]);
    tokio::time::sleep(Duration::from_millis(100)).await;
    assert!(
        std::iter::from_fn(|| bea.poll()).all(|event| !matches!(event, ClientEvent::Payload(_))),
        "Ana's message is hers alone"
    );
    running.store(false, Ordering::Relaxed);
}

#[tokio::test(flavor = "multi_thread")]
async fn relay_retransmits_lost_frames() {
    let mut server = server().await;
    let host = HostTunnel::new(server.local_addr());
    let player = PlayerTunnel::open().unwrap();
    let endpoint = player.endpoint().to_string();
    let running = relay(host, vec![player], Some(7));

    let client = connect(endpoint, "ana").await;
    let (peer, _) = joined(&mut server).await;
    for index in 0..60u8 {
        client
            .send(&[index], Delivery::ReliableOrdered(Lane::GAMEPLAY))
            .unwrap();
    }
    let got: Vec<Vec<u8>> = payloads_from(&mut server, 60)
        .await
        .into_iter()
        .map(|(_, bytes)| bytes)
        .collect();
    let sent: Vec<Vec<u8>> = (0..60u8).map(|index| vec![index]).collect();
    assert_eq!(got, sent, "all of them, in order");
    server
        .send(peer, b"done", Delivery::ReliableOrdered(Lane::GAMEPLAY))
        .unwrap();
    assert_eq!(payloads_to(&client, 1).await, vec![b"done".to_vec()]);
    running.store(false, Ordering::Relaxed);
}
