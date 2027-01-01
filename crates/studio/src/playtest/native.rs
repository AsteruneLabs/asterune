use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, PoisonError};

use anyhow::Result;
use asterune_build::native::{
    self, BuildError, BuildEvent, BuildOptions, CargoStatus, Diagnostic, Level, NativeProject,
    Role, Sdk,
};

use super::config::PlayTopology;
use crate::StudioProject;
use crate::i18n::tr;
use crate::project::application;
use crate::tasks::{Spawned, Spec, TaskContext, TaskError, TaskHub};

#[derive(Clone, Debug, Default, PartialEq)]
pub(crate) struct NativeExecutables {
    pub(crate) client: Option<PathBuf>,
    pub(crate) server: Option<PathBuf>,
}

pub(crate) type Diagnostics = Arc<Mutex<Vec<Diagnostic>>>;

pub(crate) fn lock(diagnostics: &Diagnostics) -> std::sync::MutexGuard<'_, Vec<Diagnostic>> {
    diagnostics.lock().unwrap_or_else(PoisonError::into_inner)
}

#[derive(Clone, Debug)]
pub(crate) struct Plan {
    root: PathBuf,
    game: String,
    roles: Vec<Role>,
    signatures:
        std::collections::BTreeMap<PathBuf, (u64, Option<asterune_platform::time::SystemTime>)>,
    fingerprint: u64,
}

pub(crate) fn plan(project: &StudioProject, topology: PlayTopology) -> Result<Option<Plan>> {
    let manifest = application::checked(project.root())?;
    if manifest.runtime.language != asterune_build::Language::Rust {
        return Ok(None);
    }
    if !crate::code::trust::trusted(project.root()) {
        anyhow::bail!("{}", tr!("playtest.errors.rust_code_not_trusted"));
    }
    let native = NativeProject::new(project.root(), manifest.runtime)?;
    let sdk = Sdk::locate()?;
    let mut roles = Vec::new();
    if topology.server {
        roles.push(Role::Server);
    }
    if topology.clients > 0 {
        roles.push(if topology.server {
            Role::Client
        } else {
            Role::Offline
        });
    }
    let inputs = asterune_build::native::build_inputs(&native, &sdk);
    Ok(Some(Plan {
        root: project.root().to_path_buf(),
        game: project.manifest().name.clone(),
        roles,
        fingerprint: asterune_build::native::inputs_fingerprint(&inputs),
        signatures: signatures(&inputs),
    }))
}

