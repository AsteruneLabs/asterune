pub mod archive;
pub mod http;
pub mod install;
pub mod policy;
pub mod state;
pub mod studio;

use std::ffi::OsString;
use std::path::{Path, PathBuf};
use std::sync::atomic::AtomicBool;

use asterune_version::{Build, Version};

pub use self::http::Progress;
pub use self::install::{Install, Manager};
pub use self::policy::{Mode, Policy, Source};
pub use self::state::State;

use crate::decide::{self, Decision, Situation};
use crate::layout;
use crate::manifest::{self, Format, Manifest, Release};

pub const OFFICIAL_FALLBACK: &str = "https://asterunelabs.github.io/asterune-updates";
const MANIFEST_LIMIT: u64 = 4 << 20;

#[derive(Debug)]
pub enum Error {
    Unavailable(String),
    Network(String),
    Verify(String),
    Io(std::io::Error),
    Cancelled,
}

impl std::fmt::Display for Error {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Error::Unavailable(why) => f.write_str(why),
            Error::Network(error) => write!(f, "could not reach the update service: {error}"),
            Error::Verify(error) => write!(f, "the update did not check out: {error}"),
            Error::Io(error) => error.fmt(f),
            Error::Cancelled => f.write_str("cancelled"),
        }
    }
}

impl std::error::Error for Error {}

impl From<std::io::Error> for Error {
    fn from(error: std::io::Error) -> Self {
        Error::Io(error)
    }
}

impl From<manifest::VerifyError> for Error {
    fn from(error: manifest::VerifyError) -> Self {
        Error::Verify(error.to_string())
    }
}

#[derive(Clone, Debug)]
pub struct Checked {
    pub manifest: Manifest,
    pub decision: Decision,
    pub counted: Option<&'static str>,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Startup {
    pub updated_from: Option<Version>,
    pub notes: Option<state::Notes>,
    pub rolled_back_from: Option<Version>,
    pub relaunch: Option<PathBuf>,
}

pub struct Updater {
    pub build: Build,
    pub directory: PathBuf,
    pub install: Install,
    url: Option<String>,
    key: Option<&'static str>,
    counted: bool,
}

pub fn config_dir(build: &Build) -> Option<PathBuf> {
    config_dir_named(build.settings_folder())
}

pub fn hold_running_build() {
    static HELD: std::sync::OnceLock<Option<asterune_platform::fs::File>> =
        std::sync::OnceLock::new();
    HELD.get_or_init(|| {
        let executable = std::env::current_exe().ok()?;
        let executable = asterune_fs::canonicalize(&executable).unwrap_or(executable);
        let (root, version) = layout::install_of(&executable)?;
        layout::hold(&root, &format!("app-{version}")).ok()
    });
}

pub fn config_dir_named(folder: &str) -> Option<PathBuf> {
    Some(if cfg!(target_os = "windows") {
        PathBuf::from(std::env::var_os("APPDATA")?).join(folder)
    } else if cfg!(target_os = "macos") {
        PathBuf::from(std::env::var_os("HOME")?)
            .join("Library")
            .join("Application Support")
            .join(folder)
    } else {
        std::env::var_os("XDG_CONFIG_HOME")
            .filter(|value| !value.is_empty())
            .map(PathBuf::from)
            .or_else(|| std::env::var_os("HOME").map(|home| PathBuf::from(home).join(".config")))?
            .join(folder)
    })
}

impl Updater {
    pub fn for_app(build: Build, directory: PathBuf) -> Self {
        Self::new(build, directory, install::detect_app())
    }

    pub fn for_binary(build: Build, directory: PathBuf) -> Self {
        Self::new(build, directory, install::detect_binary())
    }

    pub fn new(build: Build, directory: PathBuf, install: Install) -> Self {
        let url = asterune_env::UPDATE_URL
            .string()
            .or_else(|| build.updates.map(|updates| updates.url.to_owned()));
        Self {
            key: build.updates.map(|updates| updates.key),
            build,
            directory,
            install,
            url,
            counted: true,
        }
    }

    pub fn uncounted(mut self) -> Self {
        self.counted = false;
        self
    }

