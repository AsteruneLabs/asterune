use std::io::BufRead as _;

use crate::StudioProject;

pub(crate) fn scratch_project(tag: &str, name: &str) -> StudioProject {
    StudioProject::create(asterune_testkit::scratch_path(tag), name)
        .expect("create the scratch project")
}

pub(crate) fn write_game(root: &std::path::Path, name: &str, places: &[&str]) {
    asterune_studio_services::test_support::write_game(root, name, places);
}

#[allow(dead_code)]
pub(crate) fn write_application(root: &std::path::Path) {
    use crate::project::application;
    application::write(
        root,
        &application::AppManifest::new(application::new_project_runtime()),
    )
    .expect("write asterune.json");
}

pub(crate) fn remove_project(root: &std::path::Path) {
    asterune_game_core::blobs::flush_background();
    asterune_studio_services::scenes::wait_for_scene_loaders();
    asterune_game_core::blobs::flush_background();
    asterune_platform::fs::remove_dir_all(root).unwrap();
}

pub(crate) fn keyboard_reach(
    probe: &mut asterune_engine::shell::ShellProbe,
    trap: Option<u64>,
) -> (Vec<String>, usize) {
    use std::collections::HashSet;
    let stops: Vec<_> = probe
        .focus_stops()
        .into_iter()
        .filter(|stop| trap.is_none() || stop.trap == trap)
        .collect();
    let mut problems = Vec::new();

    probe.focus(None);
    probe.step(2);
    let mut walked: Vec<u64> = Vec::new();
    let mut came_round = false;
    let mut cached_stops = stops.clone();
    let mut cached_tree = probe.accessibility();
    for _ in 0..1000 {
        probe.press_key("Tab", false, false, false, None, 1);
        let Some(now) = probe.focused_id() else {
            problems.push("Tab left nothing focused".into());
            break;
        };
        if walked.first() == Some(&now) {
            came_round = true;
            break;
        }
        if walked.last() == Some(&now) {
            probe.press_key("F6", false, false, false, None, 1);
            continue;
        }
        walked.push(now);
        if !cached_stops.iter().any(|stop| stop.id == now) {
            cached_stops = probe.focus_stops();
            cached_tree = probe.accessibility();
        }
        let here = cached_stops.iter().find(|stop| stop.id == now);
        let name = here.map_or_else(|| format!("#{now}"), |stop| stop.name.clone());
        if cached_tree.find(now).is_none() {
            cached_tree = probe.accessibility();
        }
        match cached_tree.find(now) {
            None => problems.push(format!("Tab rests on {name}, hidden from a screen reader")),
            Some(node) if node.name.trim().is_empty() => {
                problems.push(format!("Tab rests on {name}, which has no name"))
            }
            Some(_) => {}
        }
        if trap.is_some() && here.is_none_or(|stop| stop.trap != trap) {
            problems.push(format!("Tab left the trap for {name}"));
        }
    }
    if !came_round {
        problems.push(format!("Tab did not come round in {} steps", walked.len()));
    }
    let visited: HashSet<u64> = walked.iter().copied().collect();
    let groups: HashSet<u64> = stops
        .iter()
        .filter(|stop| visited.contains(&stop.id))
        .filter_map(|stop| stop.group)
        .collect();
    for stop in stops.iter().filter(|stop| stop.tab) {
        let reached =
            visited.contains(&stop.id) || stop.group.is_some_and(|group| groups.contains(&group));
        if !reached {
            problems.push(format!("Tab never reaches {} ({})", stop.name, stop.id));
        }
    }

    let regions: HashSet<u64> = stops.iter().filter_map(|stop| stop.region).collect();
    let mut landed: HashSet<u64> = HashSet::new();
    for _ in 0..regions.len() * 2 + 4 {
        probe.press_key("F6", false, false, false, None, 1);
        let Some(now) = probe.focused_id() else {
            continue;
        };
        if !cached_stops.iter().any(|stop| stop.id == now) {
            cached_stops = probe.focus_stops();
        }
        let here = cached_stops.iter().find(|stop| stop.id == now);
        landed.extend(here.and_then(|stop| stop.region));
        if trap.is_some() && here.is_none_or(|stop| stop.trap != trap) {
            problems.push(format!("F6 left the trap for #{now}"));
        }
    }
    for region in regions.difference(&landed) {
        let name = stops
            .iter()
            .find(|stop| stop.region == Some(*region))
            .map(|stop| stop.name.clone())
            .unwrap_or_default();
        problems.push(format!(
            "F6 never lands in the region holding {name} (#{region})"
        ));
    }
    (problems, walked.len())
}

pub(crate) struct CollaborateServer {
    child: std::process::Child,
    pub url: String,
    pub invite: String,
    _data: std::path::PathBuf,
}

impl Drop for CollaborateServer {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

pub(crate) fn collaborate_server_binary() -> Option<std::path::PathBuf> {
    asterune_env::COLLABORATE_BIN
        .os()
        .map(std::path::PathBuf::from)
        .or_else(|| {
            let sibling = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
                .join("../../../asterune-collaborate/target/debug/asterune-collaborate");
            sibling.exists().then_some(sibling)
        })
        .filter(|path| path.exists())
}

pub(crate) fn collaborate_on() {
    crate::settings::set(
        crate::settings::EXPERIMENTS,
        &serde_json::json!({ crate::collaborate::EXPERIMENT: "on" }),
    )
    .expect("the experiment is kept");
}

pub(crate) fn start_collaborate_server(tag: &str) -> Option<CollaborateServer> {
    collaborate_on();
    let Some(binary) = collaborate_server_binary() else {
        eprintln!("no asterune-collaborate binary (set ASTERUNE_COLLABORATE_BIN): skipped");
        return None;
    };
    let data = asterune_testkit::scratch(&format!("studio-collaborate-server-{tag}"));
    let port = std::net::TcpListener::bind("127.0.0.1:0")
        .and_then(|listener| listener.local_addr())
        .expect("a free port")
        .port();
    let url = format!("http://127.0.0.1:{port}");
    let mut child = std::process::Command::new(binary)
        .env(
            asterune_env::COLLABORATE_LISTEN.name(),
            format!("127.0.0.1:{port}"),
        )
        .env(asterune_env::COLLABORATE_PUBLIC_URL.name(), &url)
        .env(asterune_env::COLLABORATE_DATA_DIR.name(), &data)
        .env(asterune_env::COLLABORATE_RELAY.name(), "true")
        .env("RUST_LOG", "warn")
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::null())
        .spawn()
        .expect("the server starts");
    let stdout = child.stdout.take().expect("the server's output");
    let (found, written) = std::sync::mpsc::channel();
    asterune_platform::thread::spawn(move || {
        for line in std::io::BufReader::new(stdout)
            .lines()
            .map_while(Result::ok)
        {
            if line.trim().ends_with("first-admin-invite.txt") {
                let _ = found.send(line.trim().to_owned());
            }
        }
    });
    let path = written
        .recv_timeout(asterune_platform::time::Duration::from_secs(20))
        .expect("the server names the owner's invite");
    let invite = asterune_platform::fs::read_to_string(&path)
        .expect("the owner's invite")
        .trim()
        .to_owned();
    Some(CollaborateServer {
        child,
        url,
        invite,
        _data: data,
    })
}
