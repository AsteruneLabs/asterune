use std::collections::{HashSet, VecDeque};
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use anyhow::{Context, Result, anyhow, bail};
use asterune_build::native::{
    self, BuildError, BuildEvent, BuildOptions, CargoStatus, Diagnostic, Level, NativeProject,
    Profile, Role, Sdk,
};

use asterune_update::client::studio;

use crate::args::{Matches, usage_error};
use crate::project::{self, shown};
use crate::ui::progress::Progress;
use crate::ui::style;
use crate::ui::widgets::{self, Status};
use crate::ui::{self, term, text};
use crate::{errln, outln, say};

struct Flags {
    dir: PathBuf,
    roles: Vec<Role>,
    profile: Profile,
    locked: bool,
    json: bool,
    passthrough: Vec<String>,
    android: bool,
    abis: Vec<native::android::Abi>,
    desktop: Option<native::desktop::Desktop>,
    watch: bool,
}

fn flags(m: &Matches, default_roles: &[Role]) -> Result<Flags> {
    let roles = match m.value("role") {
        None => default_roles.to_vec(),
        Some("all") => Role::ALL.to_vec(),
        Some(role) => vec![Role::parse(role).expect("the table takes only roles")],
    };
    let (mut android, mut desktop) = (false, None);
    match m.value("target") {
        None | Some("host") => {}
        Some("android") => android = true,
        Some(key) => {
            desktop = Some(native::desktop::Desktop::parse(key).ok_or_else(|| {
                usage_error(
                    &m.path,
                    format!(
                        "--target needs host, android, {}, not {key:?}",
                        native::desktop::Desktop::ALL
                            .iter()
                            .map(|desktop| desktop.key())
                            .collect::<Vec<_>>()
                            .join(", ")
                    ),
                )
            })?)
        }
    }
    let abis = m
        .all("abi")
        .into_iter()
        .map(|abi| native::android::Abi::parse(abi).expect("the table takes only ABIs"))
        .collect();
    Ok(Flags {
        dir: m.project_dir(true),
        roles,
        profile: if m.has("shipping") {
            Profile::Shipping
        } else {
            Profile::Dev
        },
        locked: m.has("locked"),
        json: m.has("json"),
        passthrough: m.rest.clone(),
        android,
        abis,
        desktop,
        watch: m.has("watch"),
    })
}

fn level_name(level: Level) -> &'static str {
    match level {
        Level::Error => "error",
        Level::Warning => "warning",
        Level::Note => "note",
        Level::Help => "help",
        Level::Other => "other",
    }
}

fn print_diagnostic(diagnostic: &Diagnostic, json: bool) {
    if json {
        let location = diagnostic.location.as_ref().map(|(file, line, column)| {
            serde_json::json!({ "file": file, "line": line, "column": column })
        });
        outln!(
            "{}",
            serde_json::json!({
                "kind": "diagnostic",
                "level": level_name(diagnostic.level),
                "message": diagnostic.message,
                "code": diagnostic.code,
                "location": location,
            })
        );
    } else if matches!(diagnostic.level, Level::Error | Level::Warning) {
        ui::err_text(&diagnostic.rendered);
    }
}

fn profile_name(profile: Profile) -> &'static str {
    match profile {
        Profile::Dev => "dev",
        Profile::Shipping => "shipping",
    }
}

struct Watcher {
    json: bool,
    progress: Option<Progress>,
    said: VecDeque<String>,
    warned: HashSet<String>,
    compiled: bool,
    errors: usize,
    warnings: usize,
}

impl Watcher {
    fn new(json: bool) -> Watcher {
        Watcher {
            json,
            progress: None,
            said: VecDeque::new(),
            warned: HashSet::new(),
            compiled: false,
            errors: 0,
            warnings: 0,
        }
    }

    fn live(&self) -> bool {
        let ui = ui::ui();
        !self.json && ui.interactive() && !ui.verbose
    }

    fn captured(&self) -> bool {
        let ui = ui::ui();
        self.live() || (!self.json && ui.quiet && !ui.verbose)
    }

    fn status(&self) -> CargoStatus {
        if self.captured() {
            CargoStatus::Events
        } else {
            CargoStatus::Terminal
        }
    }

    fn begin(&mut self, label: &str) {
        self.said.clear();
        self.compiled = false;
        self.errors = 0;
        self.warnings = 0;
        if self.live() {
            match &self.progress {
                Some(progress) => progress.set_label(label),
                None => self.progress = Some(Progress::start(label)),
            }
        } else if !self.json {
            say!("  {} {label}", widgets::status_glyph(Status::Step));
        }
    }

