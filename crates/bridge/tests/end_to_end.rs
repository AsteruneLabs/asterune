use std::collections::BTreeMap;
use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use asterune_bridge::host::{Host, HostConfig, HostEvent, RunRequest, RunSink, Source};
use asterune_bridge::launch::{Launch, StudioLink};
use asterune_bridge::peer;
use asterune_bridge::peer::{Client, ClientConfig, Command, Event, RunLink};
use asterune_bridge::wire::{self, DeviceInfo, Line, Message, Role, Stream};

fn scratch(name: &str) -> PathBuf {
    asterune_testkit::scratch(&format!("bridge-{name}"))
}

fn host(dir: &std::path::Path) -> Host {
    let mut config = HostConfig::local("studio-1", "Studio on desk", dir.join("pairings.json"));
    config.bind = "127.0.0.1:0".parse().unwrap();
    config.project = "Tower".into();
    Host::start(config).unwrap()
}

fn device(dir: &std::path::Path, id: &str) -> Client {
    Client::start(ClientConfig {
        files: dir.join(id),
        device: DeviceInfo {
            id: id.into(),
            name: format!("Phone {id}"),
            platform: "android".into(),
            ..DeviceInfo::default()
        },
        discover: false,
        beacon_port: 0,
    })
    .unwrap()
}

fn expect<T>(client: &Client, what: &str, mut pick: impl FnMut(&Event) -> Option<T>) -> T {
    let deadline = Instant::now() + Duration::from_secs(10);
    let mut seen = Vec::new();
    while Instant::now() < deadline {
        if let Some(event) = client.next_event(Duration::from_millis(100)) {
            if let Some(found) = pick(&event) {
                return found;
            }
            seen.push(event);
        }
    }
    panic!("no {what}; saw {seen:#?}");
}

fn status(client: &Client, state: &'static str) -> Option<String> {
    expect(client, state, |event| match event {
        Event::Status {
            state: now,
            message,
            ..
        } if now == state => Some(message.clone()),
        _ => None,
    })
}

#[derive(Default)]
struct Collected {
    lines: Vec<(Stream, String)>,
    ended: Option<Option<String>>,
}

struct Sink(Arc<Mutex<Collected>>);

impl RunSink for Sink {
    fn line(&mut self, stream: Stream, text: &str) {
        self.0.lock().unwrap().lines.push((stream, text.to_owned()));
    }

    fn ended(&mut self, reason: Option<String>) {
        self.0.lock().unwrap().ended = Some(reason);
    }
}

fn wait_until(what: &str, mut done: impl FnMut() -> bool) {
    let deadline = Instant::now() + Duration::from_secs(10);
    while Instant::now() < deadline {
        if done() {
            return;
        }
        std::thread::sleep(Duration::from_millis(20));
    }
    panic!("timed out waiting for {what}");
}

fn request(game: &[u8]) -> RunRequest {
    let mut env = BTreeMap::new();
    env.insert(asterune_env::LOG_PIPE.name().to_owned(), "tok".to_owned());
    RunRequest {
        name: "Tower".into(),
        files: vec![
            ("game.astg".into(), Source::Bytes(Arc::new(game.to_vec()))),
            (
                "assets/images/sky.png".into(),
                Source::Bytes(Arc::new(vec![7; 4096])),
            ),
        ],
        game: "game.astg".into(),
        assets: Some("assets".into()),
        place: Some("lobby".into()),
        connect: None,
        env,
        orientation: "landscape".into(),
        keep_data: false,
        untrusted: false,
    }
}