    pub fn unavailable(&self) -> Option<&'static str> {
        if self.build.channel == asterune_version::Channel::Dev {
            return Some("a local build does not update");
        }
        if self.key.is_none() || self.url.is_none() {
            return Some("this build has no update service");
        }
        None
    }

    pub fn state(&self) -> State {
        State::read(&self.directory)
    }

    fn downloads(&self) -> PathBuf {
        self.directory.join("downloads")
    }

    fn bases(&self) -> Vec<String> {
        let mut bases: Vec<String> = self
            .url
            .iter()
            .map(|url| url.trim_end_matches('/').to_owned())
            .collect();
        if self.build.official && asterune_env::UPDATE_URL.string().is_none() {
            bases.push(OFFICIAL_FALLBACK.to_owned());
        }
        bases
    }

    pub fn check(&self, manual: bool) -> Result<Checked, Error> {
        if let Some(why) = self.unavailable() {
            return Err(Error::Unavailable(why.to_owned()));
        }
        let key = self.key.expect("checked above");
        let _lock = self.lock("check.lock", true)?;
        let now = crate::time::now();
        let mut state = self.state();
        let bucket = state.bucket();
        let flag = (!manual && self.counted)
            .then(|| state.counted.flag(now))
            .flatten();
        let client = http::client()?;
        let channel = self.build.channel.id();
        let (os, arch) = os_arch();
        let mut last_error = None;
        let mut counted = None;
        for (index, base) in self.bases().into_iter().enumerate() {
            let primary = index == 0;
            let mut query = format!("version={}&os={os}&arch={arch}", self.build.version);
            if let Some(flag) = flag.filter(|_| primary) {
                query.push_str("&count=");
                query.push_str(flag);
            }
            let fetched = http::fetch(
                &client,
                &format!("{base}/channels/{channel}.json?{query}"),
                MANIFEST_LIMIT,
            )
            .inspect(|_| {
                if primary {
                    counted = flag;
                }
            })
            .and_then(|bytes| {
                let signature = http::fetch(
                    &client,
                    &format!("{base}/channels/{channel}.json.minisig"),
                    4096,
                )?;
                Ok((bytes, signature))
            });
            let (bytes, signature) = match fetched {
                Ok(fetched) => fetched,
                Err(error) => {
                    last_error = Some(error);
                    continue;
                }
            };
            let signature = String::from_utf8_lossy(&signature);
            let manifest = match manifest::verify(
                &bytes,
                &signature,
                key,
                self.build.channel,
                now,
                state.last_issued,
            ) {
                Ok(manifest) => manifest,
                Err(error) => {
                    last_error = Some(error.into());
                    continue;
                }
            };
            let issued = manifest.issued_at()?;
            let mut decision = decide::decide(
                &manifest,
                &Situation {
                    current: self.build.version,
                    target: crate::target::current(),
                    bucket,
                    manual,
                },
            );
            if let Decision::Update(release) = &decision
                && !manual
                && state
                    .skipped
                    .is_some_and(|skipped| release.version <= skipped)
            {
                decision = Decision::UpToDate;
            }
            let available = match &decision {
                Decision::Update(release) | Decision::Download(release) => Some(release.version),
                _ => None,
            };
            State::update(&self.directory, |state| {
                state.bucket.get_or_insert(bucket);
                state.last_issued = Some(state.last_issued.map_or(issued, |last| last.max(issued)));
                if counted.is_some() {
                    state.counted.record(now);
                }
                state.last_check = Some(now);
                state.available = available;
            })?;
            return Ok(Checked {
                manifest,
                decision,
                counted,
            });
        }
        if counted.is_some() {
            State::update(&self.directory, |state| state.counted.record(now))?;
        }
        Err(last_error.unwrap_or_else(|| Error::Network("no update service".to_owned())))
    }

    pub fn stage(
        &self,
        release: &Release,
        progress: &mut dyn FnMut(Progress),
        cancel: &AtomicBool,
    ) -> Result<state::Staged, Error> {
        let target = release.target(crate::target::current()).ok_or_else(|| {
            Error::Unavailable(format!(
                "{} has no build for {}",
                release.version,
                crate::target::current()
            ))
        })?;
        let _lock = self.lock("stage.lock", false)?;
        if let Some(staged) = self
            .staged()
            .filter(|staged| staged.version == release.version)
        {
            return Ok(staged);
        }
        let client = http::client()?;
        let downloads = self.downloads();
        asterune_platform::fs::create_dir_all(&downloads)?;
        let rollback = release.version < self.build.version;
        let staged = match &self.install {
            Install::Directory { root, version } => {
                let app = layout::app_dir(root, &release.version);
                if !asterune_platform::fs::is_dir(&app) {
                    let partial = layout::partial_dir(root, &release.version);
                    // A launcher started meanwhile must not prune it.
                    let _unpacking =
                        layout::hold(root, &format!("app-{}.partial", release.version))?;
                    let _ = asterune_platform::fs::remove_dir_all(&partial);
                    let delta = self
                        .try_delta_folder(
                            &client,
                            target,
                            &layout::app_dir(root, version),
                            &partial,
                            progress,
                            cancel,
                        )
                        .unwrap_or_else(|error| {
                            log(&format!(
                                "delta update failed, downloading the whole build: {error}"
                            ));
                            false
                        });
                    if !delta {
                        let _ = asterune_platform::fs::remove_dir_all(&partial);
                        let format = if cfg!(windows) {
                            Format::ZIP
                        } else {
                            Format::TAR_ZST
                        };
                        let artifact = target.full.get(format).ok_or_else(|| {
                            Error::Unavailable(format!("{} has no {format}", release.version))
                        })?;
                        let file = downloads.join(file_name(&artifact.url));
                        http::download(&client, artifact, &file, progress, cancel)?;
                        let name = format!("app-{}", release.version);
                        archive::unpack(&file, &archive::under(|part| part == name, &partial))?;
                        let _ = asterune_platform::fs::remove_file(&file);
                    }
                    asterune_platform::fs::rename(&partial, &app)?;
                }
                self.refresh_launcher(root, &app);
                layout::stage(root, release.version)?;
                state::Staged {
                    version: release.version,
                    path: app,
                    rollback,
                }
            }
            Install::MacApp { bundle } => {
                let staged_root = self.directory.join("staged");
                let _ = asterune_platform::fs::remove_dir_all(&staged_root);
                asterune_platform::fs::create_dir_all(&staged_root)?;
                let name = bundle.file_name().unwrap_or_default().to_owned();
                let staged = staged_root.join(&name);
                let partial = staged_root.join("partial.app");
                let delta = self
                    .try_delta_folder(&client, target, bundle, &partial, progress, cancel)
                    .unwrap_or(false);
                if !delta {
                    let _ = asterune_platform::fs::remove_dir_all(&partial);
                    let artifact = target.full.get(Format::APP).ok_or_else(|| {
                        Error::Unavailable(format!("{} has no {}", release.version, Format::APP))
                    })?;
                    let file = downloads.join(file_name(&artifact.url));
                    http::download(&client, artifact, &file, progress, cancel)?;
                    archive::unpack(
                        &file,
                        &archive::under(|part| part.ends_with(".app"), &partial),
                    )?;
                    let _ = asterune_platform::fs::remove_file(&file);
                }
                asterune_platform::fs::rename(&partial, &staged)?;
                state::Staged {
                    version: release.version,
                    path: staged,
                    rollback,
                }
            }
            Install::AppImage { file } => {
                let artifact = target.full.get(Format::APPIMAGE).ok_or_else(|| {
                    Error::Unavailable(format!("{} has no AppImage", release.version))
                })?;
                let staged = sibling(file, ".new");
                let _ = asterune_platform::fs::remove_file(&staged);
                let patched = target
                    .delta(&self.build.version, "appimage")
                    .and_then(|delta| {
                        let pack = downloads.join(file_name(&delta.artifact.url));
                        http::download(&client, &delta.artifact, &pack, progress, cancel).ok()?;
                        let reference = asterune_platform::fs::read(file).ok()?;
                        let patch = asterune_platform::fs::read(&pack).ok()?;
                        let _ = asterune_platform::fs::remove_file(&pack);
                        let data = crate::pack::unpatch(&reference, &patch, artifact.size).ok()?;
                        (http::sha256(&data) == artifact.sha256).then_some(data)
                    });
                match patched {
                    Some(data) => asterune_platform::fs::write(&staged, data)?,
                    None => http::download(&client, artifact, &staged, progress, cancel)?,
                }
                crate::files::set_executable(&staged, true)?;
                state::Staged {
                    version: release.version,
                    path: staged,
                    rollback,
                }
            }
            Install::Binary { file } => {
                let artifact = target
                    .full
                    .get(Format::CLI)
                    .ok_or_else(|| Error::Unavailable(format!("{} has no CLI", release.version)))?;
                let archive_file = downloads.join(file_name(&artifact.url));
                http::download(&client, artifact, &archive_file, progress, cancel)?;
                let staged = sibling(file, ".new");
                let binary = file.file_name().unwrap_or_default().to_owned();
                let into = staged.clone();
                let route = move |path: &Path| {
                    (path.file_name() == Some(binary.as_os_str())).then(|| into.clone())
                };
                if archive::unpack(&archive_file, &route)? == 0 {
                    return Err(Error::Verify(
                        "the CLI archive holds no asterune binary".to_owned(),
                    ));
                }
                let _ = asterune_platform::fs::remove_file(&archive_file);
                crate::files::set_executable(&staged, true)?;
                state::Staged {
                    version: release.version,
                    path: staged,
                    rollback,
                }
            }
            Install::Managed(manager) => {
                return Err(Error::Unavailable(format!(
                    "update with {}",
                    manager.name()
                )));
            }
            Install::Unmanaged => {
                return Err(Error::Unavailable(
                    "this copy was not installed, so it cannot update itself".to_owned(),
                ));
            }
        };
        let notes = state::Notes {
            version: release.version,
            notes: release.notes.clone(),
            url: release.notes_url.clone(),
        };
        State::update(&self.directory, |state| {
            state.staged = Some(staged.clone());
            if !rollback {
                state.keep_notes(notes);
            }
        })?;
        Ok(staged)
    }

    fn try_delta_folder(
        &self,
        client: &http::Client,
        target: &manifest::Target,
        current: &Path,
        out: &Path,
        progress: &mut dyn FnMut(Progress),
        cancel: &AtomicBool,
    ) -> Result<bool, Error> {
        let (Some(files), Some(delta)) = (
            target.files.as_ref(),
            target.delta(&self.build.version, "app"),
        ) else {
            return Ok(false);
        };
        let downloads = self.downloads();
        let list_file =
            downloads.join(format!("files-{}.json", http::sha256(files.url.as_bytes())));
        http::download(client, files, &list_file, &mut |_| {}, cancel)?;
        let list: crate::files::FileList =
            serde_json::from_slice(&asterune_platform::fs::read(&list_file)?)
                .map_err(|error| Error::Verify(format!("files.json: {error}")))?;
        let _ = asterune_platform::fs::remove_file(&list_file);
        let pack_file = downloads.join(file_name(&delta.artifact.url));
        http::download(client, &delta.artifact, &pack_file, progress, cancel)?;
        let pack = asterune_platform::fs::read(&pack_file)?;
        let _ = asterune_platform::fs::remove_file(&pack_file);
        crate::pack::apply(current, &pack, &list, out)?;
        Ok(true)
    }

    fn refresh_launcher(&self, root: &Path, app: &Path) {
        let name = if cfg!(windows) {
            "launcher.exe"
        } else {
            "launcher"
        };
        let fresh = app.join(name);
        let Some(top) = launcher_path(root) else {
            return;
        };
        if !asterune_platform::fs::is_file(&fresh) {
            return;
        }
        let same =
            asterune_platform::fs::read(&fresh).ok() == asterune_platform::fs::read(&top).ok();
        if !same {
            let temporary = sibling(&top, ".new");
            if asterune_platform::fs::copy(&fresh, &temporary).is_ok() {
                let _ = crate::files::set_executable(&temporary, true);
                let old = sibling(&top, ".old");
                let _ = asterune_platform::fs::remove_file(&old);
                let _ = asterune_platform::fs::rename(&top, &old);
                if asterune_platform::fs::rename(&temporary, &top).is_err() {
                    let _ = asterune_platform::fs::rename(&old, &top);
                }
            }
        }
    }

    fn lock(&self, name: &str, wait: bool) -> Result<asterune_platform::fs::File, Error> {
        asterune_platform::fs::create_dir_all(&self.directory)?;
        let file = asterune_platform::fs::OpenOptions::new()
            .create(true)
            .truncate(false)
            .write(true)
            .open(self.directory.join(name))?;
        if wait {
            file.lock()?;
        } else {
            match file.try_lock() {
                Ok(()) => {}
                Err(asterune_platform::fs::TryLockError::WouldBlock) => {
                    return Err(Error::Unavailable(
                        "another Studio window is downloading the update".to_owned(),
                    ));
                }
                Err(asterune_platform::fs::TryLockError::Error(error)) => return Err(error.into()),
            }
        }
        Ok(file)
    }

    pub fn staged(&self) -> Option<state::Staged> {
        let staged = self.state().staged?;
        let waiting = match &self.install {
            Install::Directory { root, .. } => {
                layout::read(root).ok()?.staged == Some(staged.version)
            }
            _ => asterune_platform::fs::exists(&staged.path),
        };
        (waiting && staged.version != self.build.version).then_some(staged)
    }

    /// Switches to the staged build and starts it with `args`; the caller
    /// exits straight after. Never call with unsaved work, a playtest or an
    /// export running.
    pub fn restart(&self, args: &[OsString]) -> Result<(), Error> {
        let staged = self
            .staged()
            .ok_or_else(|| Error::Unavailable("no update is waiting".to_owned()))?;
        match &self.install {
            Install::Directory { root, .. } => {
                let launcher = launcher_path(root)
                    .ok_or_else(|| Error::Unavailable("this install has no launcher".to_owned()))?;
                spawn(&launcher, args)?;
            }
            Install::AppImage { file } => {
                self.swap_appimage(file, &staged)?;
                spawn(file, args)?;
            }
            Install::MacApp { bundle } => {
                self.spawn_mac_helper(bundle, &staged, true, args)?;
            }
            Install::Binary { .. } | Install::Managed(_) | Install::Unmanaged => {
                return Err(Error::Unavailable(
                    "this install restarts by itself".to_owned(),
                ));
            }
        }
        Ok(())
    }

    pub fn apply_on_exit(&self) {
        let Some(staged) = self.staged() else {
            return;
        };
        let result = match &self.install {
            Install::AppImage { file } => self.swap_appimage(file, &staged),
            Install::MacApp { bundle } => self.spawn_mac_helper(bundle, &staged, false, &[]),
            _ => Ok(()),
        };
        if let Err(error) = result {
            log(&format!("could not apply the update on exit: {error}"));
        }
    }

    fn swap_appimage(&self, file: &Path, staged: &state::Staged) -> Result<(), Error> {
        let previous = sibling(file, ".previous");
        if staged.path == previous {
            let swap = sibling(file, ".swap");
            asterune_platform::fs::rename(file, &swap)?;
            asterune_platform::fs::rename(&previous, file)?;
            asterune_platform::fs::rename(&swap, &previous)?;
        } else {
            let _ = asterune_platform::fs::remove_file(&previous);
            asterune_platform::fs::rename(file, &previous)?;
            asterune_platform::fs::rename(&staged.path, file)?;
        }
        record_switch(
            &self.directory,
            self.build.version,
            staged.version,
            staged.rollback,
        )?;
        Ok(())
    }

    fn previous_bundle_dir(&self) -> PathBuf {
        self.directory.join("previous")
    }

    fn spawn_mac_helper(
        &self,
        bundle: &Path,
        staged: &state::Staged,
        relaunch: bool,
        args: &[OsString],
    ) -> Result<(), Error> {
        let helper = staged
            .path
            .join("Contents")
            .join("MacOS")
            .join(std::env::current_exe()?.file_name().unwrap_or_default());
        let mut command: Vec<OsString> = vec![
            "update-helper".into(),
            "swap".into(),
            "--wait".into(),
            asterune_platform::process_id().to_string().into(),
            "--bundle".into(),
            bundle.into(),
            "--staged".into(),
            staged.path.clone().into(),
            "--previous".into(),
            self.previous_bundle_dir().into(),
            "--state".into(),
            self.directory.clone().into(),
            "--from".into(),
            self.build.version.to_string().into(),
            "--to".into(),
            staged.version.to_string().into(),
        ];
        if staged.rollback {
            command.push("--rollback".into());
        }
        if relaunch {
            command.push("--open".into());
            command.push("--".into());
            command.extend(args.iter().cloned());
        }
        spawn(&helper, &command)?;
        Ok(())
    }

    pub fn local_rollback(&self) -> Option<Version> {
        match &self.install {
            Install::Directory { root, .. } => {
                let state = layout::read(root).ok()?;
                state.previous.filter(|previous| {
                    asterune_platform::fs::is_dir(layout::app_dir(root, previous))
                })
            }
            Install::AppImage { file } => {
                let state = self.state();
                state
                    .previous
                    .filter(|_| asterune_platform::fs::is_file(sibling(file, ".previous")))
            }
            Install::MacApp { bundle } => {
                let state = self.state();
                let name = bundle.file_name()?;
                state.previous.filter(|_| {
                    asterune_platform::fs::is_dir(self.previous_bundle_dir().join(name))
                })
            }
            _ => None,
        }
    }

    pub fn stage_rollback(&self) -> Result<state::Staged, Error> {
        let version = self
            .local_rollback()
            .ok_or_else(|| Error::Unavailable("no earlier build is kept".to_owned()))?;
        let path = match &self.install {
            Install::Directory { root, .. } => {
                layout::stage(root, version)?;
                layout::app_dir(root, &version)
            }
            Install::AppImage { file } => sibling(file, ".previous"),
            Install::MacApp { bundle } => self
                .previous_bundle_dir()
                .join(bundle.file_name().unwrap_or_default()),
            _ => unreachable!("local_rollback answers only for these"),
        };
        let staged = state::Staged {
            version,
            path,
            rollback: true,
        };
        let from = self.build.version;
        State::update(&self.directory, |state| {
            state.staged = Some(staged.clone());
            state.skipped = Some(from);
        })?;
        Ok(staged)
    }

    pub fn startup(&self, counting: bool) -> Startup {
        let mut startup = Startup::default();
        let current = self.build.version;
        let rolled_back = match &self.install {
            Install::Directory { root, .. } => {
                if counting && let Err(error) = layout::count_start(root, current) {
                    log(&format!("could not count this start: {error}"));
                }
                layout::take_rolled_back(root).unwrap_or_else(|error| {
                    if error.kind() != std::io::ErrorKind::NotFound {
                        log(&format!("could not read the install's state: {error}"));
                    }
                    None
                })
            }
            _ => None,
        };
        let mut relaunch = None;
        let result = State::update(&self.directory, |state| {
            if let Some(last) = state.last_run.filter(|last| *last < current) {
                startup.updated_from = Some(last);
                startup.notes = state.notes_for(&current).cloned();
            }
            if state
                .staged
                .as_ref()
                .is_some_and(|staged| staged.version == current)
            {
                state.staged = None;
            }
            if let Some(from) = rolled_back {
                startup.rolled_back_from = Some(from);
                state.skipped = Some(from);
            }
            if let Some(health) = state
                .health
                .as_mut()
                .filter(|health| counting && health.version == current && !health.healthy)
            {
                health.attempts += 1;
                if health.attempts > layout::GIVE_UP && state.previous.is_some() {
                    relaunch = Some(());
                }
            }
            state.last_run = Some(current);
        });
        if let Err(error) = result {
            log(&format!("could not read the update state: {error}"));
        }
        if relaunch.is_some() {
            match self.automatic_rollback() {
                Ok(path) => {
                    startup.rolled_back_from = Some(current);
                    startup.relaunch = Some(path);
                }
                Err(error) => log(&format!("could not go back to the previous build: {error}")),
            }
        }
        startup
    }

    fn automatic_rollback(&self) -> Result<PathBuf, Error> {
        let staged = self.stage_rollback()?;
        match &self.install {
            Install::AppImage { file } => {
                self.swap_appimage(file, &staged)?;
                Ok(file.clone())
            }
            Install::MacApp { bundle } => {
                self.spawn_mac_helper(bundle, &staged, true, &[])?;
                Ok(bundle.clone())
            }
            _ => Err(Error::Unavailable("rolled back by the launcher".to_owned())),
        }
    }

    pub fn mark_healthy(&self) {
        let result = match &self.install {
            Install::Directory { root, .. } => {
                layout::mark_healthy(root, self.build.version).map_err(Error::from)
            }
            _ => State::update(&self.directory, |state| {
                if let Some(health) = state
                    .health
                    .as_mut()
                    .filter(|health| health.version == self.build.version)
                {
                    health.healthy = true;
                    health.attempts = 0;
                }
            })
            .map_err(Error::from),
        };
        if let Err(error) = result {
            log(&format!("could not mark this build healthy: {error}"));
        }
    }

    pub fn replace_binary(&self) -> Result<Version, Error> {
        let Install::Binary { file } = &self.install else {
            return Err(Error::Unavailable("not a single binary".to_owned()));
        };
        let staged = self
            .state()
            .staged
            .filter(|staged| asterune_platform::fs::is_file(&staged.path))
            .ok_or_else(|| Error::Unavailable("no update is waiting".to_owned()))?;
        if cfg!(windows) {
            let old = sibling(file, ".old");
            let _ = asterune_platform::fs::remove_file(&old);
            asterune_platform::fs::rename(file, &old)?;
        }
        asterune_platform::fs::rename(&staged.path, file)?;
        let from = self.build.version;
        State::update(&self.directory, |state| {
            state.staged = None;
            state.previous = Some(from);
        })?;
        Ok(staged.version)
    }
}