    fn event(&mut self, event: BuildEvent<'_>) {
        match event {
            BuildEvent::Diagnostic(diagnostic) => {
                match diagnostic.level {
                    Level::Error => self.errors += 1,
                    Level::Warning => self.warnings += 1,
                    _ => {}
                }
                print_diagnostic(diagnostic, self.json);
            }
            BuildEvent::Progress {
                done,
                total,
                fresh,
                current,
            } => {
                self.compiled = true;
                if let Some(progress) = &self.progress {
                    progress.set(done.saturating_sub(fresh), total.saturating_sub(fresh));
                    progress.set_detail(current);
                }
            }
            BuildEvent::Status(line) => {
                if self.said.len() == 400 {
                    self.said.pop_front();
                }
                self.said.push_back(line.to_owned());
                let word = line.split_whitespace().next().unwrap_or("");
                if matches!(word, "Compiling" | "Checking" | "Building") {
                    self.compiled = true;
                }
                if let Some(progress) = &self.progress {
                    if matches!(
                        word,
                        "Compiling"
                            | "Checking"
                            | "Blocking"
                            | "Updating"
                            | "Downloading"
                            | "Downloaded"
                            | "Locking"
                            | "Running"
                    ) {
                        progress.set_detail(line);
                    }
                    let sdk_profile = line.starts_with("warning: profile package spec")
                        && line.ends_with("did not match any packages");
                    if line.starts_with("warning:")
                        && !sdk_profile
                        && self.warned.insert(line.to_owned())
                    {
                        errln!("{}", style::faint(line));
                    }
                }
            }
        }
    }

    fn end(&mut self) {
        if let Some(progress) = self.progress.take() {
            progress.finish();
        }
    }

    fn tell_failure(&self) {
        if self.errors > 0 || self.said.is_empty() || !self.captured() {
            return;
        }
        let start = self
            .said
            .iter()
            .position(|line| line.starts_with("error"))
            .unwrap_or(self.said.len().saturating_sub(20));
        for line in self.said.range(start..) {
            errln!("  {}", style::muted(line));
        }
    }
}

struct Cargo {
    project: NativeProject,
    sdk: Sdk,
    options: BuildOptions,
    watcher: Watcher,
}

impl Cargo {
    fn open(flags: &Flags) -> Result<Cargo> {
        let watcher = Watcher::new(flags.json);
        Ok(Cargo {
            project: NativeProject::open(&flags.dir)?,
            sdk: Sdk::locate()?,
            options: BuildOptions {
                profile: flags.profile,
                locked: flags.locked,
                target: flags.desktop,
                status: watcher.status(),
                ..BuildOptions::default()
            },
            watcher,
        })
    }

    fn run<T>(
        &mut self,
        label: &str,
        run: impl FnOnce(&NativeProject, &Sdk, &BuildOptions, &mut Watcher) -> Result<T, BuildError>,
    ) -> Result<T, BuildError> {
        self.watcher.begin(label);
        let result = run(&self.project, &self.sdk, &self.options, &mut self.watcher);
        self.watcher.end();
        if result.is_err() {
            self.watcher.tell_failure();
        }
        result
    }

    fn fingerprint(&self) -> u64 {
        native::inputs_fingerprint(&native::build_inputs(&self.project, &self.sdk))
    }

    fn build(&mut self, role: Role, label: &str) -> Result<native::Built, BuildError> {
        let started = Instant::now();
        let built = self.run(label, |project, sdk, options, watcher| {
            native::build(project, sdk, role, options, |event| watcher.event(event))
        })?;
        if self.watcher.json {
            outln!(
                "{}",
                serde_json::json!({ "kind": "built", "role": role.id(), "executable": built.executable })
            );
        } else {
            built_line(
                role,
                &built.executable,
                started.elapsed(),
                self.watcher.compiled,
                self.watcher.warnings,
            );
        }
        Ok(built)
    }
}

impl Drop for Watcher {
    fn drop(&mut self) {
        self.end();
    }
}

fn built_line(role: Role, executable: &Path, took: Duration, compiled: bool, warnings: usize) {
    let size = std::fs::metadata(executable)
        .map(|meta| text::bytes(meta.len()))
        .unwrap_or_default();
    let what = if compiled || !ui::ui().interactive() {
        format!("built in {}", text::duration(took))
    } else {
        "up to date".to_owned()
    };
    let warnings = if warnings > 0 {
        format!(
            "  {}",
            style::warn(text::count(warnings, "warning", "warnings"))
        )
    } else {
        String::new()
    };
    let head = format!(
        "  {} {}  {}  {}  ",
        widgets::status_glyph(Status::Ok),
        style::name(text::pad(role.id(), 7)),
        style::muted(text::pad(&what, 16)),
        style::faint(text::pad_left(&size, 8)),
    );
    let mut path = shown(executable);
    let ui = ui::ui();
    if ui.err_tty {
        let used = text::width(&head) + text::width(&warnings) + 1;
        path = text::truncate_start(&path, ui.err_width().saturating_sub(used).max(24));
    }
    say!("{head}{}{warnings}", style::path(path));
}