impl Plan {
    pub(crate) fn spawn<H: 'static>(
        self,
        hub: &mut TaskHub<H>,
        title: String,
        kind: &str,
        diagnostics: Diagnostics,
        quiet: bool,
    ) -> Spawned<NativeExecutables> {
        let mut spec = Spec::new(kind, title)
            .icon("class/hammer")
            .blocking()
            .supersede(kind);
        if quiet {
            spec = spec.quiet();
        }
        hub.spawn(spec, move |ctx: &TaskContext| self.build(ctx, &diagnostics))
    }

    pub(crate) fn game(&self) -> &str {
        &self.game
    }

    pub(crate) fn same_build(&self, other: &Plan) -> bool {
        self.root == other.root && self.roles == other.roles
    }

    pub(crate) fn builds(&self, project: &StudioProject) -> bool {
        self.root == project.root()
    }

    pub(crate) fn build(
        &self,
        ctx: &TaskContext,
        diagnostics: &Diagnostics,
    ) -> Result<NativeExecutables, TaskError> {
        lock(diagnostics).clear();
        let manifest = application::checked(&self.root)?;
        let native = NativeProject::new(&self.root, manifest.runtime).map_err(failed)?;
        let sdk = Sdk::locate().map_err(failed)?;
        let options = BuildOptions {
            status: CargoStatus::Events,
            cancel: Some(ctx.cancel().flag()),
            background: true,
            ..BuildOptions::default()
        };
        let mut executables = NativeExecutables::default();
        let count = self.roles.len();
        for (index, &role) in self.roles.iter().enumerate() {
            ctx.checkpoint()?;
            tracing::info!("Building the {role} role of {}", native.package());
            let part = ctx.part(
                index as f32 / count as f32,
                (index + 1) as f32 / count as f32,
            );
            let named = |stage: String| {
                if count > 1 {
                    tr!("playtest.stages.role", role = role.id(), stage = stage)
                } else {
                    stage
                }
            };
            part.stage(named(tr!("playtest.stages.starting")));
            let mut counting = false;
            let mut refusal: Vec<String> = Vec::new();
            let built = native::build(&native, &sdk, role, &options, |event| match event {
                BuildEvent::Diagnostic(diagnostic) => {
                    if diagnostic.level == Level::Error {
                        part.log(diagnostic.headline());
                    }
                    lock(diagnostics).push(diagnostic.clone());
                }
                BuildEvent::Status(line) => {
                    part.log(line);
                    if (!refusal.is_empty() || line.starts_with("error")) && refusal.len() < 40 {
                        refusal.push(line.to_owned());
                    }
                    if !counting {
                        part.stage(named(line.to_owned()));
                    }
                }
                BuildEvent::Progress {
                    done,
                    total,
                    current,
                    ..
                } => {
                    counting = true;
                    part.steps(done, total);
                    if !current.is_empty() {
                        part.stage(named(tr!("playtest.stages.compiling", crates = current)));
                    }
                }
            });
            let built = match built {
                Ok(built) => built,
                Err(BuildError::Cancelled) => return Err(TaskError::Cancelled),
                Err(error @ BuildError::Failed { .. }) => {
                    let rendered: String = lock(diagnostics)
                        .iter()
                        .filter(|diagnostic| diagnostic.level == Level::Error)
                        .map(|diagnostic| diagnostic.rendered.as_str())
                        .collect();
                    if rendered.is_empty()
                        && let Some(first) = refusal.first()
                    {
                        let said = first.strip_prefix("error:").unwrap_or(first).trim();
                        return Err(TaskError::Failed {
                            message: tr!(
                                "playtest.errors.cargo_refused",
                                role = role.id(),
                                problem = said
                            ),
                            detail: Some(refusal.join("\n")),
                        });
                    }
                    return Err(TaskError::Failed {
                        message: error.to_string(),
                        detail: (!rendered.is_empty()).then(|| strip_ansi(&rendered)),
                    });
                }
                Err(error) => return Err(failed(error)),
            };
            part.progress(1.0);
            let staged = native::stage(&built.executable)?;
            match role {
                Role::Server => executables.server = Some(staged),
                Role::Client | Role::Offline => executables.client = Some(staged),
            }
        }
        Ok(executables)
    }
}

fn failed(error: BuildError) -> TaskError {
    TaskError::failed(error.to_string())
}

fn strip_ansi(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut chars = text.chars();
    while let Some(c) = chars.next() {
        if c == '\u{1b}' {
            if chars.next() == Some('[') {
                for c in chars.by_ref() {
                    if ('@'..='~').contains(&c) {
                        break;
                    }
                }
            }
        } else {
            out.push(c);
        }
    }
    out
}

pub(crate) struct NativeWatch {
    plan: Plan,
    server: bool,
    project: NativeProject,
    sdk: Sdk,
    inputs: Vec<PathBuf>,
    listed: asterune_platform::time::Instant,
    snapshot: PathBuf,
    signatures:
        std::collections::BTreeMap<PathBuf, (u64, Option<asterune_platform::time::SystemTime>)>,
    fingerprint: u64,
    checked: asterune_platform::time::Instant,
    phase: Phase,
    running: NativeExecutables,
    probation: Option<Probation>,
}

struct Probation {
    previous: NativeExecutables,
    snapshot: PathBuf,
    since: asterune_platform::time::Instant,
}