fn record_switch(
    directory: &Path,
    from: Version,
    to: Version,
    rollback: bool,
) -> Result<(), Error> {
    State::update(directory, |state| {
        state.staged = None;
        state.previous = Some(from);
        if rollback {
            state.skipped = Some(from);
        }
        state.health = (!rollback).then_some(state::Health {
            version: to,
            healthy: false,
            attempts: 0,
        });
    })?;
    Ok(())
}

pub fn run_helper(args: &[OsString]) -> Result<(), Error> {
    let mut wait = None;
    let mut bundle = None;
    let mut staged = None;
    let mut previous = None;
    let mut directory = None;
    let mut from = None;
    let mut to = None;
    let mut rollback = false;
    let mut open = false;
    let mut rest = Vec::new();
    let mut iter = args.iter();
    while let Some(arg) = iter.next() {
        match arg.to_str() {
            Some("swap") => {}
            Some("--wait") => {
                wait = iter
                    .next()
                    .and_then(|pid| pid.to_str()?.parse::<u32>().ok())
            }
            Some("--bundle") => bundle = iter.next().map(PathBuf::from),
            Some("--staged") => staged = iter.next().map(PathBuf::from),
            Some("--previous") => previous = iter.next().map(PathBuf::from),
            Some("--state") => directory = iter.next().map(PathBuf::from),
            Some("--from") => from = iter.next().and_then(|v| Version::parse(v.to_str()?).ok()),
            Some("--to") => to = iter.next().and_then(|v| Version::parse(v.to_str()?).ok()),
            Some("--rollback") => rollback = true,
            Some("--open") => open = true,
            Some("--") => {
                rest.extend(iter.by_ref().cloned());
            }
            _ => {
                return Err(Error::Unavailable(format!(
                    "update-helper: unknown argument {arg:?}"
                )));
            }
        }
    }
    let (Some(bundle), Some(staged), Some(previous), Some(directory), Some(from), Some(to)) =
        (bundle, staged, previous, directory, from, to)
    else {
        return Err(Error::Unavailable(
            "update-helper swap --bundle --staged --previous --state --from --to".to_owned(),
        ));
    };
    let open_bundle = |bundle: &Path| -> std::io::Result<()> {
        let mut command = std::process::Command::new("open");
        command.arg("-n").arg(bundle);
        if !rest.is_empty() {
            command.arg("--args").args(&rest);
        }
        command.spawn().map(drop)
    };
    let deadline =
        asterune_platform::time::Instant::now() + asterune_platform::time::Duration::from_secs(120);
    while wait.is_some_and(running) || bundle_in_use(&bundle) {
        if asterune_platform::time::Instant::now() >= deadline {
            if open {
                open_bundle(&bundle)?;
            }
            return Err(Error::Unavailable(
                "update-helper: Studio is still running".to_owned(),
            ));
        }
        asterune_platform::thread::sleep(asterune_platform::time::Duration::from_millis(100));
    }
    asterune_platform::fs::create_dir_all(&directory)?;
    let lock = asterune_platform::fs::OpenOptions::new()
        .create(true)
        .truncate(false)
        .write(true)
        .open(directory.join("swap.lock"))?;
    lock.lock()?;
    let waiting = State::read(&directory)
        .staged
        .is_some_and(|waiting| waiting.version == to);
    if !waiting || !asterune_platform::fs::exists(&staged) {
        if open {
            open_bundle(&bundle)?;
        }
        return Ok(());
    }
    asterune_platform::fs::create_dir_all(&previous)?;
    let kept = previous.join(bundle.file_name().unwrap_or_default());
    if staged == kept {
        let swap = previous.join("swap.app");
        let _ = asterune_platform::fs::remove_dir_all(&swap);
        asterune_platform::fs::rename(&bundle, &swap)?;
        if let Err(error) = asterune_platform::fs::rename(&kept, &bundle) {
            asterune_platform::fs::rename(&swap, &bundle)?;
            return Err(error.into());
        }
        asterune_platform::fs::rename(&swap, &kept)?;
    } else {
        let _ = asterune_platform::fs::remove_dir_all(&kept);
        move_dir(&bundle, &kept)?;
        if let Err(error) = move_dir(&staged, &bundle) {
            let _ = asterune_platform::fs::remove_dir_all(&bundle);
            move_dir(&kept, &bundle)?;
            return Err(error.into());
        }
    }
    record_switch(&directory, from, to, rollback)?;
    if open {
        open_bundle(&bundle)?;
    }
    Ok(())
}