fn build_roles(flags: &Flags) -> Result<Vec<native::Built>> {
    let mut cargo = Cargo::open(flags)?;
    let target = flags
        .desktop
        .map_or(String::new(), |desktop| format!(" for {}", desktop.label()));
    let mut built = Vec::new();
    for &role in &flags.roles {
        built.push(cargo.build(role, &format!("Building the {role} role{target}"))?);
    }
    Ok(built)
}

fn build_header(flags: &Flags, verb: &str) {
    let name = project::name(&flags.dir);
    let roles: Vec<&str> = flags.roles.iter().map(|role| role.id()).collect();
    let mut notes = vec![profile_name(flags.profile).to_owned(), roles.join(", ")];
    if let Some(desktop) = flags.desktop {
        notes.push(desktop.label().to_owned());
    }
    if flags.android {
        notes.push("Android".to_owned());
    }
    say!("{}", widgets::header(&format!("{verb} {name}"), &notes));
}

pub fn build(m: &Matches) -> Result<()> {
    let mut flags = flags(m, &Role::ALL)?;
    if flags.android {
        flags.roles.retain(|role| *role != Role::Server);
        if !flags.json {
            build_header(&flags, "Building");
        }
        return build_android(&flags);
    }
    if !project::is_rust_game(&flags.dir) {
        project::runtime_of(&flags.dir)?;
        if native::astra_modules::discover(&flags.dir)?.is_empty() {
            bail!(
                "{} is an Astra game: its scripts need no build (`asterune run` plays it)",
                project::name(&flags.dir)
            );
        }
        build_astra_modules(&flags.dir, flags.desktop, flags.json)?;
        return Ok(());
    }
    let started = Instant::now();
    if !flags.json {
        build_header(&flags, "Building");
    }
    let built = build_roles(&flags)?;
    if !flags.json && built.len() > 1 {
        say!(
            "  {} {} in {}",
            style::faint(widgets::glyphs().dot),
            style::muted(text::count(built.len(), "role", "roles")),
            style::muted(text::duration(started.elapsed()))
        );
    }
    Ok(())
}

fn build_android(flags: &Flags) -> Result<()> {
    let mut cargo = Cargo::open(flags)?;
    let abis = if flags.abis.is_empty() {
        native::android::Abi::ALL.to_vec()
    } else {
        flags.abis.clone()
    };
    for &role in &flags.roles {
        for &abi in &abis {
            let started = Instant::now();
            let label = format!("Building the {role} role for Android ({})", abi.id());
            let built = cargo.run(&label, |project, sdk, options, watcher| {
                native::android::build(project, sdk, role, abi, options, |event| {
                    watcher.event(event)
                })
            })?;
            if flags.json {
                outln!(
                    "{}",
                    serde_json::json!({ "kind": "built", "role": role.id(), "abi": abi.id(), "library": built.library })
                );
            } else {
                say!(
                    "  {} {} {}  {}  {}",
                    widgets::status_glyph(Status::Ok),
                    style::name(role.id()),
                    style::faint(abi.id()),
                    style::muted(format!("built in {}", text::duration(started.elapsed()))),
                    style::path(shown(&built.library))
                );
            }
        }
    }
    Ok(())
}

fn game_for(dir: &Path) -> Result<PathBuf> {
    let bytes = asterune_game_core::game::pack_game(dir).map_err(|error| anyhow!("{error}"))?;
    let out = project::run_dir(dir).join("game.astg");
    std::fs::create_dir_all(out.parent().expect("a parent"))?;
    std::fs::write(&out, bytes)?;
    Ok(asterune_fs::canonicalize(&out).unwrap_or(out))
}

fn assets_args(root: &Path, role: Role) -> Vec<std::ffi::OsString> {
    let assets = root.join(asterune_game_core::assets::ASSETS_DIRECTORY);
    if role != Role::Server && assets.is_dir() {
        vec!["--assets".into(), assets.into_os_string()]
    } else {
        Vec::new()
    }
}

fn playing_line(name: &str, role: &str, extra: &str) {
    say!(
        "\n  {} {} {}  {}{extra}",
        style::ok(widgets::glyphs().play),
        style::strong(format!("Playing {name}")),
        style::faint(format!("{} {role}", widgets::glyphs().dot)),
        style::faint("Ctrl+C stops it")
    );
}