fn signatures(
    inputs: &[PathBuf],
) -> std::collections::BTreeMap<PathBuf, (u64, Option<asterune_platform::time::SystemTime>)> {
    inputs
        .iter()
        .map(|path| {
            let meta = asterune_platform::fs::metadata(path).ok();
            (
                path.clone(),
                (
                    meta.as_ref().map_or(0, |meta| meta.len()),
                    meta.and_then(|meta| meta.modified().ok()),
                ),
            )
        })
        .collect()
}

const PROBATION: asterune_platform::time::Duration =
    asterune_platform::time::Duration::from_secs(10);

enum Phase {
    Watching,
    Building(Spawned<NativeExecutables>, Diagnostics),
    Restarting(NativeExecutables, asterune_platform::time::Instant),
    ClientsOnly(NativeExecutables),
}

fn same_file(a: &Path, b: &Path) -> bool {
    use std::io::Read;
    let (Ok(first), Ok(second)) = (
        asterune_platform::fs::metadata(a),
        asterune_platform::fs::metadata(b),
    ) else {
        return false;
    };
    if first.len() != second.len() {
        return false;
    }
    let (Ok(mut first), Ok(mut second)) = (
        asterune_platform::fs::File::open(a),
        asterune_platform::fs::File::open(b),
    ) else {
        return false;
    };
    let mut left = vec![0u8; 1 << 20];
    let mut right = vec![0u8; 1 << 20];
    loop {
        let Ok(read) = first.read(&mut left) else {
            return false;
        };
        if read == 0 {
            return true;
        }
        if second.read_exact(&mut right[..read]).is_err() || left[..read] != right[..read] {
            return false;
        }
    }
}

pub(crate) enum Restart {
    Nothing,
    Built(Vec<Diagnostic>),
}

impl NativeWatch {
    pub(crate) fn new(plan: Plan, server: bool, snapshot: PathBuf) -> Result<Self> {
        let manifest = application::checked(&plan.root)?;
        let project = NativeProject::new(&plan.root, manifest.runtime)?;
        let sdk = Sdk::locate()?;
        let inputs = asterune_build::native::build_inputs(&project, &sdk);
        let mut seen = plan.signatures.clone();
        let now = signatures(&inputs);
        let manifests_kept = seen
            .iter()
            .filter(|(path, _)| path.ends_with("Cargo.toml"))
            .all(|(path, signature)| now.get(path) == Some(signature));
        if manifests_kept {
            for (path, signature) in &now {
                if path.ends_with("Cargo.lock") {
                    seen.insert(path.clone(), *signature);
                }
            }
        }
        Ok(Self {
            signatures: seen,
            fingerprint: plan.fingerprint,
            plan,
            server,
            project,
            sdk,
            inputs,
            listed: asterune_platform::time::Instant::now(),
            snapshot,
            checked: asterune_platform::time::Instant::now(),
            phase: Phase::Watching,
            running: NativeExecutables::default(),
            probation: None,
        })
    }

    pub(crate) fn set_running(&mut self, running: NativeExecutables) {
        self.running = running;
    }

    pub(crate) fn restarted(&mut self, built: NativeExecutables) {
        let kept = self.snapshot.with_extension("previous");
        let previous = std::mem::replace(&mut self.running, built);
        self.probation = match asterune_platform::fs::copy(&self.snapshot, &kept) {
            Ok(_) => Some(Probation {
                previous,
                snapshot: kept,
                since: asterune_platform::time::Instant::now(),
            }),
            Err(error) => {
                tracing::warn!(
                    "Could not keep the playtest snapshot ({error}). Rollback is unavailable if the restart fails"
                );
                None
            }
        };
    }

    pub(crate) fn on_probation(&mut self) -> bool {
        if self
            .probation
            .as_ref()
            .is_some_and(|probation| probation.since.elapsed() > PROBATION)
        {
            self.probation = None;
        }
        self.probation.is_some()
    }

