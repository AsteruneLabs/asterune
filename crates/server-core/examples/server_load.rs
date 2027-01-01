use std::time::{Duration, Instant};

use asterune_game_protocol::{ServerMessage, decode};
use asterune_net::{ClientEvent, ClientTransport};
use asterune_net_loopback::LoopbackServer;
use asterune_server_core::{JoinedPlayer, PlaceSource, Server, ServerOptions};

fn argument(name: &str, default: u64) -> u64 {
    let mut args = std::env::args().skip(1);
    while let Some(arg) = args.next() {
        if arg == name {
            return args
                .next()
                .and_then(|value| value.parse().ok())
                .unwrap_or(default);
        }
    }
    default
}

fn run(
    server: &mut Server,
    clients: &[asterune_net_loopback::LoopbackClient],
    for_how_long: Duration,
    received: &mut u64,
) {
    let until = Instant::now() + for_how_long;
    while Instant::now() < until {
        server.wait(Duration::from_millis(5));
        server.poll();
        for client in clients {
            while let Some(event) = client.poll() {
                if let ClientEvent::Payload(bytes) = event {
                    *received += bytes.len() as u64;
                }
            }
        }
    }
}

fn main() {
    let bodies = argument("--bodies", 2000);
    let players = argument("--players", 16);
    let seconds = argument("--seconds", 5);
    let root = std::env::temp_dir().join(format!("server-load-{}", std::process::id()));
    std::fs::create_dir_all(&root).unwrap();
    let script = root.join("game.astra");
    std::fs::write(
        &script,
        format!(
            r#"
            local floor = Object.block()
            floor:GetComponent(Geometry).Size = Vector3.new(512, 1, 512)
            floor.Position = Vector3.new(0, -0.5, 0)
            floor:RemoveComponent(RigidBody)
            floor.Parent = world
            local blocks = {{}}
            for i = 1, {bodies} do
                local block = Object.block({{ Parent = world }})
                block.Position = Vector3.new((i % 40) * 3 - 60, 2 + math.floor(i / 1600) * 3, math.floor((i % 1600) / 40) * 3 - 60)
                blocks[i] = block
            end
            -- Kept moving: a block at rest costs the server next to nothing.
            local Time = game:GetService("Time")
            local steps = 0
            Time.Update:Connect(function()
                steps += 1
                if steps % 8 ~= 0 then return end
                for i = 1 + steps % 7, #blocks, 7 do
                    local body = blocks[i]:GetComponent(RigidBody)
                    if body and math.random() < 0.3 then
                        body.LinearVelocity = Vector3.new(math.random(-4, 4), 6, math.random(-4, 4))
                    end
                end
            end)
            "#
        ),
    )
    .unwrap();

    let transport = LoopbackServer::new();
    let listener = transport.listener();
    let mut server = Server::start(
        ServerOptions {
            place: PlaceSource {
                script_path: Some(script.display().to_string()),
                ..PlaceSource::default()
            },
            max_players: players as usize + 1,
            ..ServerOptions::default()
        },
        Box::new(transport),
    )
    .expect("the server starts");

    let clients: Vec<_> = (0..players)
        .map(|index| {
            let player = JoinedPlayer::open(&format!("Bot{index}"), Default::default());
            listener.connect(asterune_game_protocol::encode(&player).unwrap(), Vec::new())
        })
        .collect();
    let joined = Instant::now();
    let mut ready = vec![false; clients.len()];
    while ready.contains(&false) {
        assert!(
            joined.elapsed() < Duration::from_secs(30),
            "the bots never all joined"
        );
        server.wait(Duration::from_millis(5));
        server.poll();
        for (client, ready) in clients.iter().zip(&mut ready) {
            while let Some(event) = client.poll() {
                if let ClientEvent::Payload(bytes) = event
                    && matches!(
                        decode::<ServerMessage>(&bytes),
                        Ok(ServerMessage::Replicated { .. })
                    )
                {
                    *ready = true;
                }
            }
        }
    }

    let mut received = 0u64;
    run(&mut server, &clients, Duration::from_secs(1), &mut received);
    let before = server.metrics().json();
    let warmup_max = server
        .metrics()
        .tick_max_ns
        .swap(0, std::sync::atomic::Ordering::Relaxed);
    received = 0;
    let started = Instant::now();
    run(
        &mut server,
        &clients,
        Duration::from_secs(seconds),
        &mut received,
    );
    let elapsed = started.elapsed().as_secs_f64();
    let after = server.metrics().json();

    let delta = |key: &str| after[key].as_u64().unwrap_or(0) - before[key].as_u64().unwrap_or(0);
    let ticks = delta("ticks").max(1);
    println!("{bodies} server-simulated blocks, {players} receive-only clients, {seconds} s");
    println!("join and warm-up peak {:.3} ms", warmup_max as f64 / 1e6);
    println!(
        "tick: mean {:.3} ms, worst {:.3} ms, over budget {}",
        delta("tickTotalNs") as f64 / ticks as f64 / 1e6,
        after["tickMaxNs"].as_u64().unwrap_or(0) as f64 / 1e6,
        delta("tickOverBudget"),
    );
    for (phase, total) in after["phaseNs"].as_object().unwrap() {
        let total = total.as_u64().unwrap_or(0) - before["phaseNs"][phase].as_u64().unwrap_or(0);
        println!(
            "  {phase:<12} {:.3} ms/tick",
            total as f64 / ticks as f64 / 1e6
        );
    }
    let mut systems: Vec<(String, f64)> = after["systemNs"]
        .as_object()
        .unwrap()
        .iter()
        .map(|(label, total)| {
            let total =
                total.as_u64().unwrap_or(0) - before["systemNs"][label].as_u64().unwrap_or(0);
            (label.clone(), total as f64 / ticks as f64 / 1e6)
        })
        .collect();
    systems.sort_by(|a, b| b.1.total_cmp(&a.1));
    println!("costliest systems:");
    for (label, ms) in systems.iter().take(8) {
        println!("  {label:<28} {ms:.3} ms/tick");
    }
    println!(
        "sent to clients: {:.1} KB/s per player",
        received as f64 / elapsed / 1024.0 / players.max(1) as f64
    );
    println!("replicated bodies: {}", after["replicatedParts"]);
    server.shutdown(Duration::from_secs(5)).unwrap();
    let _ = std::fs::remove_dir_all(root);
}