fn play(mut command: std::process::Command, what: &Path) -> Result<()> {
    let started = Instant::now();
    let hold = term::HoldInterrupts::start();
    let status = command
        .status()
        .with_context(|| format!("cannot start {}", what.display()))?;
    let interrupted = hold.interrupted();
    drop(hold);
    if status.success() || interrupted {
        say!(
            "  {} {}",
            style::faint(widgets::glyphs().stop),
            style::muted(format!(
                "The game {} after {}",
                if interrupted { "was stopped" } else { "ended" },
                text::duration(started.elapsed())
            ))
        );
        return Ok(());
    }
    bail!("the game exited with {status}");
}

pub fn run(m: &Matches) -> Result<()> {
    let flags = flags(m, &[Role::Offline])?;
    let runtime = project::runtime_of(&flags.dir)?;
    if runtime.language.id() != "rust" {
        return run_astra_game(&flags, &runtime);
    }
    if flags.watch {
        return watch(&flags);
    }
    build_header(&flags, "Building");
    let built = build_roles(&flags)?;
    let place = game_for(&flags.dir)?;
    let root = asterune_fs::canonicalize(&flags.dir).unwrap_or_else(|_| flags.dir.clone());
    let mut command = std::process::Command::new(&built[0].executable);
    command
        .env(asterune_env::PROJECT.name(), &root)
        .arg("--game")
        .arg(&place)
        .args(assets_args(&root, flags.roles[0]))
        .args(&flags.passthrough);
    playing_line(&project::name(&flags.dir), flags.roles[0].id(), "");
    play(command, &built[0].executable)
}

fn run_astra_game(flags: &Flags, runtime: &asterune_build::Runtime) -> Result<()> {
    if flags.roles != [Role::Offline] {
        bail!(
            "an Astra game runs offline here; play it with a server from Studio (Play with players)"
        );
    }
    if flags.watch {
        bail!("--watch rebuilds a Rust game's code; an Astra game's scripts need no build");
    }
    let problems = runtime.problems();
    if !problems.is_empty() {
        bail!(
            "{}: {}",
            asterune_game_core::layout::MANIFEST_FILE,
            problems
                .iter()
                .map(ToString::to_string)
                .collect::<Vec<_>>()
                .join("; ")
        );
    }
    let place = game_for(&flags.dir)?;
    let root = asterune_fs::canonicalize(&flags.dir).unwrap_or_else(|_| flags.dir.clone());
    let player = match asterune_env::PLAY_EXE.os() {
        Some(exe) => PathBuf::from(exe),
        None => studio_beside().ok_or_else(|| {
            anyhow!(
                "asterune-studio not found next to asterune (required to run Astra games; run \
                 `asterune doctor` for search paths)"
            )
        })?,
    };
    let name = project::name(&flags.dir);
    let mut command = std::process::Command::new(&player);
    command
        .env(asterune_env::PROJECT.name(), &root)
        .env(asterune_env::PROJECT_DIR.name(), &root)
        .arg("play-internal")
        .arg(&place)
        .arg(&name)
        .args(&flags.passthrough);
    let assets = root.join(asterune_game_core::assets::ASSETS_DIRECTORY);
    if assets.is_dir() {
        command.env(asterune_env::PROJECT_ASSETS.name(), assets);
    }
    playing_line(&name, "offline", &format!("  {}", style::faint("Astra")));
    play(command, &player)
}

fn studio_name() -> String {
    format!("asterune-studio{}", std::env::consts::EXE_SUFFIX)
}

fn studio_beside() -> Option<PathBuf> {
    std::env::current_exe()
        .ok()?
        .parent()
        .map(|dir| dir.join(studio_name()))
        .filter(|path| path.is_file())
}

pub fn find_studio() -> Option<PathBuf> {
    studio_beside().or_else(|| {
        let sdk = Sdk::locate().ok()?;
        ["debug", "release", "dist"]
            .iter()
            .map(|profile| sdk.target_dir().join(profile).join(studio_name()))
            .find(|path| path.is_file())
    })
}

pub fn export(m: &Matches) -> Result<()> {
    let args = &m.positionals;
    let studio = find_studio().ok_or_else(|| {
        anyhow!("exporting needs Asterune Studio's exporter (asterune-studio): build it with `cargo build -p asterune-studio`, or install Studio")
    })?;
    let positionals = args.iter().take_while(|arg| !arg.starts_with("--")).count();
    let mut command = std::process::Command::new(&studio);
    command.arg("export");
    if positionals == 1 {
        command.arg(".");
    }
    let status = command
        .args(args)
        .status()
        .with_context(|| format!("cannot start {}", studio.display()))?;
    if !status.success() {
        bail!("the export failed ({status})");
    }
    Ok(())
}

