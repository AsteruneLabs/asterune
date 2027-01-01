pub use asterune_engine as engine;
use std::path::{Path, PathBuf};

use anyhow::{Context, Result, anyhow, bail};
#[cfg(not(target_family = "wasm"))]
use asterune_engine::diagnostics;
use asterune_engine::player;
use asterune_engine::player::{
    ASSETS_DIRECTORY, GAME_FILE, MANIFEST_FILE, PLACE_FILE, PlayerManifest, VrSupport,
    manifest_candidates,
};
use asterune_game_core::{ConsoleAccess, assets, game};
use asterune_volume::{Volume, keyslot};

#[cfg(all(feature = "net-udp", not(target_family = "wasm")))]
mod host;
#[cfg(target_family = "wasm")]
mod web;

#[used]
static KEY_SLOT: [u8; keyslot::SLOT_LEN] = keyslot::EMPTY;

#[derive(Debug)]
struct Content {
    volume: Volume,
    game: String,
    assets: Option<String>,
}

#[derive(Debug, Default, PartialEq, Eq)]
struct Launch {
    name: Option<String>,
    game: Option<PathBuf>,
    assets: Option<PathBuf>,
    start_place: Option<String>,
    application: Option<asterune_engine::ApplicationMetadata>,
    local_profile: bool,
    local_storage: bool,
    connect: Option<String>,
    host: Option<u16>,
    player: Option<String>,
    vr: bool,
    vr_required: bool,
    desktop: bool,
    console: Option<ConsoleAccess>,
    log: Option<String>,
    content: Option<Content>,
    restore: Option<PathBuf>,
    snapshot_request: Option<PathBuf>,
    shaders: Option<PathBuf>,
    manifest_shaders: std::collections::BTreeMap<String, String>,
    manifest_code: Option<String>,
    capabilities: asterune_game_core::capabilities::Capabilities,
    shipped_scripts: Option<Vec<String>>,
    forget_window: bool,
    arguments: Vec<String>,
    natives: Vec<asterune_game_core::natives::NativeLibrary>,
    natives_dir: Option<PathBuf>,
}

impl Launch {
    fn take_system(&mut self, manifest: &PlayerManifest) {
        self.capabilities = manifest.capabilities.clone();
        self.shipped_scripts = manifest.shipped_scripts.clone();
        self.forget_window = !manifest.remember_window;
        self.natives = manifest.natives.clone();
    }

    fn native_modules(&self) -> asterune_game_core::providers::NativeModules {
        use asterune_game_core::capabilities::Capability;
        let base = self.natives_dir.as_deref().unwrap_or(Path::new("."));
        let mine = asterune_game_core::natives::for_this_platform(&self.natives, base);
        if mine.is_empty() {
            if !self.natives.is_empty() {
                tracing::warn!("The game's native modules were not built for this platform");
            }
            return Default::default();
        }
        if !self.capabilities.allows(Capability::NativeModules) {
            tracing::warn!(
                "The game ships native modules but does not allow NativeModules; none load"
            );
            return Default::default();
        }
        let (modules, errors) = asterune_game_core::providers::NativeModules::load(&mine);
        for error in errors {
            tracing::error!("{error}");
        }
        modules
    }

    fn system_options(&self, own_server: bool) -> asterune_engine::SystemOptions {
        asterune_engine::SystemOptions {
            capabilities: self.capabilities.clone(),
            shipped: asterune_game_core::capabilities::ShippedScripts::of_export(
                self.shipped_scripts.as_deref(),
                own_server,
            ),
            remember_window: !self.forget_window,
            arguments: self.arguments.clone(),
        }
    }
}

impl PartialEq for Content {
    fn eq(&self, other: &Self) -> bool {
        self.volume.archive_id() == other.volume.archive_id()
            && self.game == other.game
            && self.assets == other.assets
    }
}

impl Eq for Content {}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PlayerRole {
    Any,
    Client,
    Offline,
}

pub fn main(native: Option<asterune_game_core::native::Install>, role: PlayerRole) -> Result<()> {
    main_built(native, role, None)
}

pub fn main_built(
    native: Option<asterune_game_core::native::Install>,
    role: PlayerRole,
    code: Option<&str>,
) -> Result<()> {
    #[cfg(target_family = "wasm")]
    {
        web::start(native, role, code.map(str::to_owned));
        Ok(())
    }
    #[cfg(not(target_family = "wasm"))]
    run_program(native, role, code)
}