fn move_dir(from: &Path, to: &Path) -> std::io::Result<()> {
    match asterune_platform::fs::rename(from, to) {
        Ok(()) => Ok(()),
        Err(_) => {
            copy_tree(from, to)?;
            asterune_platform::fs::remove_dir_all(from)
        }
    }
}

fn copy_tree(from: &Path, to: &Path) -> std::io::Result<()> {
    asterune_platform::fs::create_dir_all(to)?;
    for entry in asterune_platform::fs::read_dir(from)? {
        let entry = entry?;
        let kind = entry.file_type()?;
        let destination = to.join(entry.file_name());
        if kind.is_symlink() {
            let target = asterune_platform::fs::read_link(entry.path())?;
            crate::files::write_link(&destination, &target.to_string_lossy())?;
        } else if kind.is_dir() {
            copy_tree(&entry.path(), &destination)?;
        } else {
            asterune_platform::fs::copy(entry.path(), destination)?;
        }
    }
    Ok(())
}

#[cfg(unix)]
fn running(pid: u32) -> bool {
    std::process::Command::new("kill")
        .args(["-0", &pid.to_string()])
        .stderr(std::process::Stdio::null())
        .status()
        .is_ok_and(|status| status.success())
}

#[cfg(not(unix))]
fn running(_: u32) -> bool {
    false
}