pub fn export_help() {
    let Some(studio) = find_studio() else {
        outln!();
        outln!(
            "  {}",
            style::faint(
                "The exporter (asterune-studio) is not found, so its flags are not listed."
            )
        );
        return;
    };
    let Ok(output) = std::process::Command::new(&studio)
        .args(["export", "--help"])
        .output()
    else {
        return;
    };
    let text = String::from_utf8_lossy(&output.stdout);
    let text = if text.trim().is_empty() {
        String::from_utf8_lossy(&output.stderr).into_owned()
    } else {
        text.into_owned()
    };
    let width = ui::ui().page_width();
    ui::out_lines(widgets::section(None, "The exporter's flags", width));
    for line in text.lines() {
        outln!("  {line}");
    }
}

enum Key {
    Rebuild,
    Quit,
}

fn key_reader() -> Option<(term::RawMode, std::sync::mpsc::Receiver<Key>)> {
    if !crate::ui::prompt::available() {
        return None;
    }
    let raw = term::RawMode::enter(true)?;
    let (send, keys) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        use std::io::Read;
        let mut byte = [0u8; 16];
        loop {
            let Ok(read) = std::io::stdin().lock().read(&mut byte) else {
                return;
            };
            if read == 0 {
                return;
            }
            for &b in &byte[..read] {
                let key = match b {
                    b'r' | b'R' => Key::Rebuild,
                    b'q' | b'Q' => Key::Quit,
                    _ => continue,
                };
                if send.send(key).is_err() {
                    return;
                }
            }
        }
    });
    Some((raw, keys))
}

fn watch(flags: &Flags) -> Result<()> {
    let mut cargo = Cargo::open(flags)?;
    let root = cargo.project.root().to_path_buf();
    let name = project::name(&flags.dir);
    let role = flags.roles[0];
    build_header(flags, "Watching");
    let place = game_for(&flags.dir)?;
    let run_dir = project::run_dir(&root);
    std::fs::create_dir_all(&run_dir)?;
    let snapshot = run_dir.join(format!("watch-{}.snapshot", std::process::id()));
    let request = snapshot.with_extension("request");
    let keys = key_reader();
    let start = |executable: &Path, restore: bool| -> Result<std::process::Child> {
        let staged = native::stage(executable)?;
        let mut command = std::process::Command::new(&staged);
        command
            .env(asterune_env::PROJECT.name(), &root)
            .arg("--game")
            .arg(&place)
            .args(assets_args(&root, role))
            .arg("--snapshot-request")
            .arg(&snapshot);
        if restore {
            command.arg("--restore").arg(&snapshot);
        }
        if keys.is_some() {
            command.stdin(std::process::Stdio::null());
        }
        command
            .args(&flags.passthrough)
            .spawn()
            .with_context(|| format!("cannot start {}", staged.display()))
    };
    let label = format!("Building the {role} role");
    let executable = cargo.build(role, &label)?.executable;
    let mut fingerprint = cargo.fingerprint();
    let hold = term::HoldInterrupts::start();
    let mut child = start(&executable, false)?;
    let started = Instant::now();
    let mut rebuilds = 0;
    let g = widgets::glyphs();
    let keys_note = if keys.is_some() {
        format!(
            "  {}",
            style::faint(format!("{} r rebuilds now {} q quits", g.dot, g.dot))
        )
    } else {
        String::new()
    };
    playing_line(&name, role.id(), &keys_note);
    say!(
        "  {} {}",
        style::faint(g.info),
        style::muted(format!(
            "watching {} for changes",
            project::shown_full(&root)
        ))
    );
    let mut last_check = Instant::now();
    let clean_up = || {
        let _ = std::fs::remove_file(&snapshot);
        let _ = std::fs::remove_file(&request);
    };
    let stop = |child: &mut std::process::Child, rebuilds: usize, how: &str| {
        let _ = child.kill();
        let _ = child.wait();
        clean_up();
        say!(
            "  {} {}",
            style::faint(g.stop),
            style::muted(format!(
                "{how} after {} {} {}",
                text::duration(started.elapsed()),
                g.dot,
                text::count(rebuilds, "rebuild", "rebuilds")
            ))
        );
    };
    loop {
        std::thread::sleep(Duration::from_millis(100));
        if hold.interrupted() {
            stop(&mut child, rebuilds, "Stopped");
            return Ok(());
        }
        if let Some(status) = child.try_wait()? {
            clean_up();
            say!(
                "  {} {}",
                style::faint(g.stop),
                style::muted(format!("The game ended ({status}); the watch stops."))
            );
            return Ok(());
        }
        let mut forced = false;
        if let Some((_, keys)) = &keys {
            while let Ok(key) = keys.try_recv() {
                match key {
                    Key::Rebuild => forced = true,
                    Key::Quit => {
                        stop(&mut child, rebuilds, "Quit");
                        return Ok(());
                    }
                }
            }
        }
        if !forced && last_check.elapsed() < Duration::from_millis(500) {
            continue;
        }
        last_check = Instant::now();
        let now = cargo.fingerprint();
        if now == fingerprint && !forced {
            continue;
        }
        fingerprint = now;
        say!(
            "\n  {} {}",
            style::accent(g.rebuild),
            style::strong(if forced {
                "Rebuilding"
            } else {
                "Change detected; rebuilding"
            })
        );
        let executable = match cargo.build(role, &label) {
            Ok(built) => built.executable,
            Err(error) => {
                if hold.interrupted() {
                    continue;
                }
                say!(
                    "  {} {}",
                    widgets::status_glyph(Status::Fail),
                    style::error(format!(
                        "Build failed (previous build still running): {error}"
                    ))
                );
                continue;
            }
        };
        let _ = std::fs::remove_file(&snapshot);
        std::fs::write(&request, b"")?;
        let asked = Instant::now();
        while !snapshot.is_file() && asked.elapsed() < Duration::from_secs(15) {
            std::thread::sleep(Duration::from_millis(50));
        }
        let restore = snapshot.is_file();
        if !restore {
            say!(
                "  {} {}",
                widgets::status_glyph(Status::Warn),
                style::warn("No snapshot saved; starting fresh.")
            );
            let _ = child.kill();
        }
        let _ = child.wait();
        child = start(&executable, restore)?;
        rebuilds += 1;
        say!(
            "  {} {}",
            style::ok(g.play),
            style::muted(if restore {
                "Restarted where it was"
            } else {
                "Restarted"
            })
        );
    }
}

