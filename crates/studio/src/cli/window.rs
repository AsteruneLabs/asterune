use std::ffi::OsString;
use std::path::{Path, PathBuf};

use crate::home::{HomeStart, launch, projects};
use crate::mcp::BridgeConfig;
use crate::session::lock;
use crate::session::lock::Claim;
use crate::{StudioProject, run_studio_window, session, splash, studio_window};
use anyhow::{Result, anyhow, bail};
use asterune_engine::diagnostics;
use asterune_engine::shell::NextWindow;
use asterune_game_core::game;
use asterune_log::startup::mark;

use asterune_studio_services::cli::required_path;
use asterune_studio_services::sdk_upgrade::Standing;
use asterune_telemetry::schema::Surface;

pub(super) fn home(mut args: impl Iterator<Item = OsString>) -> Result<()> {
    asterune_spawn::start();
    let mut start = HomeStart {
        splash: true,
        ..Default::default()
    };
    while let Some(flag) = args.next() {
        match flag.to_str() {
            Some("--new") => start.new_project = true,
            Some(launch::NO_SPLASH) => start.splash = false,
            Some(launch::UPGRADE) => {
                start.upgrade = Some(
                    args.next()
                        .ok_or_else(|| anyhow!("{} needs a project", launch::UPGRADE))?
                        .into(),
                );
            }
            Some(launch::NOTICE) => {
                start.notice = Some(
                    args.next()
                        .ok_or_else(|| anyhow!("{} needs a message", launch::NOTICE))?
                        .to_string_lossy()
                        .into_owned(),
                );
            }
            _ => bail!("unknown flag {flag:?}"),
        }
    }
    let plain = start.splash && !start.new_project && start.notice.is_none();
    if plain && let Some(last) = last_project() {
        return open([last.into_os_string(), OsString::from(launch::RETURN_HOME)].into_iter());
    }
    crate::logging::start(&studio_application());
    mark("log started");
    start_telemetry(Surface::Home);
    diagnostics::install(studio_application());
    mark("crash handlers installed");
    if crate::updates::start() {
        return Ok(());
    }
    mark("services ready");
    asterune_engine::shell::open_device_early();
    diagnostics::guard(move || crate::home::run(start, go_on_to))
}

fn go_on_to(path: &Path) -> Option<NextWindow> {
    if cfg!(target_family = "wasm")
        || crate::updates::restart_asked()
        || !matches!(crate::sdk_upgrade::standing(path), Standing::Current)
        || !crate::collaborate::leave_home()
    {
        return None;
    }
    let lock = match lock::claim_free(path)? {
        Claim::Locked(lock) => Some(lock),
        _ => None,
    };
    let opening = asterune_platform::time::Instant::now();
    let project = open_project(path, None)
        .inspect_err(|error| tracing::info!("Opening in a new process: {error:#}"))
        .ok()?;
    crate::telemetry::finish();
    start_telemetry(Surface::Editor);
    diagnostics::set_crash_note(session::crash_note());
    diagnostics::go_on_as(launch::opening(path));
    note_opened(path, opening);
    let agents = crate::settings::agents_enabled();
    let mcp = agents.then(|| BridgeConfig::generated(None));
    Some(studio_window(project, mcp, lock, None))
}

fn note_opened(path: &Path, opening: asterune_platform::time::Instant) {
    asterune_telemetry::timing("projectOpen", opening.elapsed());
    asterune_telemetry::milestone("projectOpen");
    mark("project opened");
    crate::telemetry::note_project(path);
    #[cfg(target_family = "wasm")]
    crate::web::opened(path);
    if let Err(error) = projects::record(path) {
        tracing::warn!(
            "Cannot add {} to recent projects: {error:#}",
            path.display()
        );
    }
}