fn bundle_in_use(bundle: &Path) -> bool {
    let inside = bundle.join("Contents").join("MacOS");
    let pattern: String = inside
        .to_string_lossy()
        .chars()
        .flat_map(|c| {
            let special = "\\^$.|?*+()[]{}".contains(c);
            special.then_some('\\').into_iter().chain([c])
        })
        .collect();
    std::process::Command::new("pgrep")
        .args(["-f", "--", &format!("^{pattern}/")])
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .status()
        .is_ok_and(|status| status.success())
}

pub fn lasting_executable() -> std::io::Result<PathBuf> {
    let executable = std::env::current_exe()?;
    let executable = asterune_fs::canonicalize(&executable).unwrap_or(executable);
    Ok(
        match install::detect_app_at(&executable, &install::Environment::current()) {
            Install::Directory { root, .. } => launcher_path(&root).unwrap_or(executable),
            Install::AppImage { file } => file,
            _ => executable,
        },
    )
}

pub fn launcher_path(root: &Path) -> Option<PathBuf> {
    let candidates: &[&str] = if cfg!(windows) {
        &[
            "Asterune Studio.exe",
            "Asterune Studio Beta.exe",
            "Asterune Studio Nightly.exe",
        ]
    } else {
        &[
            "asterune-studio",
            "asterune-studio-beta",
            "asterune-studio-nightly",
        ]
    };
    candidates
        .iter()
        .map(|name| root.join(name))
        .find(|path| asterune_platform::fs::is_file(path))
}

fn spawn(program: &Path, args: &[OsString]) -> Result<(), Error> {
    let mut command = std::process::Command::new(program);
    command
        .args(args)
        .env_remove(asterune_env::STUDIO_CONTINUED.name());
    asterune_spawn::detached(&mut command)?;
    Ok(())
}

fn sibling(file: &Path, suffix: &str) -> PathBuf {
    let mut name = file.file_name().unwrap_or_default().to_os_string();
    name.push(suffix);
    file.with_file_name(name)
}

fn file_name(url: &str) -> String {
    let name = url.rsplit('/').next().unwrap_or("download");
    let name = name.split(['?', '#']).next().unwrap_or("download");
    if name.is_empty() || name.contains("..") {
        "download".to_owned()
    } else {
        name.to_owned()
    }
}

pub fn os_arch() -> (&'static str, &'static str) {
    (std::env::consts::OS, std::env::consts::ARCH)
}

fn log(message: &str) {
    tracing::warn!(target: "asterune::update", "{message}");
}