pub fn check(m: &Matches) -> Result<()> {
    use asterune_game_core::layout::check::UnusedAsset;
    let wanted = m.has("prune");
    let flags = flags(m, &Role::ALL)?;
    let name = project::name(&flags.dir);
    let hold = if wanted {
        studio::hold(&flags.dir)?
    } else {
        None
    };
    let prune = hold.is_some();
    let mut others = studio::recovery_directories(&flags.dir);
    others.push(flags.dir.join(studio::HISTORY));
    let mut report = asterune_game_core::layout::check::check_project(&flags.dir, prune, &others)
        .map_err(|error| anyhow!("{error}"))?;
    drop(hold);
    if wanted && !prune {
        report
            .problems
            .push(asterune_game_core::layout::check::Problem {
                place: None,
                message: "nothing was pruned: close this project in Studio first so unsaved \
                          references are not deleted"
                    .to_owned(),
            });
    }
    match project::runtime_of(&flags.dir) {
        Ok(runtime) => {
            for problem in runtime.problems() {
                report
                    .problems
                    .push(asterune_game_core::layout::check::Problem {
                        place: None,
                        message: problem.to_string(),
                    });
            }
        }
        Err(error) => report
            .problems
            .push(asterune_game_core::layout::check::Problem {
                place: None,
                message: format!("{error:#}"),
            }),
    }
    let rust = project::is_rust_game(&flags.dir);
    let width = ui::ui().err_width();
    if flags.json {
        let list = |problems: &[asterune_game_core::layout::check::Problem]| {
            problems
                .iter()
                .map(|problem| {
                    serde_json::json!({ "place": problem.place, "message": problem.message })
                })
                .collect::<Vec<_>>()
        };
        outln!(
            "{}",
            serde_json::json!({
                "problems": list(&report.problems),
                "warnings": list(&report.warnings),
                "unreferencedBlobs": report.unreferenced,
                "unusedAssets": report.unused_assets,
                "missingIds": report.missing_ids,
                "pruned": prune,
            })
        );
    } else {
        say!(
            "{}",
            widgets::header(
                &format!("Checking {name}"),
                &[
                    text::count(report.places, "scene", "scenes"),
                    text::count(report.blobs, "blob", "blobs"),
                ]
            )
        );
        if rust && !ui::ui().quiet {
            ui::err_lines(widgets::section(Some(1), "Files", width));
        }
        for (status, problems) in [
            (Status::Fail, &report.problems),
            (Status::Warn, &report.warnings),
        ] {
            for problem in problems {
                let message = match &problem.place {
                    Some(place) => format!("{}  {}", style::path(place), problem.message),
                    None => problem.message.clone(),
                };
                errln!("{}", widgets::status(status, &message));
            }
        }
        if !report.missing_ids.is_empty() {
            errln!(
                "{}",
                widgets::status(
                    Status::Warn,
                    &format!(
                        "{} have instances without ids: {}",
                        text::count(report.missing_ids.len(), "file", "files"),
                        report.missing_ids.join(", ")
                    )
                )
            );
            errln!("{}", widgets::hint("`asterune fmt` writes them"));
        }
        if !report.unreferenced.is_empty() {
            errln!(
                "{}",
                widgets::status(
                    if prune { Status::Info } else { Status::Warn },
                    &format!(
                        "{} unused{}",
                        text::count(report.unreferenced.len(), "blob", "blobs"),
                        if prune { ", deleted" } else { "" }
                    )
                )
            );
            if !wanted {
                errln!("{}", widgets::hint("--prune deletes them"));
            }
        }
        let (imported, kept): (Vec<_>, Vec<_>) = report
            .unused_assets
            .iter()
            .partition(|asset| asset.imported);
        let size =
            |assets: &[&UnusedAsset]| text::bytes(assets.iter().map(|asset| asset.bytes).sum());
        if !imported.is_empty() {
            errln!(
                "{}",
                widgets::status(
                    if prune { Status::Info } else { Status::Warn },
                    &format!(
                        "{} unused from model imports ({}){}",
                        text::count(imported.len(), "image", "images"),
                        size(&imported),
                        if prune { ", deleted" } else { "" }
                    )
                )
            );
            if !wanted {
                errln!("{}", widgets::hint("--prune deletes them"));
            }
        }
        if !kept.is_empty() {
            errln!(
                "{}",
                widgets::status(
                    Status::Warn,
                    &format!(
                        "{} unreferenced ({}):",
                        text::count(kept.len(), "asset", "assets"),
                        size(&kept)
                    )
                )
            );
            const SHOWN: usize = 10;
            let mut largest = kept.clone();
            largest.sort_by_key(|asset| std::cmp::Reverse(asset.bytes));
            for asset in largest.iter().take(SHOWN) {
                errln!(
                    "    {}  {}",
                    style::path(&asset.path),
                    text::bytes(asset.bytes)
                );
            }
            if kept.len() > SHOWN {
                errln!(
                    "    and {} more (--json lists them all)",
                    kept.len() - SHOWN
                );
            }
            errln!(
                "{}",
                widgets::hint("delete manually if no script constructs their paths dynamically")
            );
        }
        let summary = format!(
            "{}, {} checked: {}",
            text::count(report.places, "scene", "scenes"),
            text::count(report.blobs, "blob", "blobs"),
            if report.is_clean() {
                "no problems".to_owned()
            } else {
                text::count(report.problems.len(), "problem", "problems")
            }
        );
        errln!(
            "{}",
            widgets::status(
                if report.is_clean() {
                    Status::Ok
                } else {
                    Status::Fail
                },
                &summary
            )
        );
    }
    if !report.is_clean() {
        bail!("the project has problems");
    }
    if !rust {
        return Ok(());
    }
    if !flags.json && !ui::ui().quiet {
        ui::err_lines(widgets::section(Some(2), "Build", width));
    }
    let built = build_roles(&flags)?;
    if !flags.json {
        say!(
            "{}",
            widgets::status(
                Status::Ok,
                &format!(
                    "Every role builds: {}",
                    built
                        .iter()
                        .map(|built| built.role.id())
                        .collect::<Vec<_>>()
                        .join(", ")
                )
            )
        );
    }
    Ok(())
}

