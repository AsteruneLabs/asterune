use std::collections::HashSet;
use std::time::{Duration, Instant};

use asterune_game_protocol::{ServerMessage, decode, encode};
use asterune_net::{ClientEvent, ClientTransport};
use asterune_net_loopback::LoopbackServer;
use asterune_server_core::{JoinedPlayer, PlaceSource, Server, ServerOptions};

const VEHICLE: &str = include_str!("../../game-core/examples/objects_vehicle.astra");

const EXPECTED: usize = 1 + 16 * (1 + 8 + 8 + 4);

fn spatial_ids(message: &ServerMessage, into: &mut HashSet<u64>) {
    if let ServerMessage::Instances { updates, .. } = message {
        for update in updates {
            if let asterune_game_protocol::InstanceUpdate::Create { id, .. } = update {
                into.insert(*id);
            }
        }
    }
}

fn main() {
    let root = std::env::temp_dir().join(format!("vehicle-join-{}", std::process::id()));
    std::fs::create_dir_all(&root).unwrap();
    let script = root.join("game.astra");
    std::fs::write(&script, VEHICLE).unwrap();
    let mut samples = Vec::new();
    for _ in 0..5 {
        let transport = LoopbackServer::new();
        let listener = transport.listener();
        let mut server = Server::start(
            ServerOptions {
                place: PlaceSource {
                    script_path: Some(script.display().to_string()),
                    ..PlaceSource::default()
                },
                max_players: 4,
                ..ServerOptions::default()
            },
            Box::new(transport),
        )
        .expect("the server starts");
        let settle = Instant::now() + Duration::from_millis(500);
        while Instant::now() < settle {
            assert!(server.poll());
            std::thread::sleep(Duration::from_millis(1));
        }
        let player = JoinedPlayer::open("Bench", Default::default());
        let started = Instant::now();
        let client = listener.connect(encode(&player).unwrap(), Vec::new());
        let mut seen = HashSet::new();
        let mut bytes = 0usize;
        let mut joined = None;
        let mut after = 0usize;
        let deadline = started + Duration::from_secs(20);
        while Instant::now() < deadline {
            assert!(server.poll(), "the session ended early");
            while let Some(event) = client.poll() {
                let ClientEvent::Payload(payload) = event else {
                    continue;
                };
                if joined.is_some() {
                    after += payload.len();
                    continue;
                }
                bytes += payload.len();
                if let Ok(message) = decode::<ServerMessage>(&payload) {
                    spatial_ids(&message, &mut seen);
                }
            }
            if joined.is_none() && seen.len() >= EXPECTED {
                joined = Some((started.elapsed(), bytes));
            }
            if let Some((at, _)) = joined
                && started.elapsed() > at + Duration::from_secs(1)
            {
                break;
            }
            std::thread::sleep(Duration::from_millis(1));
        }
        let (at, bytes) = joined.unwrap_or_else(|| {
            panic!(
                "the client saw {} of {EXPECTED} spatial instances",
                seen.len()
            )
        });
        samples.push((at.as_secs_f64() * 1000.0, bytes, after));
        drop(client);
        server.shutdown(Duration::from_secs(5)).unwrap();
    }
    std::fs::remove_dir_all(&root).ok();
    samples.sort_by(|a, b| a.0.total_cmp(&b.0));
    let (latency, bytes, after) = samples[samples.len() / 2];
    println!(
        "{}",
        serde_json::json!({
            "fixture": "vehicle: 16 cars, each a chassis + roof + sensor bumper + seat + 4 hinged wheels",
            "spatial_instances": EXPECTED,
            "join_ms_median": latency,
            "join_bytes": bytes,
            "following_second_bytes": after,
            "samples": samples,
        })
    );
}