#[test]
fn device_pairs_runs_game_and_unpairs() {
    let dir = scratch("e2e");
    let studio = host(&dir);
    let address = studio.address().to_string();
    let phone = device(&dir, "d1");

    phone.command(Command::Connect {
        address: address.clone(),
        via: None,
        code: None,
    });
    status(&phone, "needsCode");

    phone.command(Command::Pair {
        code: "123456".into(),
    });
    let refused = status(&phone, "needsCode").unwrap_or_default();
    assert!(refused.contains("not pairing"), "{refused}");

    let code = studio.open_pairing();
    let wrong = if code == "111111" { "222222" } else { "111111" };
    phone.command(Command::Pair { code: wrong.into() });
    let refused = status(&phone, "needsCode").unwrap_or_default();
    assert!(
        refused.contains("code") && refused.contains("not"),
        "{refused}"
    );
    wait_until("Studio to count the wrong code", || {
        studio
            .drain_events()
            .iter()
            .any(|event| matches!(event, HostEvent::PairingFailed { .. }))
    });
    phone.command(Command::Pair { code: code.clone() });
    status(&phone, "connected");
    assert!(studio.pairing().is_none(), "a used code is closed");
    assert!(
        studio
            .drain_events()
            .iter()
            .any(|event| matches!(event, HostEvent::Paired { device, .. } if device == "d1"))
    );

    wait_until("the device to show as connected", || {
        studio
            .devices()
            .iter()
            .any(|device| device.id == "d1" && device.connected && device.paired)
    });
    let view = studio
        .devices()
        .into_iter()
        .find(|device| device.id == "d1")
        .unwrap();
    assert_eq!(
        view.via.as_deref(),
        Some("usb"),
        "loopback without an emulator is USB"
    );

    let collected = Arc::new(Mutex::new(Collected::default()));
    let run = studio
        .run("d1", request(b"GAME-1"), Box::new(Sink(collected.clone())))
        .unwrap();
    let launch_file = expect(&phone, "a launch", |event| match event {
        Event::Launch {
            run: launched,
            launch,
            ..
        } if *launched == run => Some(launch.clone()),
        _ => None,
    });
    let launch = Launch::read(std::path::Path::new(&launch_file)).unwrap();
    assert_eq!(std::fs::read(&launch.game).unwrap(), b"GAME-1");
    assert_eq!(
        std::fs::read(launch.assets.as_ref().unwrap().join("images/sky.png")).unwrap(),
        vec![7; 4096]
    );
    assert_eq!(launch.place.as_deref(), Some("lobby"));
    assert_eq!(
        launch
            .env
            .get(asterune_env::LOG_PIPE.name())
            .map(String::as_str),
        Some("tok")
    );
    let link = launch.studio.clone().expect("a run calls back");
    assert_eq!(link.address, address);

    let (game, mut from_studio) = RunLink::connect(&link).unwrap();
    wait_until("the run to link", || {
        studio.devices()[0]
            .run
            .as_ref()
            .is_some_and(|run| run.linked && run.state == "running")
    });
    game.send(
        &Message::Lines {
            lines: vec![
                Line {
                    stream: Stream::Out,
                    text: "hello from the phone".into(),
                },
                Line {
                    stream: Stream::Err,
                    text: "engine: GPU Mali".into(),
                },
            ],
        },
        &[],
    )
    .unwrap();
    wait_until("the lines", || collected.lock().unwrap().lines.len() == 2);
    assert!(studio.control(&run, "\u{1e}asterune-log tok {\"profiler\":{}}"));
    let control = wire::read_frame(&mut from_studio).unwrap().unwrap();
    assert!(matches!(control.message, Message::Control { line } if line.contains("profiler")));

    let id = studio.screenshot(&run).unwrap();
    let asked = wire::read_frame(&mut from_studio).unwrap().unwrap();
    assert_eq!(asked.message, Message::Screenshot { id });
    game.send(
        &Message::ScreenshotTaken {
            id,
            width: 2,
            height: 1,
        },
        b"PNG",
    )
    .unwrap();
    wait_until("the screenshot", || {
        studio.wait_event(Duration::from_millis(50));
        let events = studio.drain_events();
        events
            .iter()
            .any(|event| matches!(event, HostEvent::Screenshot { png, .. } if png == b"PNG"))
    });

    game.send(&Message::Ended { reason: None }, &[]).unwrap();
    wait_until("the run to end", || {
        collected.lock().unwrap().ended.is_some()
    });
    assert_eq!(
        collected.lock().unwrap().ended,
        Some(None),
        "it ended by itself"
    );

    let second = Arc::new(Mutex::new(Collected::default()));
    let run2 = studio
        .run("d1", request(b"GAME-2"), Box::new(Sink(second.clone())))
        .unwrap();
    let launch_file = expect(&phone, "a second launch", |event| match event {
        Event::Launch {
            run: launched,
            launch,
            ..
        } if *launched == run2 => Some(launch.clone()),
        _ => None,
    });
    let second_launch = Launch::read(std::path::Path::new(&launch_file)).unwrap();
    assert_eq!(std::fs::read(&second_launch.game).unwrap(), b"GAME-2");

    studio.stop(&run2);
    expect(&phone, "a stop", |event| match event {
        Event::Stop { run } if *run == run2 => Some(()),
        _ => None,
    });
    assert!(second.lock().unwrap().ended.is_some());

    phone.command(Command::Disconnect);
    status(&phone, "idle");
    phone.command(Command::Connect {
        address: address.clone(),
        via: None,
        code: None,
    });
    status(&phone, "connected");

    studio.forget("d1");
    status(&phone, "idle");
    assert!(studio.devices().is_empty());
    phone.command(Command::Connect {
        address,
        via: None,
        code: None,
    });
    status(&phone, "needsCode");
    drop(phone);
    drop(studio);
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn stale_run_token_is_rejected() {
    let dir = scratch("stale");
    let studio = host(&dir);
    let link = StudioLink {
        address: studio.address().to_string(),
        run: "r-nothing".into(),
        token: "00".into(),
        device: DeviceInfo {
            id: "d9".into(),
            ..DeviceInfo::default()
        },
    };
    let error = RunLink::connect(&link).err().expect("refused").to_string();
    assert!(error.contains("not waiting"), "{error}");
    drop(studio);
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn five_wrong_codes_close_pairing() {
    let dir = scratch("guess");
    let studio = host(&dir);
    let code = studio.open_pairing();
    let phone = device(&dir, "d2");
    phone.command(Command::Connect {
        address: studio.address().to_string(),
        via: None,
        code: None,
    });
    status(&phone, "needsCode");
    for guess in 0..5 {
        let wrong = format!(
            "{:06}",
            (code.parse::<u32>().unwrap() + 1 + guess) % 1_000_000
        );
        phone.command(Command::Pair { code: wrong });
        status(&phone, "needsCode");
    }
    wait_until("the code to close", || studio.pairing().is_none());
    phone.command(Command::Pair { code });
    let refused = status(&phone, "needsCode").unwrap_or_default();
    assert!(
        refused.contains("not pairing"),
        "even the right code is too late: {refused}"
    );
    drop(phone);
    drop(studio);
    let _ = std::fs::remove_dir_all(dir);
}

fn paired(dir: &std::path::Path, id: &str) -> (Host, Client) {
    let studio = host(dir);
    let phone = device(dir, id);
    let code = studio.open_pairing();
    phone.command(Command::Connect {
        address: studio.address().to_string(),
        via: None,
        code: Some(code),
    });
    status(&phone, "connected");
    wait_until("the device to show as connected", || {
        studio
            .devices()
            .iter()
            .any(|device| device.id == id && device.connected)
    });
    (studio, phone)
}

#[test]
fn stop_during_transfer_terminates_both_peers() {
    let dir = scratch("midway");
    let (studio, phone) = paired(&dir, "d3");
    let mut files = Vec::new();
    for index in 0..24u8 {
        files.push((
            format!("assets/big-{index}.bin"),
            Source::Bytes(Arc::new(vec![index; 4 << 20])),
        ));
    }
    files.push((
        "game.astg".into(),
        Source::Bytes(Arc::new(b"GAME".to_vec())),
    ));
    let collected = Arc::new(Mutex::new(Collected::default()));
    let run = studio
        .run(
            "d3",
            RunRequest {
                files,
                ..request(b"")
            },
            Box::new(Sink(collected.clone())),
        )
        .unwrap();
    expect(&phone, "the files to start arriving", |event| match event {
        Event::Run {
            run: now, state, ..
        } if *now == run && state == "receiving" => Some(()),
        _ => None,
    });
    let asked = Instant::now();
    studio.stop(&run);
    assert!(
        asked.elapsed() < Duration::from_millis(500),
        "stopping waited {:?} for the transfer",
        asked.elapsed()
    );
    assert!(collected.lock().unwrap().ended.is_some());
    let mut launched = false;
    expect(&phone, "the run to end on the phone", |event| match event {
        Event::Launch { run: now, .. } if *now == run => {
            launched = true;
            None
        }
        Event::Run {
            run: now, state, ..
        } if *now == run && state == "ended" => Some(()),
        Event::Stop { run: now } if *now == run && launched => Some(()),
        _ => None,
    });
    let second = studio
        .run(
            "d3",
            request(b"GAME-2"),
            Box::new(Sink(Arc::new(Mutex::new(Collected::default())))),
        )
        .unwrap();
    expect(&phone, "the next launch", |event| match event {
        Event::Launch { run: now, .. } if *now == second => Some(()),
        _ => None,
    });
    drop(phone);
    drop(studio);
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn concurrent_guesses_share_attempt_limit() {
    let dir = scratch("swarm");
    let studio = host(&dir);
    let code = studio.open_pairing();
    let address = studio.address().to_string();
    let wrong = if code == "111111" { "222222" } else { "111111" };
    let guesses: Vec<_> = (0..12)
        .map(|guess| {
            let address = address.clone();
            std::thread::spawn(move || {
                let device = DeviceInfo {
                    id: format!("guesser-{guess}"),
                    ..DeviceInfo::default()
                };
                peer::handshake(
                    &address,
                    "manual",
                    Role::Bridge,
                    &device,
                    &|_| None,
                    Some(wrong),
                )
                .is_ok()
            })
        })
        .collect();
    for guess in guesses {
        assert!(!guess.join().unwrap(), "a wrong code paired");
    }
    assert!(studio.pairing().is_none(), "the code is spent");
    let mut tried = 0;
    let deadline = Instant::now() + Duration::from_secs(10);
    while tried < 5 && Instant::now() < deadline {
        tried += studio
            .drain_events()
            .iter()
            .filter(|event| {
                matches!(event, HostEvent::PairingFailed { reason } if reason.contains("not this one"))
            })
            .count();
        std::thread::sleep(Duration::from_millis(5));
    }
    std::thread::sleep(Duration::from_millis(50));
    tried += studio
        .drain_events()
        .iter()
        .filter(|event| {
            matches!(event, HostEvent::PairingFailed { reason } if reason.contains("not this one"))
        })
        .count();
    assert_eq!(
        tried, 5,
        "twelve guesses at once got {tried} tries at the code"
    );
    drop(studio);
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn refresh_reannounces_connection() {
    let dir = scratch("refresh");
    let (studio, phone) = paired(&dir, "d4");
    while phone.next_event(Duration::from_millis(50)).is_some() {}
    phone.command(Command::Refresh);
    status(&phone, "connected");
    drop(phone);
    drop(studio);
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn host_shutdown_releases_port_during_run() {
    let dir = scratch("shutdown");
    let (studio, phone) = paired(&dir, "d5");
    let studio = Arc::new(studio);
    let collected = Arc::new(Mutex::new(Collected::default()));
    let run = studio
        .run("d5", request(b"GAME"), Box::new(Sink(collected.clone())))
        .unwrap();
    expect(&phone, "the launch", |event| match event {
        Event::Launch { run: now, .. } if *now == run => Some(()),
        _ => None,
    });
    let held = Arc::clone(&studio);
    let address = studio.address();
    studio.shutdown();
    assert!(
        collected.lock().unwrap().ended.is_some(),
        "the run ended with the listener"
    );
    std::net::TcpListener::bind(address).expect("the port is free again");
    status(&phone, "idle");
    drop(held);
    drop(phone);
    drop(studio);
    let _ = std::fs::remove_dir_all(dir);
}

#[cfg(unix)]
#[test]
fn pairing_keys_are_readable_by_owner_only() {
    use std::os::unix::fs::PermissionsExt;
    let dir = scratch("pairing-mode");
    let (_studio, _phone) = paired(&dir, "d9");
    let mode = std::fs::metadata(dir.join("pairings.json"))
        .unwrap()
        .permissions()
        .mode();
    assert_eq!(mode & 0o077, 0, "{mode:o}");
}

fn relay(
    studio: std::net::SocketAddr,
    meddle: impl FnMut(bool, &mut Vec<u8>) + Send + 'static,
) -> String {
    use std::io::{Read, Write};
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let address = listener.local_addr().unwrap().to_string();
    let meddle = Arc::new(Mutex::new(meddle));
    std::thread::spawn(move || {
        for device in listener.incoming() {
            let device = device.unwrap();
            let Ok(studio) = std::net::TcpStream::connect(studio) else {
                return;
            };
            for from_device in [true, false] {
                let (mut from, mut to) = (device.try_clone().unwrap(), studio.try_clone().unwrap());
                if !from_device {
                    std::mem::swap(&mut from, &mut to);
                }
                let meddle = Arc::clone(&meddle);
                std::thread::spawn(move || {
                    let mut piece = vec![0; 64 << 10];
                    while let Ok(read) = from.read(&mut piece) {
                        let mut passed = piece[..read].to_vec();
                        meddle.lock().unwrap()(from_device, &mut passed);
                        if read == 0 || to.write_all(&passed).is_err() {
                            break;
                        }
                    }
                    let _ = to.shutdown(std::net::Shutdown::Both);
                });
            }
        }
    });
    address
}

fn holds(bytes: &[u8], text: &str) -> bool {
    bytes
        .windows(text.len())
        .any(|window| window == text.as_bytes())
}

fn pair_over(studio: &Host, phone: &Client, address: String) {
    phone.command(Command::Connect {
        address,
        via: None,
        code: Some(studio.open_pairing()),
    });
    status(phone, "connected");
}

#[test]
fn relay_traffic_hides_game_token_and_output() {
    let dir = scratch("listener");
    let studio = host(&dir);
    let phone = device(&dir, "d6");
    let heard = Arc::new(Mutex::new(Vec::new()));
    let listener = Arc::clone(&heard);
    let address = relay(studio.address(), move |_, piece| {
        listener.lock().unwrap().extend_from_slice(piece);
    });
    pair_over(&studio, &phone, address);

    let collected = Arc::new(Mutex::new(Collected::default()));
    studio
        .run(
            "d6",
            request(b"UNRELEASED-GAME"),
            Box::new(Sink(collected.clone())),
        )
        .unwrap();
    let launch = expect(&phone, "a launch", |event| match event {
        Event::Launch { launch, .. } => Some(launch.clone()),
        _ => None,
    });
    let launch = Launch::read(std::path::Path::new(&launch)).unwrap();
    assert_eq!(std::fs::read(&launch.game).unwrap(), b"UNRELEASED-GAME");
    let link = launch.studio.unwrap();
    let (game, _from_studio) = RunLink::connect(&link).unwrap();
    game.send(
        &Message::Lines {
            lines: vec![Line {
                stream: Stream::Out,
                text: "PRINTED-BY-THE-GAME".into(),
            }],
        },
        &[],
    )
    .unwrap();
    wait_until("the line", || collected.lock().unwrap().lines.len() == 1);

    let heard = heard.lock().unwrap();
    assert!(holds(&heard, "d6"), "the relay heard the handshake");
    for secret in ["UNRELEASED-GAME", &link.token, "PRINTED-BY-THE-GAME"] {
        assert!(!holds(&heard, secret), "{secret} crossed the network");
    }
    drop(phone);
    drop(studio);
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn altered_traffic_ends_connection() {
    let dir = scratch("meddler");
    let studio = host(&dir);
    let phone = device(&dir, "d7");
    let meddling = Arc::new(std::sync::atomic::AtomicBool::new(false));
    let armed = Arc::clone(&meddling);
    let address = relay(studio.address(), move |from_device, piece| {
        if !from_device
            && armed.load(std::sync::atomic::Ordering::SeqCst)
            && let Some(byte) = piece.iter_mut().rev().nth(1)
        {
            *byte ^= 1;
        }
    });
    pair_over(&studio, &phone, address);
    meddling.store(true, std::sync::atomic::Ordering::SeqCst);
    status(&phone, "idle");
    drop(phone);
    drop(studio);
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn device_cannot_end_another_devices_run() {
    let dir = scratch("bystander");
    let studio = host(&dir);
    let address = studio.address().to_string();
    let (phone, other) = (device(&dir, "d10"), device(&dir, "d11"));
    pair_over(&studio, &phone, address.clone());
    pair_over(&studio, &other, address);
    let collected = Arc::new(Mutex::new(Collected::default()));
    let run = studio
        .run("d10", request(b"GAME"), Box::new(Sink(collected.clone())))
        .unwrap();
    let ended = |reason: &str| Command::RunEnded {
        run: run.clone(),
        reason: Some(reason.into()),
    };
    studio.drain_events();
    other.command(ended("not its run"));
    other.command(Command::Stats {
        stats: asterune_bridge::Stats {
            fps: Some(61.0),
            ..Default::default()
        },
    });
    wait_until("the other device's stats", || {
        studio
            .devices()
            .iter()
            .any(|device| device.id == "d11" && device.stats.fps == Some(61.0))
    });
    assert_eq!(collected.lock().unwrap().ended, None);
    assert!(
        !studio
            .drain_events()
            .iter()
            .any(|event| matches!(event, HostEvent::Run { device, .. } if device == "d11")),
        "nothing said the run ended"
    );
    phone.command(ended("its own"));
    wait_until("the run to end", || {
        collected.lock().unwrap().ended == Some(Some("its own".into()))
    });
    drop((phone, other));
    drop(studio);
    let _ = std::fs::remove_dir_all(dir);
}