pub fn test(m: &Matches) -> Result<()> {
    let flags = flags(m, &Role::ALL)?;
    let mut cargo = Cargo::open(&flags)?;
    let filter = flags.passthrough.first().map(String::as_str);
    let started = Instant::now();
    if !flags.json {
        let mut notes = vec![
            flags
                .roles
                .iter()
                .map(|role| role.id())
                .collect::<Vec<_>>()
                .join(", "),
        ];
        if let Some(filter) = filter {
            notes.push(format!("matching \"{filter}\""));
        }
        say!(
            "{}",
            widgets::header(&format!("Testing {}", project::name(&flags.dir)), &notes)
        );
    }
    let verbose = ui::ui().verbose;
    let (mut failed, mut passed, mut ignored) = (0, 0, 0);
    let mut failures: Vec<native::TestCase> = Vec::new();
    let g = widgets::glyphs();
    for &role in &flags.roles {
        let mut heading_shown = false;
        let label = format!("Testing the {role} role");
        let cases = cargo.run(&label, |project, sdk, options, watcher| {
            native::test(project, sdk, role, filter, options, |event| match event {
                native::TestEvent::Build(build) => watcher.event(build),
                native::TestEvent::Line(line) if !flags.json && verbose => outln!("{line}"),
                native::TestEvent::Case(case) if !flags.json => {
                    if !heading_shown {
                        heading_shown = true;
                        say!("  {}", style::name(role.id()));
                    }
                    let line = match case.outcome {
                        native::Outcome::Passed => {
                            format!("    {} {}", style::ok(g.ok), style::muted(&case.name))
                        }
                        native::Outcome::Failed => {
                            format!("    {} {}", style::error(g.fail), style::error(&case.name))
                        }
                        native::Outcome::Ignored => format!(
                            "    {} {} {}",
                            style::faint(g.skip),
                            style::faint(&case.name),
                            style::faint("(ignored)")
                        ),
                    };
                    outln!("{line}");
                }
                _ => {}
            })
        })?;
        for case in cases {
            match case.outcome {
                native::Outcome::Passed => passed += 1,
                native::Outcome::Failed => failed += 1,
                native::Outcome::Ignored => ignored += 1,
            }
            if flags.json {
                outln!(
                    "{}",
                    serde_json::json!({
                        "kind": "test",
                        "role": role.id(),
                        "name": case.name,
                        "outcome": format!("{:?}", case.outcome).to_lowercase(),
                        "message": case.message,
                        "location": case.location.as_ref().map(|(file, line, column)| format!("{}:{line}:{column}", file.display())),
                    })
                );
            }
            if case.outcome == native::Outcome::Failed {
                failures.push(case);
            }
        }
    }
    if !flags.json {
        if !failures.is_empty() {
            ui::out_lines(widgets::section(None, "Failures", ui::ui().page_width()));
            for (index, case) in failures.iter().enumerate() {
                if index > 0 {
                    outln!();
                }
                outln!(
                    "  {} {} {}",
                    style::error(g.fail),
                    style::faint(format!("{} {}", case.role.id(), g.dot)),
                    style::strong(&case.name)
                );
                if let Some((file, line, column)) = &case.location {
                    outln!(
                        "    {} {}",
                        style::faint("at"),
                        style::path(format!("{}:{line}:{column}", file.display()))
                    );
                }
                if let Some(message) = &case.message {
                    for line in message.lines() {
                        outln!("    {line}");
                    }
                }
            }
        }
        let mut parts = vec![style::ok(format!("{passed} passed")).to_string()];
        if failed > 0 {
            parts.push(style::error(format!("{failed} failed")).to_string());
        }
        if ignored > 0 {
            parts.push(style::faint(format!("{ignored} ignored")).to_string());
        }
        errln!();
        errln!(
            "  {} {}   {}",
            widgets::status_glyph(if failed > 0 { Status::Fail } else { Status::Ok }),
            parts.join(&format!(" {} ", style::faint(g.dot))),
            style::faint(format!(
                "{} {} {}",
                text::count(flags.roles.len(), "role", "roles"),
                g.dot,
                text::duration(started.elapsed())
            ))
        );
    }
    if failed > 0 {
        bail!("{failed} test(s) failed");
    }
    Ok(())
}