pub(super) fn open(mut args: impl Iterator<Item = OsString>) -> Result<()> {
    asterune_spawn::start();
    let Some(path) = args.next() else {
        return home(std::iter::empty());
    };
    if let Some(link) = path
        .to_str()
        .filter(|link| crate::collaborate::is_link(link))
    {
        if let Err(problem) = crate::collaborate::open_link(link) {
            tracing::warn!("Failed to handle Collaborate link: {problem}");
        }
        return home(std::iter::empty());
    }
    let path = local_path(path);
    let mut agents: Option<bool> = None;
    let mut mcp_port = None;
    let mut place: Option<String> = None;
    let mut return_home = false;
    while let Some(flag) = args.next() {
        let flag = flag
            .into_string()
            .map_err(|value| anyhow!("unknown flag {value:?}"))?;
        match flag.as_str() {
            launch::RETURN_HOME => return_home = true,
            "--agents" => agents = Some(true),
            "--no-agents" | "--no-mcp" => agents = Some(false),
            "--mcp-port" => {
                let port = args
                    .next()
                    .ok_or_else(|| anyhow!("--mcp-port needs a port"))?;
                mcp_port = Some(port.to_string_lossy().parse::<u16>()?);
                agents = Some(true);
            }
            "--scene" => {
                place = args.next().and_then(|value| value.into_string().ok());
                if place.is_none() {
                    bail!("--scene needs a scene key");
                }
            }
            other => bail!("unknown flag {other:?}"),
        }
    }
    let agents = agents.unwrap_or_else(crate::settings::agents_enabled);
    diagnostics::set_crash_note(session::crash_note());
    crate::logging::start(&studio_application());
    mark("log started");
    start_telemetry(Surface::Editor);
    diagnostics::install(studio_application());
    mark("crash handlers installed");
    if crate::updates::start() {
        return Ok(());
    }
    match crate::sdk_upgrade::standing(&path) {
        Standing::Current => {}
        Standing::Older { .. } => return launch::upgrade_first(path),
        Standing::TooOld { from } => {
            return launch::return_home(Some(crate::i18n::tr!(
                "home.errors.sdk_too_old",
                name = projects::name_of(&path),
                sdk = from.to_string(),
                oldest = crate::sdk_upgrade::OLDEST.to_string()
            )));
        }
        Standing::Newer { needs } => {
            return launch::return_home(Some(crate::i18n::tr!(
                "home.errors.sdk_newer",
                name = projects::name_of(&path),
                sdk = needs.to_string()
            )));
        }
    }
    let lock = match lock::claim(&path) {
        Ok(Claim::Locked(lock)) => Some(lock),
        Ok(Claim::Unlocked) => None,
        Ok(Claim::Declined) if return_home => return launch::return_home(None),
        Ok(Claim::Declined) => return Ok(()),
        Err(error) if return_home => {
            return launch::return_home(Some(launch::could_not_open(&path, &error)));
        }
        Err(error) => return Err(error),
    };
    mark("services ready");
    let splash = splash::start();
    diagnostics::guard(move || {
        let opening = asterune_platform::time::Instant::now();
        let opened = asterune_telemetry::during("opening", || open_project(&path, place));
        let project = match opened {
            Ok(project) => project,
            Err(error) if return_home => {
                tracing::error!("Cannot open project {}: {error:#}", path.display());
                drop(splash);
                drop(lock);
                return launch::return_home(Some(launch::could_not_open(&path, &error)));
            }
            Err(error) => return Err(error),
        };
        note_opened(&path, opening);
        asterune_engine::shell::open_device_early();
        let mcp = agents.then(|| BridgeConfig::generated(mcp_port));
        run_studio_window(project, mcp, lock, splash)?;
        launch::run_next()
    })
}

fn start_telemetry(surface: Surface) {
    crate::telemetry::start(surface, diagnostics::directory());
}

fn last_project() -> Option<PathBuf> {
    if crate::telemetry::setup_needed() {
        return None;
    }
    let preferences = crate::settings::resolved();
    if preferences
        .get(crate::settings::STARTUP_PREFERENCE)
        .and_then(|value| value.as_str())
        != Some("last")
    {
        return None;
    }
    projects::recent()
        .into_iter()
        .filter(|project| project.available)
        .max_by_key(|project| project.opened)
        .map(|project| project.path)
}