    pub(crate) fn roll_back(&mut self) -> Option<(NativeExecutables, PathBuf)> {
        let probation = self.probation.take()?;
        self.running = probation.previous.clone();
        Some((probation.previous, probation.snapshot))
    }

    pub(crate) fn snapshot_path(&self) -> &std::path::Path {
        &self.snapshot
    }

    pub(crate) fn tick<H: 'static>(&mut self, hub: &mut TaskHub<H>) -> Restart {
        match std::mem::replace(&mut self.phase, Phase::Watching) {
            Phase::Watching => {
                if self.checked.elapsed() >= asterune_platform::time::Duration::from_millis(500) {
                    self.checked = asterune_platform::time::Instant::now();
                    if self.listed.elapsed() >= asterune_platform::time::Duration::from_secs(2) {
                        self.listed = self.checked;
                        self.inputs =
                            asterune_build::native::build_inputs(&self.project, &self.sdk);
                    }
                    let now = asterune_build::native::inputs_fingerprint(&self.inputs);
                    let signatures = signatures(&self.inputs);
                    let changed: Vec<String> = if now == self.fingerprint {
                        Vec::new()
                    } else {
                        signatures
                            .iter()
                            .filter(|(path, signature)| match self.signatures.get(*path) {
                                Some(seen) => seen != *signature,
                                None => {
                                    path.starts_with(&self.plan.root) && !self.signatures.is_empty()
                                }
                            })
                            .map(|(path, _)| {
                                path.strip_prefix(&self.plan.root)
                                    .unwrap_or(path)
                                    .display()
                                    .to_string()
                            })
                            .collect()
                    };
                    self.fingerprint = now;
                    self.signatures.extend(signatures);
                    if !changed.is_empty() {
                        tracing::info!(
                            "Gameplay code changed ({}). Rebuilding in the background",
                            changed.join(", ")
                        );
                        let diagnostics = Diagnostics::default();
                        let title = tr!("playtest.tasks.rebuilding", game = self.plan.game());
                        let build = self.plan.clone().spawn(
                            hub,
                            title,
                            "playtest.rebuild",
                            Arc::clone(&diagnostics),
                            false,
                        );
                        self.phase = Phase::Building(build, diagnostics);
                    }
                }
                Restart::Nothing
            }
            Phase::Building(mut build, diagnostics) => {
                let Some(built) = build.take() else {
                    self.phase = Phase::Building(build, diagnostics);
                    return Restart::Nothing;
                };
                match built {
                    Ok(built)
                        if self.server
                            && built.client.is_some()
                            && matches!(
                                (&built.server, &self.running.server),
                                (Some(new), Some(old)) if same_file(new, old)
                            ) =>
                    {
                        tracing::info!(
                            "Restarting clients after a client-only change. The server will keep running"
                        );
                        self.phase = Phase::ClientsOnly(built);
                    }
                    Ok(built) => {
                        let _ = asterune_platform::fs::remove_file(&self.snapshot);
                        match asterune_platform::fs::write(
                            self.snapshot.with_extension("request"),
                            b"",
                        ) {
                            Ok(()) => {
                                self.phase = Phase::Restarting(
                                    built,
                                    asterune_platform::time::Instant::now(),
                                );
                            }
                            Err(error) => {
                                tracing::error!("Failed to request playtest snapshot: {error}")
                            }
                        }
                    }
                    Err(error) => {
                        tracing::warn!(
                            "Background build failed ({error}). The current playtest is still running"
                        )
                    }
                }
                Restart::Built(std::mem::take(&mut *lock(&diagnostics)))
            }
            phase => {
                self.phase = phase;
                Restart::Nothing
            }
        }
    }

    pub(crate) fn take_clients_only(&mut self) -> Option<NativeExecutables> {
        let Phase::ClientsOnly(_) = &self.phase else {
            return None;
        };
        let Phase::ClientsOnly(built) = std::mem::replace(&mut self.phase, Phase::Watching) else {
            unreachable!()
        };
        self.running.client = built.client.clone();
        Some(built)
    }

    pub(crate) fn has_server(&self) -> bool {
        self.server
    }

    pub(crate) fn ready(&mut self) -> Option<(NativeExecutables, PathBuf)> {
        let Phase::Restarting(built, _) = &self.phase else {
            return None;
        };
        if !asterune_platform::fs::exists(&self.snapshot) {
            return None;
        }
        let ready = (built.clone(), self.snapshot.clone());
        self.phase = Phase::Watching;
        Some(ready)
    }

    pub(crate) fn restarting(&mut self) -> bool {
        match &self.phase {
            Phase::Restarting(_, since)
                if since.elapsed() > asterune_platform::time::Duration::from_secs(15) =>
            {
                tracing::warn!("Restart cancelled. Timed out waiting for a playtest snapshot");
                let _ = asterune_platform::fs::remove_file(self.snapshot.with_extension("request"));
                self.phase = Phase::Watching;
                false
            }
            Phase::Restarting(..) => true,
            _ => false,
        }
    }
}