pub fn build_astra_modules(
    dir: &Path,
    desktop: Option<native::desktop::Desktop>,
    json: bool,
) -> Result<Vec<native::astra_modules::BuiltModule>> {
    let mut watcher = Watcher::new(json);
    let options = BuildOptions {
        target: desktop,
        status: watcher.status(),
        ..BuildOptions::default()
    };
    let sdk = Sdk::locate()?;
    let started = Instant::now();
    let name = project::name(dir);
    watcher.begin(&format!("Building {name}'s native modules"));
    let result =
        native::astra_modules::build_all(dir, &sdk, &options, |_, event| watcher.event(event));
    watcher.end();
    if result.is_err() {
        watcher.tell_failure();
    }
    let built = result?;
    for module in &built {
        if json {
            outln!(
                "{}",
                serde_json::json!({
                    "module": module.name,
                    "library": module.library,
                    "sha256": module.sha256,
                    "astraType": module.astra_type,
                })
            );
        } else {
            let size = std::fs::metadata(&module.library).map_or(0, |meta| meta.len());
            say!(
                "  {} {}  {}  {}",
                widgets::status_glyph(Status::Ok),
                style::name(text::pad(&module.name, 12)),
                style::faint(text::pad_left(&text::bytes(size), 8)),
                style::path(shown(&module.library)),
            );
        }
    }
    if !json {
        say!(
            "  {} {} in {:.1} s",
            style::faint(widgets::glyphs().dot),
            style::muted(text::count(built.len(), "module", "modules")),
            started.elapsed().as_secs_f32()
        );
    }
    Ok(built)
}