fn studio_application() -> asterune_engine::ApplicationMetadata {
    asterune_engine::ApplicationMetadata {
        display_name: asterune_version::BUILD.app_name().to_owned(),
        version: crate::VERSION.to_owned(),
        ..asterune_engine::ApplicationMetadata::asterune_client()
    }
}

fn open_project(path: &Path, place: Option<String>) -> Result<StudioProject> {
    if game::is_game_project(path) {
        StudioProject::pending(path, place.as_deref())
    } else {
        match place {
            Some(key) => StudioProject::open_scene(path, &key),
            None => StudioProject::open(path),
        }
    }
}

pub(super) fn play_internal(mut args: impl Iterator<Item = OsString>) -> Result<()> {
    let snapshot = required_path(args.next(), "playtest snapshot")?;
    let game_name = args
        .next()
        .and_then(|value| value.into_string().ok())
        .unwrap_or_else(|| "Studio Playtest".into());
    let mut start_place = None;
    let mut connect: Option<String> = None;
    let mut player = "Studio Player".to_owned();
    let mut vr_required = false;
    let mut shaders = Vec::new();
    let mut snapshot_request: Option<PathBuf> = None;
    let mut restore: Option<Vec<u8>> = None;
    let mut shipped = asterune_game_core::capabilities::ShippedScripts::All;
    while let Some(flag) = args.next().and_then(|value| value.into_string().ok()) {
        match flag.as_str() {
            "--vr-required" => vr_required = true,
            flag if flag == crate::UNTRUSTED_FLAG => {
                shipped = asterune_game_core::capabilities::ShippedScripts::Untrusted;
            }
            "--shaders" => {
                let Some(path) = args.next() else {
                    bail!("--shaders needs a shader mapping file");
                };
                shaders = asterune_engine::shaders::read_mapping(Path::new(&path))?;
            }
            flag if flag == crate::PLAY_SCENE_FLAG => {
                start_place = args.next().and_then(|value| value.into_string().ok());
                if start_place.is_none() {
                    bail!("{flag} needs a scene key");
                }
            }
            "--snapshot-request" => {
                snapshot_request = args.next().map(PathBuf::from);
            }
            "--restore" => {
                let Some(path) = args.next() else {
                    bail!("--restore needs a snapshot file");
                };
                restore = Some(asterune_platform::fs::read(&path)?);
            }
            "--connect" => {
                connect = args.next().and_then(|value| value.into_string().ok());
                if connect.is_none() {
                    bail!("--connect requires an address in host:port format");
                }
            }
            "--player" => {
                let Some(name) = args.next().and_then(|value| value.into_string().ok()) else {
                    bail!("--player needs a player name");
                };
                if name.trim().is_empty() {
                    bail!("--player needs a nonempty player name");
                }
                player = name;
            }
            other => bail!("unknown flag {other:?}"),
        }
    }
    diagnostics::start_logging(
        "playtest",
        &asterune_engine::ApplicationMetadata::asterune_client(),
        None,
    );
    start_telemetry(Surface::Playtest);
    asterune_telemetry::set_activity(Some("playing"));
    asterune_telemetry::set_language(asterune_telemetry::schema::Language::Astra);
    let bytes = asterune_platform::fs::read(&snapshot)?;
    let bundled = snapshot
        .extension()
        .is_some_and(|extension| extension.eq_ignore_ascii_case("astg"));
    let project_root = asterune_env::PROJECT_DIR.os().map(PathBuf::from);
    let settings = project_root
        .as_deref()
        .and_then(|root| asterune_studio_services::project::application::read(root).ok())
        .map(|manifest| manifest.settings)
        .unwrap_or_default();
    let game_application = project_root
        .as_deref()
        .and_then(|root| asterune_studio_services::project::application::metadata(root).ok());
    let natives = project_root
        .as_deref()
        .map(asterune_studio_services::project::native_modules::for_playtest)
        .unwrap_or_default();
    let result = asterune_engine::run(asterune_engine::EngineConfig {
        system: asterune_engine::SystemOptions {
            capabilities: settings.capabilities,
            shipped,
            remember_window: settings.remember_window,
            arguments: Vec::new(),
        },
        restore,
        shaders,
        snapshot_request,
        native: None,
        console: None,
        vr: None,
        vr_required,
        launch: asterune_engine::GameLaunch {
            game_name,
            place_astx: (!bundled).then(|| bytes.clone()),
            game_astg: bundled.then_some(bytes),
            start_place,
            script_source: Some(String::new()),
            join_payload: Default::default(),
            packages: None,
        },
        application: None,
        player: asterune_engine::LocalPlayer::Account {
            username: player.clone(),
            user_id: Some(1),
        },
        networking: playtest_connection(connect, &player),
        providers: asterune_engine::local_providers(game_application.as_ref(), false)
            .with_storage(asterune_engine::providers::MemoryStorage::new())
            .with_native_modules(natives),
    });
    crate::telemetry::finish();
    if let Err(error) = &result {
        tracing::error!("Playtest stopped: {error:#}");
        asterune_log::finish();
    }
    result
}