#[cfg(not(target_family = "wasm"))]
fn run_program(
    native: Option<asterune_game_core::native::Install>,
    role: PlayerRole,
    code: Option<&str>,
) -> Result<()> {
    if diagnostics::run_dialog_if_requested() {
        return Ok(());
    }
    asterune_log::attach_parent_console();
    let launch = parse_args(std::env::args_os().skip(1))?;
    let Some(launch) = launch else {
        return Ok(());
    };
    #[cfg(feature = "texture-encoder")]
    if let Some(encoder) = asterune_texture::BC7_ENCODER {
        asterune_engine::set_texture_encoder(encoder);
    }
    match (role, &launch.connect, launch.host) {
        (_, Some(_), Some(_)) => bail!("--connect joins a server and --host runs one: use one"),
        (PlayerRole::Client, None, None) => {
            bail!("this is the game's online client: start it with --connect <host:port>")
        }
        (PlayerRole::Client, None, Some(_)) => {
            bail!("this is the game's online client, which carries no server to host")
        }
        (PlayerRole::Offline, Some(_), _) | (PlayerRole::Offline, _, Some(_)) => {
            bail!(
                "this is the game's offline build, which joins no server; leave out --connect and --host"
            )
        }
        _ => {}
    }
    let executable =
        std::env::current_exe().context("failed to determine the player's own path")?;
    let launch = resolve(launch, &executable)?;
    check_build(code, launch.manifest_code.as_deref())?;
    let application = launch
        .application
        .clone()
        .unwrap_or_else(asterune_engine::ApplicationMetadata::asterune_client);
    diagnostics::start_logging("player", &application, launch.log.clone());
    if let Some(game) = &launch.game {
        tracing::info!("Game: {}", game.display());
    }
    let result = diagnostics::guard(|| run(launch, native, role));
    if let Err(error) = &result {
        tracing::error!("Player stopped: {error:#}");
    }
    asterune_log::finish();
    result
}

fn parse_args(args: impl Iterator<Item = std::ffi::OsString>) -> Result<Option<Launch>> {
    let mut launch = Launch::default();
    let mut args = args.peekable();
    while let Some(arg) = args.next() {
        let Some(flag) = arg.to_str() else {
            bail!("argument {arg:?} is not valid text");
        };
        if flag == "--" {
            launch.arguments = args.map(|arg| arg.to_string_lossy().into_owned()).collect();
            break;
        }
        let mut value = |what: &str| -> Result<String> {
            args.next()
                .and_then(|value| value.into_string().ok())
                .ok_or_else(|| anyhow!("{flag} needs {what}"))
        };
        match flag {
            "--game" => launch.game = Some(PathBuf::from(value("a game file")?)),
            "--assets" => launch.assets = Some(PathBuf::from(value("a directory")?)),
            "--place" => launch.start_place = Some(value("a place key")?),
            "--name" => launch.name = Some(value("a title")?),
            "--connect" => launch.connect = Some(value("an address, as host:port")?),
            "--host" => {
                let port = value("a port (0 for any free one)")?;
                launch.host =
                    Some(port.parse().map_err(|_| {
                        anyhow!("--host needs a port from 0 to 65535, not {port:?}")
                    })?);
            }
            "--player" => launch.player = Some(value("a player name")?),
            "--vr" => launch.vr = true,
            "--verbose" => launch.log = Some(player::VERBOSE_LOG.to_owned()),
            "--log" => launch.log = Some(value("a log filter, as area=level,...")?),
            "--desktop" => launch.desktop = true,
            "--restore" => launch.restore = Some(PathBuf::from(value("a snapshot file")?)),
            "--snapshot-request" => {
                launch.snapshot_request = Some(PathBuf::from(value("a snapshot path")?));
            }
            "--shaders" => launch.shaders = Some(PathBuf::from(value("a shader mapping file")?)),
            "--help" | "-h" => {
                println!("{USAGE}");
                return Ok(None);
            }
            "--version" => {
                println!("asterune-player {}", asterune_engine::VERSION);
                return Ok(None);
            }
            other if !other.starts_with("--") && launch.game.is_none() => {
                launch.game = Some(PathBuf::from(other));
            }
            other => bail!("unknown argument {other:?}\n\n{USAGE}"),
        }
    }
    Ok(Some(launch))
}

