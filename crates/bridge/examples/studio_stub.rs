use std::collections::BTreeMap;
use std::sync::Arc;
use std::time::{Duration, Instant};

use asterune_bridge::host::{Host, HostConfig, HostEvent, RunRequest, RunSink, Source};
use asterune_bridge::wire::Stream;

struct Print;

impl RunSink for Print {
    fn line(&mut self, stream: Stream, text: &str) {
        let tag = if stream == Stream::Err { "err" } else { "out" };
        println!("[game {tag}] {text}");
    }

    fn ended(&mut self, reason: Option<String>) {
        println!(
            "[game] ended: {}",
            reason.unwrap_or_else(|| "by itself".into())
        );
    }
}

fn main() -> anyhow::Result<()> {
    let mut args = std::env::args().skip(1);
    let game = std::path::PathBuf::from(args.next().expect("a place or game to play"));
    let seconds: u64 = args.next().and_then(|s| s.parse().ok()).unwrap_or(60);
    let again: Option<u64> = args.next().and_then(|s| s.parse().ok());
    let pairings = std::env::temp_dir().join("asterune-studio-stub-pairings.json");
    let mut config = HostConfig::local("studio-stub", "Studio stub", pairings);
    if let Some(port) = asterune_env::BRIDGE_PORT.parse::<u16>() {
        config.bind.set_port(port);
    }
    let host = Host::start(config)?;
    println!("listening on {}", host.address());
    println!("PAIRING CODE {}", host.open_pairing());
    let deadline = Instant::now() + Duration::from_secs(seconds);
    let mut run: Option<(String, Instant)> = None;
    let mut shot = false;
    while Instant::now() < deadline {
        host.wait_event(Duration::from_millis(200));
        for event in host.drain_events() {
            match event {
                HostEvent::DevicesChanged => {}
                HostEvent::Screenshot {
                    png, width, height, ..
                } => {
                    let path = std::env::temp_dir().join("asterune-stub-screenshot.png");
                    std::fs::write(&path, png)?;
                    println!("screenshot {width}x{height} saved to {}", path.display());
                }
                other => println!("event: {other:?}"),
            }
        }
        let replace = match (&run, again) {
            (Some((_, started)), Some(again)) if started.elapsed() > Duration::from_secs(again) => {
                println!("running again");
                true
            }
            _ => false,
        };
        if replace {
            run = None;
            shot = true;
        }
        if run.is_none()
            && let Some(device) = host.devices().into_iter().find(|device| device.connected)
        {
            println!("device connected: {} ({:?})", device.info.name, device.via);
            let extension = game.extension().and_then(|e| e.to_str()).unwrap_or("astx");
            let file = format!("game.{extension}");
            let bytes = std::fs::read(&game)?;
            let mut env = BTreeMap::new();
            env.insert(
                asterune_env::LOG_PIPE.name().to_owned(),
                "stubtoken".to_owned(),
            );
            let id = host.run(
                &device.id,
                RunRequest {
                    name: game.file_stem().unwrap().to_string_lossy().into_owned(),
                    files: vec![(file.clone(), Source::Bytes(Arc::new(bytes)))],
                    game: file,
                    assets: None,
                    place: None,
                    connect: None,
                    env,
                    orientation: "landscape".into(),
                    keep_data: false,
                    untrusted: false,
                },
                Box::new(Print),
            )?;
            println!("run {id} offered");
            run = Some((id, Instant::now()));
        }
        if let Some((id, started)) = &run
            && !shot
            && started.elapsed() > Duration::from_secs(20)
        {
            shot = true;
            match host.screenshot(id) {
                Ok(_) => println!("asked for a screenshot"),
                Err(error) => println!("no screenshot: {error:#}"),
            }
        }
        if let Some(device) = host.devices().first()
            && let Some(view) = &device.run
        {
            let _ = view;
        }
    }
    if let Some((id, _)) = run {
        host.stop(&id);
        std::thread::sleep(Duration::from_secs(2));
        println!(
            "stats at the end: {:?}",
            host.devices().first().map(|d| d.stats.clone())
        );
    }
    Ok(())
}