fn playtest_connection(endpoint: Option<String>, player: &str) -> asterune_engine::NetworkConfig {
    match endpoint {
        Some(endpoint) => asterune_engine::NetworkConfig {
            endpoint: Some(endpoint),
            auth: asterune_engine::ConnectionAuth::Token(asterune_engine::JoinToken::opaque(
                player,
            )),
            listen_port: None,
        },
        None => asterune_engine::NetworkConfig::offline(),
    }
}

fn local_path(argument: OsString) -> PathBuf {
    let Some(rest) = argument
        .to_str()
        .and_then(|text| text.strip_prefix("file://"))
    else {
        return PathBuf::from(argument);
    };
    let rest = rest.strip_prefix("localhost").unwrap_or(rest);
    let bytes = rest.as_bytes();
    let mut decoded = Vec::with_capacity(bytes.len());
    let mut at = 0;
    while at < bytes.len() {
        let hex = |byte: u8| (byte as char).to_digit(16);
        match (
            bytes[at],
            bytes.get(at + 1).copied().and_then(hex),
            bytes.get(at + 2).copied().and_then(hex),
        ) {
            (b'%', Some(high), Some(low)) => {
                decoded.push((high * 16 + low) as u8);
                at += 3;
            }
            (byte, _, _) => {
                decoded.push(byte);
                at += 1;
            }
        }
    }
    PathBuf::from(String::from_utf8_lossy(&decoded).into_owned())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn file_urls_become_paths() {
        assert_eq!(
            local_path(OsString::from("file:///home/ana/My%20Game")),
            PathBuf::from("/home/ana/My Game")
        );
        assert_eq!(
            local_path(OsString::from("file://localhost/srv/castle")),
            PathBuf::from("/srv/castle")
        );
        assert_eq!(
            local_path(OsString::from("/plain/path")),
            PathBuf::from("/plain/path")
        );
    }

    #[test]
    fn playtest_windows_join_as_distinct_players_with_stable_identities() {
        let identities = ["Client 1", "Client 2"].map(|name| {
            let connection = playtest_connection(Some("127.0.0.1:3000".into()), name);
            let asterune_engine::ConnectionAuth::Token(join) = connection.auth else {
                panic!("an open playtest needs its named join")
            };
            let first = asterune_server_core::JoinedPlayer::open(&join.token, Default::default());
            let rejoined =
                asterune_server_core::JoinedPlayer::open(&join.token, Default::default());
            assert_eq!(first.username, name);
            assert_eq!(first.player_id, rejoined.player_id);
            first.player_id
        });
        assert_ne!(identities[0], identities[1]);
        assert!(!playtest_connection(None, "Studio Player").is_networked());
    }
}