#[cfg(test)]
mod watch_tests {
    use std::path::Path;

    use super::*;

    fn test_plan(root: &Path) -> Plan {
        Plan {
            root: root.to_path_buf(),
            game: "Test".to_owned(),
            roles: vec![Role::Offline],
            fingerprint: 0,
            signatures: Default::default(),
        }
    }

    #[test]
    fn client_only_edit_restarts_only_clients() {
        let root = asterune_platform::fs::temp_dir().join(format!(
            "asterune-clients-only-{}",
            asterune_platform::process_id()
        ));
        asterune_platform::fs::create_dir_all(root.join("game")).unwrap();
        asterune_platform::fs::write(root.join("game/Cargo.toml"), "[package]\nname = \"game\"\n")
            .unwrap();
        let (old, new, other) = (
            root.join("server-1"),
            root.join("server-2"),
            root.join("server-3"),
        );
        asterune_platform::fs::write(&old, b"the same server").unwrap();
        asterune_platform::fs::write(&new, b"the same server").unwrap();
        asterune_platform::fs::write(&other, b"another server!").unwrap();
        assert!(same_file(&old, &new));
        assert!(!same_file(&old, &other), "same length, other bytes");
        let built = NativeExecutables {
            client: Some(root.join("client-2")),
            server: Some(new),
        };
        let mut watch = test_watch(&root, Phase::ClientsOnly(built.clone()));
        assert!(!watch.restarting(), "no snapshot is asked for");
        assert_eq!(watch.take_clients_only(), Some(built));
        assert_eq!(watch.take_clients_only(), None, "once");
        let _ = asterune_platform::fs::remove_dir_all(&root);
    }

    #[test]
    fn ansi_removal_preserves_diagnostic_text() {
        assert_eq!(
            strip_ansi("\u{1b}[0m\u{1b}[1m\u{1b}[38;5;9merror\u{1b}[0m: oops"),
            "error: oops"
        );
    }

    fn test_watch(root: &Path, phase: Phase) -> NativeWatch {
        let project = NativeProject::new(
            root,
            asterune_build::Runtime::rust(asterune_build::Preset::Full, "game"),
        )
        .unwrap();
        NativeWatch {
            plan: test_plan(root),
            server: false,
            project,
            sdk: Sdk::locate().unwrap(),
            inputs: Vec::new(),
            listed: asterune_platform::time::Instant::now(),
            snapshot: root.join("play.snapshot"),
            signatures: Default::default(),
            fingerprint: 0,
            checked: asterune_platform::time::Instant::now(),
            phase,
            running: NativeExecutables::default(),
            probation: None,
        }
    }