const USAGE: &str = "\
usage: asterune-player [--game <file.astg|file.astx>] [--assets <dir>] [--place <key>]
                       [--name <title>] [--connect <host:port> | --host <port>] [--player <name>]
                       [--vr | --desktop]
                       [--verbose | --log <filter>] [--restore <snapshot>] [--snapshot-request <path>]
                       [--shaders <mapping.json>] [-- <the game's own arguments>...]

With no arguments the player runs the game exported beside it: asterune.player.json
names the game file and its assets, and without one a game.astg or place.astx next
to the player is used.

--connect joins a server at <host:port> instead of playing offline. --host <port> runs
the game's server inside this player (0: any free port) and joins it; others
join with --connect <host>:<port>. A game can request either at runtime
(Network:Join, Network:Host), and the player restarts into that session.

--restore starts a Rust game from a World snapshot instead of its place (a
rebuilt game carrying on where the last build stopped); --snapshot-request
<path> writes one to <path> and leaves when <path>.request appears (how
Studio restarts a rebuilt game). --headless --ticks <n> runs a Rust game with
no window, GPU or VM.

--shaders <mapping.json> replaces built-in shaders: a JSON object of IDs and
files ({ \"builtin://post/tonemap\": \"tonemap.wgsl\" }, relative to the mapping).

--vr plays in a VR headset through the system's OpenXR runtime (SteamVR,
Monado, WiVRn...). Without a headset the game plays on the desktop. A game
exported as VR-only starts in the headset by itself (and in the VR simulator
when there is none); --desktop plays it on the monitor instead.

The player writes a log file for every session, in the game's logs folder
(%LOCALAPPDATA%\\<vendor>\\<game>\\Logs, ~/Library/Logs/<game> or
~/.local/state/<game>/logs). --verbose adds debug lines; --log takes a filter
such as engine.render=debug,net=trace (ASTERUNE_LOG overrides both).";

fn check_build(mine: Option<&str>, exported: Option<&str>) -> Result<()> {
    let short = |id: &str| {
        id.trim_start_matches("sha256:")
            .chars()
            .take(12)
            .collect::<String>()
    };
    match (mine, exported) {
        (Some(mine), Some(exported)) if mine != exported => bail!(
            "this game's content is from another build of it ({}; this executable is {}): reinstall the game",
            short(exported),
            short(mine)
        ),
        (None, Some(_)) => bail!(
            "this content is a Rust game's: it plays with the game's own executable, not a generic player"
        ),
        _ => Ok(()),
    }
}

fn resolve(launch: Launch, executable: &Path) -> Result<Launch> {
    resolve_with(launch, executable, keyslot::read(&KEY_SLOT))
}

fn resolve_with(
    launch: Launch,
    executable: &Path,
    sealed: Option<keyslot::Filled>,
) -> Result<Launch> {
    let locked = sealed.as_ref().is_some_and(keyslot::Filled::locked);
    if locked && (launch.game.is_some() || launch.assets.is_some()) {
        bail!("this game plays only the content it was exported with");
    }
    if launch.game.is_none() {
        let key = sealed.as_ref().map(|sealed| &sealed.key);
        match find_volume(executable, key)? {
            Some(volume) => {
                let mut launch = resolve_volume(launch, volume)?;
                launch.natives_dir = Some(player::resources_directory(executable));
                return Ok(launch);
            }
            None if locked => {
                let stem = executable
                    .file_stem()
                    .map(|stem| stem.to_string_lossy().into_owned())
                    .unwrap_or_default();
                bail!(
                    "this game's content ({stem}.{}) is missing from beside {}; reinstall the game",
                    player::VOLUME_EXTENSION,
                    executable.display()
                );
            }
            None => {}
        }
    }
    resolve_loose(launch, executable)
}

fn find_volume(executable: &Path, key: Option<&asterune_volume::Key>) -> Result<Option<Volume>> {
    for (index, candidate) in player::volume_candidates(executable)
        .into_iter()
        .enumerate()
    {
        let found = if index == 0 {
            match Volume::find(&candidate, key) {
                Ok(found) => found,
                Err(asterune_volume::Error::Io(_)) => None,
                Err(error) => {
                    return Err(anyhow!("the game inside {}: {error}", candidate.display()));
                }
            }
        } else if asterune_platform::fs::is_file(&candidate) {
            Some(
                Volume::open(&candidate, key)
                    .map_err(|error| anyhow!("{}: {error}", candidate.display()))?,
            )
        } else {
            None
        };
        if found.is_some() {
            return Ok(found);
        }
    }
    Ok(None)
}

fn resolve_volume(mut launch: Launch, volume: Volume) -> Result<Launch> {
    let manifest_bytes = volume
        .read_limited(MANIFEST_FILE, 1024 * 1024)
        .map_err(|error| anyhow!("the game's {MANIFEST_FILE}: {error}"))?;
    let manifest = PlayerManifest::parse(&manifest_bytes, Path::new(MANIFEST_FILE))?;
    if !volume.contains(&manifest.game) {
        bail!("the game's content has no {}", manifest.game);
    }
    let mut application = manifest.application();
    application.icon = manifest
        .icon
        .as_deref()
        .and_then(|icon| volume.read_limited(icon, 16 * 1024 * 1024).ok())
        .map(|png| asterune_engine::AppIcon::Png(png.into()));
    launch.application = Some(application);
    launch.local_profile = manifest.local_profile;
    launch.local_storage = manifest.local_storage;
    launch.take_system(&manifest);
    if launch.start_place.is_none() {
        launch.start_place = manifest.start_place.clone();
    }
    if launch.name.is_none() {
        launch.name = Some(manifest.name.clone());
    }
    launch.vr_required = manifest.vr == VrSupport::Required;
    launch.console = Some(manifest.console);
    if launch.log.is_none() {
        launch.log = manifest.log.clone();
    }
    launch.manifest_shaders = manifest.shaders.clone();
    launch.manifest_code = manifest.code_id.clone();
    if launch.desktop {
        launch.vr = false;
        launch.vr_required = false;
    } else if launch.vr_required {
        launch.vr = true;
    }
    launch.game = Some(PathBuf::from(&manifest.game));
    launch.content = Some(Content {
        assets: manifest
            .assets
            .clone()
            .filter(|folder| volume.is_dir(folder)),
        game: manifest.game,
        volume,
    });
    Ok(launch)
}

fn resolve_loose(mut launch: Launch, executable: &Path) -> Result<Launch> {
    let manifest = manifest_candidates(executable)
        .into_iter()
        .find(|path| asterune_platform::fs::is_file(path))
        .map(|path| PlayerManifest::read(&path).map(|manifest| (path, manifest)))
        .transpose()?;
    match (&launch.game, manifest) {
        (None, Some((path, manifest))) => {
            let base = path.parent().unwrap_or(Path::new("."));
            launch.application = Some(manifest.application_from(base));
            launch.local_profile = manifest.local_profile;
            launch.local_storage = manifest.local_storage;
            launch.take_system(&manifest);
            launch.natives_dir = Some(base.to_path_buf());
            launch.game = Some(base.join(&manifest.game));
            if launch.assets.is_none() {
                launch.assets = manifest.assets.map(|assets| base.join(assets));
            }
            if launch.start_place.is_none() {
                launch.start_place = manifest.start_place;
            }
            if launch.name.is_none() {
                launch.name = Some(manifest.name);
            }
            launch.vr_required = manifest.vr == VrSupport::Required;
            launch.console = Some(manifest.console);
            if launch.log.is_none() {
                launch.log = manifest.log;
            }
            launch.manifest_shaders = manifest.shaders;
            launch.manifest_code = manifest.code_id;
        }
        (None, None) => {
            let directory = executable.parent().unwrap_or(Path::new("."));
            let found = [GAME_FILE, PLACE_FILE]
                .into_iter()
                .map(|name| directory.join(name))
                .find(|path| asterune_platform::fs::is_file(path))
                .ok_or_else(|| {
                    anyhow!(
                        "nothing to play: no {} and no {GAME_FILE} or {PLACE_FILE} beside {}\n\n{USAGE}",
                        MANIFEST_FILE,
                        executable.display()
                    )
                })?;
            launch.game = Some(found);
        }
        (Some(_), _) => {}
    }
    if launch.desktop {
        launch.vr = false;
        launch.vr_required = false;
    } else if launch.vr_required {
        launch.vr = true;
    }
    let game = launch.game.as_ref().expect("resolved above");
    if launch.assets.is_none() {
        let beside = game
            .parent()
            .unwrap_or(Path::new("."))
            .join(ASSETS_DIRECTORY);
        if asterune_platform::fs::is_dir(&beside) {
            launch.assets = Some(beside);
        }
    }
    if launch.name.is_none() {
        launch.name = Some(
            game.file_stem()
                .and_then(|stem| stem.to_str())
                .filter(|stem| *stem != "game" && *stem != "place")
                .map(str::to_owned)
                .unwrap_or_else(|| "Game".to_owned()),
        );
    }
    if launch.application.is_none() {
        let name = launch.name.clone().unwrap_or_else(|| "Game".to_owned());
        launch.application = Some(asterune_engine::ApplicationMetadata {
            application_id: player::derived_application_id(&name),
            display_name: name,
            version: "1.0.0".to_owned(),
            vendor: None,
            icon: None,
            build_id: None,
        });
    }
    Ok(launch)
}

fn run(
    launch: Launch,
    native: Option<asterune_game_core::native::Install>,
    role: PlayerRole,
) -> Result<()> {
    let game = launch.game.clone().expect("resolved");
    let bytes = match &launch.content {
        Some(content) => content
            .volume
            .read(&content.game)
            .map_err(|error| anyhow!("the game's {}: {error}", content.game))?,
        None => asterune_platform::fs::read(&game)
            .with_context(|| format!("failed to read the game at {}", game.display()))?,
    };
    let bundled = game
        .extension()
        .is_some_and(|extension| extension.eq_ignore_ascii_case("astg"));
    if !bundled
        && !game
            .extension()
            .is_some_and(|extension| extension.eq_ignore_ascii_case("astx"))
    {
        bail!(
            "{} is not a game (.astg) or a place (.astx)",
            game.display()
        );
    }
    let name = if bundled {
        game::load_bundle(&bytes)
            .map_err(|error| anyhow!("{} would not load: {error}", game.display()))?
            .manifest
            .name
    } else {
        launch.name.clone().unwrap_or_default()
    };
    if let Some(content) = &launch.content {
        assets::set_project_root(None);
        let folder = content.assets.as_deref().unwrap_or(ASSETS_DIRECTORY);
        assets::mount_shipped(Some(assets::ShippedAssets::new(
            content.volume.clone(),
            folder,
        )));
        tracing::info!(
            "Content: {} files{}",
            content.volume.len(),
            if content.volume.is_sealed() {
                ", sealed"
            } else {
                ""
            }
        );
    } else if let Some(assets) = launch
        .assets
        .as_ref()
        .filter(|path| asterune_platform::fs::is_dir(path))
    {
        let assets = asterune_fs::canonicalize(assets).unwrap_or_else(|_| assets.clone());
        assets::set_project_root(Some(assets));
    } else {
        assets::set_project_root(None);
    }
    let console = launch.console.unwrap_or(if cfg!(feature = "dev-tools") {
        ConsoleAccess::Full
    } else {
        ConsoleAccess::Log
    });
    let restore = match &launch.restore {
        Some(path) => Some(
            asterune_platform::fs::read(path)
                .with_context(|| format!("failed to read the snapshot {}", path.display()))?,
        ),
        None => None,
    };
    let mut shaders: Vec<asterune_engine::shaders::ShaderOverride> = launch
        .manifest_shaders
        .iter()
        .map(|(id, source)| asterune_engine::shaders::ShaderOverride {
            id: id.clone(),
            source: source.clone(),
            file: None,
        })
        .collect();
    if let Some(path) = &launch.shaders {
        let mapped = asterune_engine::shaders::read_mapping(path)?;
        let bare = |id: &str| id.trim_start_matches("builtin://").to_owned();
        shaders.retain(|item| !mapped.iter().any(|over| bare(&over.id) == bare(&item.id)));
        shaders.extend(mapped);
    }
    let switching = asterune_engine::SessionSwitching {
        join: role != PlayerRole::Offline && cfg!(feature = "net-udp"),
        host: role == PlayerRole::Any && cfg!(feature = "net-udp") && !cfg!(target_family = "wasm"),
    };
    let mut sessions = Sessions {
        launch,
        game,
        bytes,
        bundled,
        name,
        console,
        shaders,
        native,
        hosted: None,
    };
    let first_host = sessions.launch.host;
    let endpoint = match first_host {
        Some(port) => Some(sessions.host(port)?),
        None => sessions.launch.connect.clone(),
    };
    let mut first = sessions.config(endpoint);
    first.restore = restore;
    first.snapshot_request = sessions.launch.snapshot_request.clone();
    let next: asterune_engine::NextSession = Box::new(move |switch| sessions.switch(switch));
    asterune_engine::run_session(first, switching, Some(next))?;
    Ok(())
}

struct Sessions {
    launch: Launch,
    game: PathBuf,
    bytes: Vec<u8>,
    bundled: bool,
    name: String,
    console: ConsoleAccess,
    shaders: Vec<asterune_engine::shaders::ShaderOverride>,
    native: Option<asterune_game_core::native::Install>,
    hosted: Option<HostedGame>,
}

impl Sessions {
    fn host(&mut self, port: u16) -> Result<String> {
        let server = host_game(
            &self.launch,
            &self.game,
            &self.bytes,
            self.bundled,
            port,
            self.native,
        )?;
        let endpoint = server.local_endpoint();
        self.hosted = Some(server);
        Ok(endpoint)
    }

    fn switch(
        &mut self,
        switch: &asterune_game_core::SessionSwitch,
    ) -> Result<asterune_engine::EngineConfig> {
        let endpoint = match switch {
            asterune_game_core::SessionSwitch::Join { address } => {
                self.hosted = None;
                address.clone()
            }
            asterune_game_core::SessionSwitch::Host { port } => self.host(*port)?,
        };
        tracing::info!("Moving to the session {switch:?} at {endpoint}");
        Ok(self.config(Some(endpoint)))
    }

    fn config(&self, endpoint: Option<String>) -> asterune_engine::EngineConfig {
        let launch = &self.launch;
        let mut networking = match &endpoint {
            Some(endpoint) => asterune_engine::NetworkConfig::open(endpoint),
            None => asterune_engine::NetworkConfig::offline(),
        };
        networking.listen_port = self.hosted.as_ref().map(HostedGame::port);
        asterune_engine::EngineConfig {
            system: launch.system_options(endpoint.is_none() || self.hosted.is_some()),
            native: self.native,
            restore: None,
            shaders: self.shaders.clone(),
            snapshot_request: None,
            console: Some(self.console),
            vr: if launch.desktop {
                Some(false)
            } else {
                launch.vr.then_some(true)
            },
            vr_required: launch.vr_required,
            launch: asterune_engine::GameLaunch {
                game_name: self.name.clone(),
                place_astx: (!self.bundled).then(|| self.bytes.clone()),
                game_astg: self.bundled.then(|| self.bytes.clone()),
                start_place: launch.start_place.clone(),
                script_source: Some(String::new()),
                join_payload: Default::default(),
                packages: None,
            },
            application: launch.application.clone(),
            player: match (&launch.player, &endpoint) {
                (Some(name), _) => asterune_engine::LocalPlayer::named(name.clone()),
                #[cfg(target_family = "wasm")]
                (None, Some(_)) => {
                    asterune_engine::LocalPlayer::named(asterune_engine::web::visitor_name())
                }
                (None, _) => asterune_engine::LocalPlayer::Standalone {
                    keep_profile: launch.local_profile,
                },
            },
            networking,
            providers: asterune_engine::local_providers(
                launch.application.as_ref(),
                launch.local_storage,
            )
            .with_native_modules(launch.native_modules()),
        }
    }
}

#[cfg(all(feature = "net-udp", not(target_family = "wasm")))]
type HostedGame = host::HostedServer;

#[cfg(all(feature = "net-udp", not(target_family = "wasm")))]
fn host_game(
    launch: &Launch,
    game: &Path,
    bytes: &[u8],
    bundled: bool,
    port: u16,
    native: Option<asterune_game_core::native::Install>,
) -> Result<HostedGame> {
    let place = if bundled {
        asterune_server_core::PlaceSource {
            bundle_bytes: Some(bytes.into()),
            start_place: launch.start_place.clone(),
            ..Default::default()
        }
    } else if launch.content.is_none() {
        asterune_server_core::PlaceSource {
            place_path: Some(game.display().to_string()),
            ..Default::default()
        }
    } else {
        bail!("only a packed game (.astg) can be hosted from its player");
    };
    host::HostedServer::start(place, port, native)
}

#[cfg(not(all(feature = "net-udp", not(target_family = "wasm"))))]
enum HostedGame {}

#[cfg(not(all(feature = "net-udp", not(target_family = "wasm"))))]
impl HostedGame {
    fn local_endpoint(&self) -> String {
        match *self {}
    }

    fn port(&self) -> u16 {
        match *self {}
    }
}

#[cfg(not(all(feature = "net-udp", not(target_family = "wasm"))))]
fn host_game(
    _: &Launch,
    _: &Path,
    _: &[u8],
    _: bool,
    _: u16,
    _: Option<asterune_game_core::native::Install>,
) -> Result<HostedGame> {
    if cfg!(target_family = "wasm") {
        bail!("a web page cannot host a game: run its server and pass --connect");
    }
    bail!("this player was built without networking (the net-udp module): it cannot host")
}

#[cfg(test)]
mod tests {
    use std::ffi::OsString;

    use super::*;

    #[test]
    fn host_flag_parses_port() {
        let launch = parse_args(args(&["game.astg", "--host", "0"]))
            .unwrap()
            .unwrap();
        assert_eq!((launch.host, launch.connect), (Some(0), None));
        assert!(
            parse_args(args(&["--host", "70000"])).is_err(),
            "a port past 65535"
        );
    }

    fn native_launch(platform: &str, allowed: bool) -> Launch {
        use asterune_game_core::capabilities::{Capabilities, Capability};
        let mut manifest = PlayerManifest::new("Natives", GAME_FILE);
        manifest
            .natives
            .push(asterune_game_core::natives::NativeLibrary {
                name: "noise".into(),
                platform: platform.into(),
                file: "natives/noise.so".into(),
                sha256: "00".into(),
            });
        manifest.capabilities = if allowed {
            Capabilities::default().with(Capability::NativeModules)
        } else {
            Capabilities::default()
        };
        let mut launch = Launch::default();
        launch.take_system(&manifest);
        launch.natives_dir = Some(asterune_testkit::scratch("player-natives"));
        launch
    }

    #[test]
    fn natives_skipped_without_capability_or_platform() {
        let here =
            asterune_game_core::natives::platform_key().expect("tests run on an export platform");
        assert!(native_launch(here, false).native_modules().is_empty());
        assert!(
            native_launch("plan9-mips", true)
                .native_modules()
                .is_empty()
        );
    }

    #[test]
    fn native_with_wrong_hash_not_loaded() {
        let here = asterune_game_core::natives::platform_key().unwrap();
        let launch = native_launch(here, true);
        let dir = launch.natives_dir.clone().unwrap().join("natives");
        asterune_platform::fs::create_dir_all(&dir).unwrap();
        asterune_platform::fs::write(dir.join("noise.so"), b"not the shipped library").unwrap();
        assert!(launch.native_modules().is_empty());
    }

    #[test]
    fn exported_content_requires_matching_build() {
        assert!(
            check_build(None, None).is_ok(),
            "an Astra game on a template"
        );
        assert!(
            check_build(Some("sha256:aa"), None).is_ok(),
            "a loose dev run"
        );
        assert!(check_build(Some("sha256:aa"), Some("sha256:aa")).is_ok());
        let other = check_build(Some("sha256:aaaa"), Some("sha256:bbbb")).unwrap_err();
        assert!(other.to_string().contains("another build"), "{other}");
        let generic = check_build(None, Some("sha256:bbbb")).unwrap_err();
        assert!(
            generic.to_string().contains("game's own executable"),
            "{generic}"
        );
    }

    fn args(list: &[&str]) -> impl Iterator<Item = OsString> {
        list.iter()
            .map(OsString::from)
            .collect::<Vec<_>>()
            .into_iter()
    }

    fn scratch(name: &str) -> PathBuf {
        asterune_testkit::scratch(&format!("player-{name}"))
    }

    #[test]
    fn parse_args_path_and_flags() {
        let launch = parse_args(args(&["/tmp/x.astg", "--place", "arena", "--name", "X"]))
            .unwrap()
            .unwrap();
        assert_eq!(launch.game, Some(PathBuf::from("/tmp/x.astg")));
        assert_eq!(launch.start_place.as_deref(), Some("arena"));
        assert_eq!(launch.name.as_deref(), Some("X"));
        assert!(parse_args(args(&["--help"])).unwrap().is_none());
        assert!(parse_args(args(&["--bogus"])).is_err());
        assert!(
            parse_args(args(&["--game"])).is_err(),
            "a flag without its value is refused"
        );
        let joined = parse_args(args(&["--connect", "play.example.com:27015"]))
            .unwrap()
            .unwrap();
        assert_eq!(joined.connect.as_deref(), Some("play.example.com:27015"));
        assert!(
            parse_args(args(&["--connect"])).is_err(),
            "an address is required"
        );
        assert_eq!(
            parse_args(args(&["/tmp/x.astg"])).unwrap().unwrap().connect,
            None,
            "offline by default"
        );
    }

    #[test]
    fn player_manifest_selects_game() {
        let dir = scratch("manifest");
        let mut manifest = PlayerManifest::new("Cold Storage", GAME_FILE);
        manifest.assets = Some("assets".into());
        manifest.start_place = Some("lobby".into());
        asterune_platform::fs::write(
            dir.join(asterune_engine::player::MANIFEST_FILE),
            manifest.to_json(),
        )
        .unwrap();
        asterune_platform::fs::create_dir_all(dir.join("assets")).unwrap();
        let executable = dir.join("player");

        let launch = resolve(Launch::default(), &executable).unwrap();
        assert_eq!(launch.game, Some(dir.join(GAME_FILE)));
        assert_eq!(launch.assets, Some(dir.join("assets")));
        assert_eq!(launch.start_place.as_deref(), Some("lobby"));
        assert_eq!(launch.name.as_deref(), Some("Cold Storage"));
        assert_eq!(
            launch.console,
            Some(ConsoleAccess::Log),
            "an exported game shows players its log unless it says otherwise"
        );

        let launch = resolve(
            Launch {
                start_place: Some("arena".into()),
                ..Launch::default()
            },
            &executable,
        )
        .unwrap();
        assert_eq!(launch.start_place.as_deref(), Some("arena"));
        asterune_platform::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn manifest_controls_console_features() {
        let dir = scratch("console");
        let mut manifest = PlayerManifest::new("Cold Storage", GAME_FILE);
        manifest.console = ConsoleAccess::Off;
        let json = manifest.to_json();
        assert!(json.contains("\"console\": \"off\""), "{json}");
        asterune_platform::fs::write(dir.join(asterune_engine::player::MANIFEST_FILE), json)
            .unwrap();
        let launch = resolve(Launch::default(), &dir.join("player")).unwrap();
        assert_eq!(launch.console, Some(ConsoleAccess::Off));
        asterune_platform::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn vr_only_game_defaults_to_headset() {
        let dir = scratch("vr-only");
        let mut manifest = PlayerManifest::new("Strike Lanes", GAME_FILE);
        manifest.vr = asterune_engine::player::VrSupport::Required;
        asterune_platform::fs::write(
            dir.join(asterune_engine::player::MANIFEST_FILE),
            manifest.to_json(),
        )
        .unwrap();
        let executable = dir.join("player");
        let launch = resolve(Launch::default(), &executable).unwrap();
        assert!(
            launch.vr && launch.vr_required,
            "VR-only starts in the headset"
        );
        let launch = resolve(
            parse_args(args(&["--desktop"])).unwrap().unwrap(),
            &executable,
        )
        .unwrap();
        assert!(!launch.vr && !launch.vr_required, "--desktop overrides it");
        manifest.vr = asterune_engine::player::VrSupport::Supported;
        asterune_platform::fs::write(
            dir.join(asterune_engine::player::MANIFEST_FILE),
            manifest.to_json(),
        )
        .unwrap();
        let launch = resolve(Launch::default(), &executable).unwrap();
        assert!(!launch.vr, "a VR-capable game starts on the desktop");
        let launch = resolve(parse_args(args(&["--vr"])).unwrap().unwrap(), &executable).unwrap();
        assert!(launch.vr && !launch.vr_required);
        asterune_platform::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn double_dash_forwards_game_args() {
        let launch = parse_args(args(&["--vr", "--", "--level", "3", "--vr"]))
            .unwrap()
            .unwrap();
        assert!(launch.vr);
        assert_eq!(launch.arguments, ["--level", "3", "--vr"]);
        assert_eq!(
            launch.system_options(true).arguments,
            ["--level", "3", "--vr"]
        );
    }

    #[test]
    fn manifest_capabilities_reach_engine() {
        use asterune_game_core::capabilities::{Capabilities, Capability, ShippedScripts};
        let dir = scratch("capabilities");
        let executable = dir.join("player");
        let mut manifest = PlayerManifest::new("Tower", GAME_FILE);
        manifest.capabilities = Capabilities::none().with(Capability::ClientHttp);
        manifest.shipped_scripts = Some(vec!["aa".into(), "bb".into()]);
        manifest.remember_window = false;
        asterune_platform::fs::write(
            dir.join(asterune_engine::player::MANIFEST_FILE),
            manifest.to_json(),
        )
        .unwrap();
        let options = resolve(Launch::default(), &executable)
            .unwrap()
            .system_options(false);
        assert_eq!(
            options.capabilities,
            Capabilities::none().with(Capability::ClientHttp)
        );
        assert_eq!(
            options.shipped,
            ShippedScripts::hashes(["aa".into(), "bb".into()])
        );
        assert!(!options.remember_window);

        let unlisted = PlayerManifest::new("Tower", GAME_FILE);
        asterune_platform::fs::write(
            dir.join(asterune_engine::player::MANIFEST_FILE),
            unlisted.to_json(),
        )
        .unwrap();
        let launch = resolve(Launch::default(), &executable).unwrap();
        let options = launch.system_options(true);
        assert_eq!(
            options.shipped,
            ShippedScripts::Exported,
            "no list: the game's own content"
        );
        assert_eq!(
            launch.system_options(false).shipped,
            ShippedScripts::All,
            "no list to know another server's compiled code by"
        );
        assert_eq!(options.capabilities, Capabilities::default());
        assert!(options.remember_window);
        asterune_platform::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn player_uses_game_identity() {
        let dir = scratch("identity");
        let executable = dir.join("player");
        let mut manifest = PlayerManifest::new("Tower Defense", GAME_FILE);
        manifest.app = Some(asterune_engine::player::ApplicationBlock {
            id: "com.example.tower".into(),
            display_name: Some("Tower!".into()),
            version: Some("2.0.0".into()),
            vendor: Some("Example".into()),
        });
        manifest.local_profile = true;
        asterune_platform::fs::write(
            dir.join(asterune_engine::player::MANIFEST_FILE),
            manifest.to_json(),
        )
        .unwrap();
        let launch = resolve(Launch::default(), &executable).unwrap();
        let application = launch.application.expect("an identity");
        assert_eq!(application.application_id, "com.example.tower");
        assert_eq!(application.display_name, "Tower!");
        assert!(!application.is_asterune_client());
        assert!(launch.local_profile);

        let bare = scratch("identity-bare");
        asterune_platform::fs::write(bare.join("Tower.astg"), b"").unwrap();
        let launch = resolve(
            Launch {
                game: Some(bare.join("Tower.astg")),
                ..Launch::default()
            },
            &bare.join("player"),
        )
        .unwrap();
        let application = launch.application.expect("an identity");
        assert_eq!(application.application_id, "game.tower");
        assert!(!application.is_asterune_client());
        assert!(
            !launch.local_profile,
            "a profile is kept only when the game asks"
        );
        asterune_platform::fs::remove_dir_all(dir).unwrap();
        asterune_platform::fs::remove_dir_all(bare).unwrap();
    }

    #[test]
    fn player_runs_without_manifest() {
        let dir = scratch("bare");
        let executable = dir.join("player");
        assert!(
            resolve(Launch::default(), &executable)
                .unwrap_err()
                .to_string()
                .contains("nothing to play")
        );
        asterune_platform::fs::write(dir.join(PLACE_FILE), b"").unwrap();
        let launch = resolve(Launch::default(), &executable).unwrap();
        assert_eq!(launch.game, Some(dir.join(PLACE_FILE)));
        assert_eq!(
            launch.name.as_deref(),
            Some("Game"),
            "a file called place.astx is not a title"
        );

        let elsewhere = scratch("elsewhere");
        asterune_platform::fs::create_dir_all(elsewhere.join("assets")).unwrap();
        let launch = resolve(
            Launch {
                game: Some(elsewhere.join("Tower.astg")),
                ..Launch::default()
            },
            &executable,
        )
        .unwrap();
        assert_eq!(launch.assets, Some(elsewhere.join("assets")));
        assert_eq!(launch.name.as_deref(), Some("Tower"));
        asterune_platform::fs::remove_dir_all(dir).unwrap();
        asterune_platform::fs::remove_dir_all(elsewhere).unwrap();
    }

    fn exported_volume(dir: &Path, key: Option<&asterune_volume::Key>) -> PathBuf {
        let mut manifest = PlayerManifest::new("Cold Storage", GAME_FILE);
        manifest.assets = Some("assets".into());
        manifest.start_place = Some("lobby".into());
        manifest.icon = Some("icon.png".into());
        let mut volume = asterune_volume::Writer::new(asterune_volume::WriteOptions {
            key: key.cloned(),
            ..Default::default()
        });
        let compress = asterune_volume::Packing::Compress;
        volume
            .add_bytes(MANIFEST_FILE, manifest.to_json().into_bytes(), compress)
            .unwrap();
        volume
            .add_bytes(GAME_FILE, b"game".to_vec(), compress)
            .unwrap();
        volume
            .add_bytes("assets/Images/a.png", b"png".to_vec(), compress)
            .unwrap();
        volume
            .add_bytes("icon.png", b"icon".to_vec(), compress)
            .unwrap();
        let path = dir.join("Cold Storage.astv");
        volume
            .write(&asterune_volume::Target::File(path.clone()))
            .unwrap();
        path
    }

    #[test]
    fn exported_game_plays_from_volume() {
        let dir = scratch("volume");
        exported_volume(&dir, None);
        let launch = resolve_with(Launch::default(), &dir.join("Cold Storage"), None).unwrap();
        let content = launch.content.as_ref().expect("the volume was found");
        assert_eq!(content.game, GAME_FILE);
        assert_eq!(content.assets.as_deref(), Some("assets"));
        assert_eq!(launch.name.as_deref(), Some("Cold Storage"));
        assert_eq!(launch.start_place.as_deref(), Some("lobby"));
        assert_eq!(
            launch.application.unwrap().icon,
            Some(asterune_engine::AppIcon::Png(b"icon".to_vec().into()))
        );
        asterune_platform::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn sealed_player_rejects_foreign_volume() {
        let dir = scratch("sealed");
        let key = asterune_volume::Key::generate().unwrap();
        exported_volume(&dir, Some(&key));
        let executable = dir.join("Cold Storage");
        let sealed = || {
            Some(keyslot::Filled {
                key: key.clone(),
                flags: keyslot::FLAG_LOCKED,
            })
        };

        let launch = resolve_with(Launch::default(), &executable, sealed()).unwrap();
        assert!(launch.content.unwrap().volume.is_sealed());

        let elsewhere = Launch {
            game: Some(dir.join("other.astg")),
            ..Launch::default()
        };
        let refused = resolve_with(elsewhere, &executable, sealed()).unwrap_err();
        assert!(
            refused.to_string().contains("only the content"),
            "{refused}"
        );

        assert!(
            resolve_with(Launch::default(), &executable, None).is_err(),
            "a development player cannot open a sealed game"
        );

        let wrong = Some(keyslot::Filled {
            key: asterune_volume::Key::generate().unwrap(),
            flags: keyslot::FLAG_LOCKED,
        });
        assert!(resolve_with(Launch::default(), &executable, wrong).is_err());

        let missing =
            resolve_with(Launch::default(), &dir.join("Elsewhere"), sealed()).unwrap_err();
        assert!(missing.to_string().contains("missing"), "{missing}");
        asterune_platform::fs::remove_dir_all(dir).unwrap();
    }
}