    #[test]
    fn source_edit_invalidates_fingerprint_and_rebuilds_snapshot() {
        use asterune_build::native::{build_inputs, inputs_fingerprint};
        let root = asterune_testkit::scratch_path("native-watch");
        let sources = root.join("game");
        asterune_platform::fs::create_dir_all(sources.join("src")).unwrap();
        asterune_platform::fs::write(sources.join("Cargo.toml"), "[package]\nname = \"game\"\n")
            .unwrap();
        asterune_platform::fs::write(sources.join("src/lib.rs"), "pub fn install() {}").unwrap();
        asterune_platform::fs::create_dir_all(sources.join("target")).unwrap();
        let project = NativeProject::new(
            &root,
            asterune_build::Runtime::rust(asterune_build::Preset::Full, "game"),
        )
        .unwrap();
        let sdk = Sdk::locate().unwrap();
        let fingerprint = || inputs_fingerprint(&build_inputs(&project, &sdk));
        let before = fingerprint();
        asterune_platform::fs::write(sources.join("target/ignored.rs"), "built").unwrap();
        assert_eq!(fingerprint(), before, "build output is not a source");
        asterune_platform::fs::write(
            sources.join("src/lib.rs"),
            "pub fn install() { /* edited */ }",
        )
        .unwrap();
        assert_ne!(fingerprint(), before, "an edit is a change");

        let snapshot = root.join("play.snapshot");
        let built = NativeExecutables {
            client: Some(root.join("game-offline")),
            server: None,
        };
        let mut watch = test_watch(
            &root,
            Phase::Restarting(built.clone(), asterune_platform::time::Instant::now()),
        );
        assert!(watch.restarting());
        assert!(
            watch.ready().is_none(),
            "the old game has not left its snapshot yet"
        );
        asterune_platform::fs::write(&snapshot, b"{}").unwrap();
        let (ready, from) = watch.ready().expect("the snapshot is there");
        assert_eq!(ready.client, built.client);
        assert_eq!(from, snapshot);
        assert!(!watch.restarting(), "back to watching");
        let _ = asterune_platform::fs::remove_dir_all(&root);
    }

    #[test]
    fn failed_restart_restores_last_working_build() {
        let root = asterune_testkit::scratch_path("native-rollback");
        asterune_platform::fs::create_dir_all(root.join("game")).unwrap();
        asterune_platform::fs::write(root.join("game/Cargo.toml"), "[package]\nname = \"game\"\n")
            .unwrap();
        let snapshot = root.join("play.snapshot");
        let mut watch = test_watch(&root, Phase::Watching);
        let build = |name: &str| NativeExecutables {
            client: Some(root.join(name)),
            server: None,
        };
        watch.set_running(build("first"));
        assert!(!watch.on_probation(), "nothing restarted yet");
        assert!(watch.roll_back().is_none());

        asterune_platform::fs::write(&snapshot, b"state").unwrap();
        watch.restarted(build("second"));
        asterune_platform::fs::remove_file(&snapshot).unwrap();
        assert!(watch.on_probation());
        let (previous, from) = watch.roll_back().expect("the last build");
        assert_eq!(previous.client, Some(root.join("first")));
        assert_eq!(
            asterune_platform::fs::read(&from).unwrap(),
            b"state",
            "the same snapshot"
        );
        assert_eq!(
            watch.running.client,
            Some(root.join("first")),
            "it runs again"
        );
        assert!(!watch.on_probation(), "rolled back once");

        asterune_platform::fs::write(&snapshot, b"later").unwrap();
        watch.restarted(build("third"));
        watch.probation.as_mut().unwrap().since -=
            PROBATION + asterune_platform::time::Duration::from_secs(1);
        assert!(
            !watch.on_probation(),
            "a game that started fine is the new build"
        );
        assert!(watch.roll_back().is_none());
        asterune_platform::fs::remove_dir_all(root).unwrap();
    }
}
