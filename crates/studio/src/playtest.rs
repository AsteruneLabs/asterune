mod astra_watch;
mod config;
mod content;
mod device;
mod embed;
mod inspect;
mod local;
mod native;
mod network;
#[cfg_attr(target_family = "wasm", allow(dead_code))]
mod output;
#[cfg(target_family = "wasm")]
mod page;
#[cfg_attr(target_family = "wasm", allow(dead_code))]
mod process;
mod run;

use asterune_platform::time::Duration;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::task::Poll;

use anyhow::{Result, bail};

use crate::mcp::session;
use crate::profiler::Store;
use crate::{OpenScenes, StudioProject};
use config::LaunchSettings;
use output::Telemetry;
use process::Ending;
use run::Run;

pub(crate) use config::{Emulation, PlayTopology};
pub(crate) use device::DeviceTarget;
pub(crate) use embed::EmbedSize;
#[cfg(test)]
pub(crate) use output::PlayLevel;
pub(crate) use output::PlayLine;

fn untrusted(project: &StudioProject) -> bool {
    !cfg!(target_family = "wasm") && !crate::code::trust::trusted(project.root())
}

struct PendingRun {
    build: crate::tasks::Spawned<native::NativeExecutables>,
    plan: native::Plan,
    topology: PlayTopology,
}

struct Prebuild {
    build: crate::tasks::Spawned<native::NativeExecutables>,
    plan: native::Plan,
    stale: bool,
}

#[derive(Debug, PartialEq, Eq)]
pub(crate) enum Begun {
    Playing,
    Building(crate::tasks::TaskId),
}

#[derive(Debug)]
pub(crate) enum BuildEnd {
    Started(PlayTopology),
    Cancelled,
    Failed(String),
}

#[derive(Default)]
pub(crate) struct PlaySupervisor {
    active: Option<Run>,
    telemetry: Telemetry,
    settings: LaunchSettings,
    ended: Option<Ending>,
    native_diagnostics: native::Diagnostics,
    building: Option<PendingRun>,
    prebuild: Option<Prebuild>,
    prebuild_wanted: bool,
    prebuilds_asked: u64,
    prebuilt: Option<PathBuf>,
    shown: Option<PathBuf>,
    native_watch: Option<native::NativeWatch>,
    astra_watch: Option<astra_watch::AstraWatch>,
    restarted: Option<bool>,
    edit_hinted: bool,
    edit_hint_due: bool,
    native_descriptor: Option<String>,
    mirrors: inspect::LiveMirrors,
    shown_view: Option<String>,
    metrics: local::MetricsWatch,
    told_playtesting: bool,
    view_pace: Option<Option<asterune_platform::time::Duration>>,
    #[cfg(test)]
    pretend: bool,
    #[cfg(test)]
    prebuild_in_tests: bool,
    #[cfg(test)]
    pretend_process: Option<(String, u32)>,
    last_snapshot: content::LastSnapshot,
}

impl PlaySupervisor {
    fn launch<T>(
        &mut self,
        token: &str,
        start: impl FnOnce(&mut Run, &LaunchSettings) -> Result<T>,
    ) -> Result<T> {
        self.stop()?;
        self.ended = None;
        let mut run = Run::new(self.telemetry.begin(token)?);
        match start(&mut run, &self.settings) {
            Ok(value) => {
                self.active = Some(run);
                Ok(value)
            }
            Err(error) => {
                if let Err(cleanup) = run.stop() {
                    self.active = Some(run);
                    return Err(
                        error.context(format!("playtest launch cleanup failed: {cleanup:#}"))
                    );
                }
                Err(error)
            }
        }
    }

    fn check(
        project: &StudioProject,
        parked: &OpenScenes,
        topology: PlayTopology,
    ) -> Result<Option<native::Plan>> {
        if topology.server && cfg!(target_family = "wasm") {
            bail!(
                "Browser playtests cannot host a dedicated server. Disable the server or use desktop Studio."
            );
        }
        if topology.clients == 0 && !topology.server {
            bail!("cannot start playtest with zero clients and no server");
        }
        let manifest = crate::project::application::checked(project.root())?;
        check_content(&manifest.runtime, project, parked)?;
        native::plan(project, topology)
    }

    #[cfg(test)]
    pub(crate) fn start_topology(
        &mut self,
        project: &StudioProject,
        parked: &OpenScenes,
        topology: PlayTopology,
    ) -> Result<()> {
        let plan = Self::check(project, parked, topology)?;
        let native = match &plan {
            None => None,
            Some(plan) => Some(
                plan.build(
                    &crate::tasks::TaskContext::detached(),
                    &self.native_diagnostics,
                )
                .map_err(|error| anyhow::anyhow!(error.into_message()))
                .inspect_err(|error| tracing::error!("Playtest build failed: {error:#}"))?,
            ),
        };
        self.launch_topology(project, parked, topology, plan.zip(native))
    }

    pub(crate) fn begin<H: 'static>(
        &mut self,
        project: &StudioProject,
        parked: &OpenScenes,
        topology: PlayTopology,
        hub: &mut crate::tasks::TaskHub<H>,
    ) -> Result<Begun> {
        let Some(plan) = Self::check(project, parked, topology)? else {
            self.launch_topology(project, parked, topology, None)?;
            return Ok(Begun::Playing);
        };
        let adopted = match self.prebuild.take() {
            Some(prebuild) if !prebuild.stale && prebuild.plan.same_build(&plan) => Some(prebuild),
            _ => None,
        };
        self.stop()?;
        self.ended = None;
        let (build, plan) = match adopted {
            Some(prebuild) => {
                tracing::info!(
                    "Waiting for background build of '{}' before starting playtest",
                    plan.game()
                );
                (prebuild.build, prebuild.plan)
            }
            None => {
                tracing::info!("Building '{}' for playtest", plan.game());
                let title = crate::i18n::tr!("playtest.tasks.building", game = plan.game());
                let build = plan.clone().spawn(
                    hub,
                    title,
                    "playtest.build",
                    Arc::clone(&self.native_diagnostics),
                    false,
                );
                (build, plan)
            }
        };
        let task = build.id();
        self.building = Some(PendingRun {
            build,
            plan,
            topology,
        });
        Ok(Begun::Building(task))
    }

    pub(crate) fn note_activity(&mut self) {
        let playtesting = self.active.is_some() || self.building.is_some();
        if playtesting != self.told_playtesting {
            self.told_playtesting = playtesting;
            asterune_telemetry::set_activity(playtesting.then_some("playtesting"));
        }
    }

    pub(crate) fn want_prebuild(&mut self) {
        self.prebuild_wanted = true;
        self.prebuilds_asked += 1;
    }

    #[cfg(test)]
    pub(crate) fn prebuilds_asked(&self) -> u64 {
        self.prebuilds_asked
    }

    pub(crate) fn prebuild_due(&self, root: &Path) -> bool {
        self.prebuild_wanted || self.prebuilt.as_deref() != Some(root)
    }

    pub(crate) fn prebuilding(&self) -> bool {
        self.prebuild.is_some()
    }

    pub(crate) fn prebuild<H: 'static>(
        &mut self,
        project: &StudioProject,
        hub: &mut crate::tasks::TaskHub<H>,
        allowed: bool,
    ) {
        #[cfg(test)]
        let allowed = allowed && self.prebuild_in_tests;
        self.prebuilt = Some(project.root().to_path_buf());
        self.prebuild_wanted = false;
        if !allowed || self.active.is_some() || self.building.is_some() {
            return;
        }
        if let Some(prebuild) = &mut self.prebuild {
            prebuild.stale = true;
            return;
        }
        let plan = match native::plan(project, PlayTopology::PLAY) {
            Ok(Some(plan)) => plan,
            Ok(None) => return,
            Err(error) => {
                tracing::debug!("No background build: {error:#}");
                return;
            }
        };
        let first = self.shown.as_deref() != Some(project.root());
        self.shown = Some(project.root().to_path_buf());
        let title = crate::i18n::tr!("playtest.tasks.preparing", game = plan.game());
        let build = plan.clone().spawn(
            hub,
            title,
            "playtest.prebuild",
            Arc::clone(&self.native_diagnostics),
            !first,
        );
        self.prebuild = Some(Prebuild {
            build,
            plan,
            stale: false,
        });
    }

    pub(crate) fn building(&self) -> Option<crate::tasks::TaskId> {
        self.building.as_ref().map(|pending| pending.build.id())
    }

    pub(crate) fn finish_build(
        &mut self,
        project: &StudioProject,
        parked: &OpenScenes,
    ) -> Option<BuildEnd> {
        let pending = self.building.as_mut()?;
        let answer = pending.build.take()?;
        let cancelled = pending.build.cancelled();
        let PendingRun { plan, topology, .. } = self.building.take()?;
        Some(match answer {
            Ok(_) if !plan.builds(project) => BuildEnd::Cancelled,
            Ok(native) => {
                match self.launch_topology(project, parked, topology, Some((plan, native))) {
                    Ok(()) => BuildEnd::Started(topology),
                    Err(error) => BuildEnd::Failed(format!("{error:#}")),
                }
            }
            Err(_) if cancelled => {
                tracing::info!("Playtest build cancelled");
                BuildEnd::Cancelled
            }
            Err(error) => {
                tracing::error!("Playtest build failed: {error}");
                BuildEnd::Failed(error)
            }
        })
    }

    pub(crate) fn pump<H: 'static>(
        &mut self,
        project: &StudioProject,
        hub: &mut crate::tasks::TaskHub<H>,
    ) {
        if let Some(prebuild) = &mut self.prebuild {
            if !prebuild.plan.builds(project) {
                self.prebuild = None;
            } else if prebuild.build.take().is_some() {
                let again = prebuild.stale;
                self.prebuild = None;
                if again {
                    self.prebuild(project, hub, true);
                }
            }
        }
        if self.active.is_none() {
            return;
        }
        if let Some(watch) = &mut self.native_watch
            && let native::Restart::Built(diagnostics) = watch.tick(hub)
        {
            *native::lock(&self.native_diagnostics) = diagnostics;
        }
    }

    pub(crate) fn note_edit_while_playing(&mut self) {
        #[cfg(test)]
        let playing = self.active.is_some() || self.pretend;
        #[cfg(not(test))]
        let playing = self.active.is_some();
        if playing && !self.edit_hinted {
            self.edit_hinted = true;
            self.edit_hint_due = true;
        }
    }

    pub(crate) fn take_edit_hint(&mut self) -> bool {
        std::mem::take(&mut self.edit_hint_due)
    }

    pub(crate) fn take_restarted(&mut self) -> Option<bool> {
        self.restarted.take()
    }

    pub(crate) fn watch_scripts(&mut self, project: &StudioProject, parked: &OpenScenes) {
        if self.active.is_none() {
            return;
        }
        if let Some(watch) = &mut self.astra_watch {
            match watch.tick(project, parked) {
                Ok(astra_watch::Edited::Restarting) => {
                    tracing::info!("Scripts changed. Restarting the playtest from the snapshot")
                }
                Ok(astra_watch::Edited::Noticed) => self.note_edit_while_playing(),
                Ok(astra_watch::Edited::Nothing) => {}
                Err(error) => {
                    tracing::warn!("Failed to restart playtest after script edit: {error:#}")
                }
            }
        }
    }

    fn launch_topology(
        &mut self,
        project: &StudioProject,
        parked: &OpenScenes,
        topology: PlayTopology,
        native: Option<(native::Plan, native::NativeExecutables)>,
    ) -> Result<()> {
        let token = session::token();
        tracing::info!(
            "Starting playtest of '{}' ({} client(s){})",
            project.manifest().name,
            topology.clients,
            if topology.server {
                ", dedicated server"
            } else {
                ""
            }
        );
        let (plan, native) = native.unzip();
        if let Some(built) = native
            .as_ref()
            .and_then(|native| native.client.as_ref().or(native.server.as_ref()))
        {
            match asterune_build::native::describe(built) {
                Ok(text) => self.native_descriptor = Some(text),
                Err(error) => tracing::warn!("{error}"),
            }
        }
        let restart_on_edit = crate::settings::enabled(crate::settings::PLAYTEST_RESTART_ON_EDIT);
        let watch = plan
            .filter(|_| restart_on_edit && (topology.server || topology.clients == 1))
            .map(|plan| {
                let snapshot = asterune_platform::fs::temp_dir()
                    .join(format!("asterune-play-{token}.snapshot"));
                native::NativeWatch::new(plan, topology.server, snapshot)
            })
            .transpose()
            .inspect_err(|error| tracing::warn!("Restart on edit disabled: {error:#}"))
            .ok()
            .flatten();
        let astra = (native.is_none() && (topology.server || topology.clients == 1)).then(|| {
            let snapshot =
                asterune_platform::fs::temp_dir().join(format!("asterune-play-{token}.snapshot"));
            astra_watch::AstraWatch::new(project, snapshot, restart_on_edit, topology.server)
        });
        let snapshot_request = watch
            .as_ref()
            .map(|watch| watch.snapshot_path().to_path_buf())
            .or_else(|| {
                astra
                    .as_ref()
                    .filter(|astra| astra.restarts())
                    .map(|astra| astra.snapshot_path().to_path_buf())
            });
        let mut live_dir = crate::settings::enabled(crate::settings::PLAYTEST_INSPECT)
            .then(|| inspect::LiveDir::create(&token))
            .transpose()
            .inspect_err(|error| tracing::warn!("Live inspection is off: {error}"))
            .ok()
            .flatten();
        self.settings.inspect_dir = live_dir.as_ref().map(|dir| dir.path().to_path_buf());
        self.mirrors.clear();
        let mut last = std::mem::take(&mut self.last_snapshot);
        let started = self.launch(&token, |run, settings| {
            run.live_dir = live_dir.take();
            run.start_local(
                settings,
                project,
                parked,
                topology,
                &token,
                native.as_ref(),
                snapshot_request.as_deref(),
                &mut last,
            )
        });
        self.last_snapshot = last;
        self.native_watch = watch.filter(|_| started.is_ok());
        self.astra_watch = astra.filter(|_| started.is_ok());
        self.edit_hinted = false;
        self.edit_hint_due = false;
        if let (Some(watch), Some(native)) = (&mut self.native_watch, native) {
            watch.set_running(native);
        }
        if let Err(error) = &started {
            tracing::error!("Playtest failed to start: {error:#}");
        }
        started
    }

    pub(crate) fn start_device(
        &mut self,
        project: &StudioProject,
        parked: &OpenScenes,
        target: DeviceTarget,
    ) -> Result<String> {
        let manifest = crate::project::application::checked(project.root())?;
        check_content(&manifest.runtime, project, parked)?;
        let token = session::token();
        tracing::info!(
            "Starting playtest of '{}' on device {}",
            project.manifest().name,
            target.label
        );
        let started = self.launch(&token, |run, settings| {
            run.start_device(settings, project, parked, target, &token)
        });
        if let Err(error) = &started {
            tracing::error!("Playtest failed to start on device: {error:#}");
        }
        started
    }

    pub(crate) fn take_native_descriptor(&mut self) -> Option<String> {
        self.native_descriptor.take()
    }

    pub(crate) fn native_diagnostics(&self) -> Vec<asterune_build::native::Diagnostic> {
        native::lock(&self.native_diagnostics).clone()
    }

    #[cfg(test)]
    pub(crate) fn pretend_native_diagnostics(
        &mut self,
        diagnostics: Vec<asterune_build::native::Diagnostic>,
    ) {
        *native::lock(&self.native_diagnostics) = diagnostics;
    }

    pub(crate) fn is_running(&mut self) -> bool {
        #[cfg(test)]
        if self.pretend {
            return true;
        }
        if let Some(run) = &mut self.active
            && let Err(error) = run.start_waiting_clients()
        {
            tracing::error!("Playtest failed to start: {error:#}");
        }
        if let (Some(run), Some(watch)) = (&mut self.active, &mut self.astra_watch)
            && watch.restarting()
        {
            let polled = run.poll();
            let left = match &polled {
                Poll::Ready(_) => true,
                Poll::Pending => watch.has_server() && !run.has("Server"),
            };
            if left {
                let status = match polled {
                    Poll::Ready(status) => status,
                    Poll::Pending => None,
                };
                match watch.ready() {
                    Some((snapshot, place)) => {
                        tracing::info!("Restarting playtest with modified scripts");
                        match run.restart_astra(&snapshot, place) {
                            Ok(()) => self.restarted = Some(false),
                            Err(error) => tracing::error!("{error:#}"),
                        }
                    }
                    None => {
                        watch.give_up();
                        self.ended = status;
                        self.active.take();
                        self.astra_watch = None;
                        tracing::info!("Playtest ended");
                        return false;
                    }
                }
            }
            return true;
        }
        if let (Some(run), Some(watch)) = (&mut self.active, &mut self.native_watch)
            && let Some(built) = watch.take_clients_only()
        {
            match run.restart_clients(&built) {
                Ok(()) => self.restarted = Some(true),
                Err(error) => tracing::error!("{error:#}"),
            }
            return true;
        }
        if let (Some(run), Some(watch)) = (&mut self.active, &mut self.native_watch) {
            if watch.restarting() {
                let left = match run.poll() {
                    Poll::Ready(_) => true,
                    Poll::Pending => watch.has_server() && !run.has("Server"),
                };
                if left && let Some((built, snapshot)) = watch.ready() {
                    tracing::info!("Restarting rebuilt playtest from snapshot");
                    let started = run.restart_native(&built, &snapshot);
                    watch.restarted(built);
                    match started {
                        Ok(()) => self.restarted = Some(true),
                        Err(error) => {
                            tracing::error!("{error:#}");
                            if let Some((previous, snapshot)) = watch.roll_back() {
                                tracing::error!(
                                    "Rebuilt game failed to load the snapshot. Restoring the previous build. See the game log for details"
                                );
                                let _ = run.poll();
                                if let Err(error) = run.restart_native(&previous, &snapshot) {
                                    tracing::error!("{error:#}");
                                }
                            }
                        }
                    }
                }
                return true;
            }
            if watch.on_probation() {
                let failed = match run.poll() {
                    Poll::Ready(status) => !status.is_some_and(|status| status.success()),
                    Poll::Pending => watch.has_server() && !run.has("Server"),
                };
                if failed && let Some((previous, snapshot)) = watch.roll_back() {
                    tracing::error!(
                        "Rebuilt game failed to load the snapshot. Restoring the previous build. See the game log for details"
                    );
                    if let Err(error) = run.restart_native(&previous, &snapshot) {
                        tracing::error!("{error:#}");
                    }
                    return true;
                }
            }
        }
        if let Some(run) = &mut self.active
            && let Poll::Ready(status) = run.poll()
        {
            match status.as_ref().map(|status| (status.success(), status)) {
                Some((true, _)) | None => tracing::info!("Playtest ended"),
                Some((false, status)) => tracing::warn!("Playtest ended: {status}"),
            }
            self.ended = status;
            self.active.take();
        }
        self.active.is_some()
    }

    pub(crate) fn stop(&mut self) -> Result<bool> {
        self.native_watch = None;
        self.astra_watch = None;
        if self.building.take().is_some() {
            tracing::info!("Playtest build cancelled");
            return Ok(true);
        }
        let Some(run) = &mut self.active else {
            return Ok(false);
        };
        let stopped = run.stop()?;
        self.active.take();
        self.mirrors.clear();
        tracing::info!("Playtest stopped");
        Ok(stopped)
    }

    pub(crate) fn pid(&self, label: &str) -> Option<u32> {
        #[cfg(test)]
        if let Some((pretend, pid)) = &self.pretend_process
            && pretend == label
        {
            return Some(*pid);
        }
        self.active.as_ref().and_then(|run| run.pid(label))
    }

    pub(crate) fn labels(&self) -> Vec<&str> {
        #[cfg(test)]
        if let Some((label, _)) = &self.pretend_process {
            return vec![label.as_str()];
        }
        self.active.as_ref().map_or_else(Vec::new, Run::labels)
    }

    #[cfg(test)]
    pub(crate) fn pretend_process(&mut self, label: &str, pid: u32) {
        self.pretend_process = Some((label.to_owned(), pid));
    }

    #[cfg_attr(not(test), allow(dead_code))]
    pub(crate) fn snapshot_path(&self) -> Option<&PathBuf> {
        self.active.as_ref().and_then(Run::snapshot_path)
    }

    pub(crate) fn server_address(&self) -> Option<std::net::SocketAddr> {
        let listen = self.active.as_ref()?.listen?;
        Some(std::net::SocketAddr::from(([127, 0, 0, 1], listen)))
    }

    pub(crate) fn server_metrics(&self) -> Option<serde_json::Value> {
        let status = self.active.as_ref()?.status?;
        self.metrics.latest(status)
    }

    fn send_control(&mut self, label: Option<&str>, record: &str) {
        if let Some(run) = &mut self.active {
            run.send_control(label, record);
        }
    }

    pub(crate) fn set_debug_launch(&mut self, launch: Option<String>) {
        self.settings.debug_launch = launch;
    }

    pub(crate) fn set_devtools_launch(&mut self, launch: Option<String>) {
        self.settings.devtools_launch = launch;
    }

    pub(crate) fn send_inspect(
        &mut self,
        label: Option<&str>,
        command: &asterune_game_core::inspect::Command,
    ) {
        let record = serde_json::json!({
            "inspect": asterune_game_core::inspect::command_json(command),
        })
        .to_string();
        match (command, &mut self.active) {
            (asterune_game_core::inspect::Command::Live { .. }, Some(run)) => {
                run.send_kept(label, "live", &record);
            }
            _ => self.send_control(label, &record),
        }
    }

    pub(crate) fn inspected(&self) -> bool {
        self.active.as_ref().is_some_and(|run| {
            run.live_dir.is_some() && run.labels().iter().any(|label| *label != "Server")
        })
    }

    pub(crate) fn inspectable(&self, label: &str) -> bool {
        self.inspected() && label != "Server" && self.labels().contains(&label)
    }

    pub(crate) fn live_state(&mut self, focus: Option<&str>) -> serde_json::Value {
        let records = self.telemetry.live();
        let clocks = records.clocks();
        let main = inspect::default_label(&self.labels());
        if let Some(label) = focus.map(str::to_owned).or_else(|| main.clone()) {
            let _ = self.mirrors.mirror(&records, &label);
        }
        let mut state = inspect::state_json(&clocks, &self.mirrors);
        state["inspected"] = self.inspected().into();
        state["main"] = main.into();
        state
    }

    pub(crate) fn fresh_mirror(&mut self, label: &str, patience: Duration) -> bool {
        let records = self.telemetry.live();
        let before = records.revision(label);
        self.send_inspect(Some(label), &asterune_game_core::inspect::Command::Snapshot);
        let deadline = asterune_platform::time::Instant::now() + patience;
        loop {
            let left = deadline.saturating_duration_since(asterune_platform::time::Instant::now());
            let step = left.min(Duration::from_millis(50));
            if self.mirrors.wait(&records, label, before, step) {
                return true;
            }
            if left.is_zero() || !self.process_running(label) {
                return false;
            }
        }
    }

    fn process_running(&mut self, label: &str) -> bool {
        #[cfg(test)]
        if self
            .pretend_process
            .as_ref()
            .is_some_and(|(pretend, _)| pretend == label)
        {
            return true;
        }
        self.active.as_mut().is_some_and(|run| run.running(label))
    }

    pub(crate) fn set_embed_size(&mut self, size: Option<EmbedSize>) {
        self.settings.embed_size = size;
    }

    pub(crate) fn pump_views(&mut self) -> bool {
        let shown = self.shown().map(|view| view.label.clone());
        let pace = self.view_pace;
        let Some(run) = &mut self.active else {
            return false;
        };
        let mut moved = false;
        for view in &mut run.embeds {
            if let Some(pace) = pace {
                let on_show = pace.filter(|_| shown.as_ref() == Some(&view.label));
                view.pace(
                    Some(on_show.unwrap_or(embed::HIDDEN_INTERVAL)),
                    on_show.is_some(),
                );
            }
            moved |= view.pump();
        }
        moved
    }

    pub(crate) fn set_view_pace(&mut self, every: Option<asterune_platform::time::Duration>) {
        self.view_pace = Some(every);
    }

    fn shown(&self) -> Option<&embed::EmbedView> {
        let run = self.active.as_ref()?;
        let mut live = run.embeds.iter().filter(|view| run.has(&view.label));
        let first = live.clone().next();
        live.find(|view| Some(&view.label) == self.shown_view.as_ref())
            .or(first)
    }

    pub(crate) fn show_view(&mut self, label: &str) {
        self.shown_view = Some(label.to_owned());
    }

    #[cfg(test)]
    pub(crate) fn view_stats(&self) -> serde_json::Value {
        self.shown()
            .map_or(serde_json::Value::Null, embed::EmbedView::stats)
    }

    pub(crate) fn views_json(&self) -> serde_json::Value {
        let shown = self.shown().map(|view| view.label.clone());
        serde_json::json!({
            "views": self
                .active
                .as_ref()
                .map(|run| {
                    run.embeds
                        .iter()
                        .filter(|view| run.has(&view.label))
                        .map(embed::EmbedView::json)
                        .collect::<Vec<_>>()
                })
                .unwrap_or_default(),
            "shown": shown,
        })
    }

    pub(crate) fn play_view(&self) -> Option<(String, asterune_game_core::PlayView)> {
        let view = self.shown()?;
        let live = self.telemetry.live();
        Some((
            view.label.clone(),
            asterune_game_core::PlayView {
                process: self.pid(&view.label).unwrap_or_default(),
                frame: view.frame_size(),
                cursor_locked: live.cursor_locked(&view.label),
                text_input: live.text_input(&view.label),
            },
        ))
    }

    pub(crate) fn send_play_input(&mut self, events: &[asterune_game_core::embed::EmbedInput]) {
        let Some(label) = self.shown().map(|view| view.label.clone()) else {
            return;
        };
        let line = asterune_game_core::embed::input_line(events);
        self.send_control(Some(&label), &line);
    }

    pub(crate) fn main_label(&self) -> Option<String> {
        inspect::default_label(&self.labels())
    }

    pub(crate) fn take_live_refusals(&self) -> Vec<String> {
        self.telemetry.live().take_refused()
    }

    pub(crate) fn live_mirror(&mut self, label: Option<&str>) -> Option<&mut inspect::Mirror> {
        let label = match label {
            Some(label) => label.to_owned(),
            None => inspect::default_label(&self.labels())?,
        };
        let records = self.telemetry.live();
        self.mirrors.mirror(&records, &label)
    }

    pub(crate) fn send_devtools(&mut self, label: Option<&str>, patch: &serde_json::Value) {
        let record = serde_json::json!({ "devtools": patch });
        self.send_control(label, &record.to_string());
    }

    pub(crate) fn set_emulation(&mut self, emulation: Option<Emulation>) {
        self.settings.emulation = emulation;
    }

    pub(crate) fn emulation(&self) -> Option<Emulation> {
        self.settings.emulation
    }

    pub(crate) fn debugging(&self) -> bool {
        self.settings.debug_launch.is_some()
    }

    pub(crate) fn send_debugger(&mut self, label: Option<&str>, command: &serde_json::Value) {
        let record = serde_json::json!({ "debugger": command });
        self.send_control(label, &record.to_string());
    }

    pub(crate) fn set_profile_settings(&mut self, settings: Option<String>) {
        self.settings.profile_settings = settings;
    }

    pub(crate) fn send_profile_settings(&mut self, record: &str) {
        self.send_control(None, record);
    }

    #[cfg(test)]
    pub(crate) fn prebuild_in_tests(&mut self) {
        self.prebuild_in_tests = true;
        self.prebuild_wanted = true;
    }

    #[cfg(test)]
    pub(crate) fn pretend_running(&mut self, running: bool) {
        self.pretend = running;
        self.edit_hinted = false;
    }

    pub(crate) fn take_ended(&mut self) -> Option<Ending> {
        self.ended.take()
    }

    pub(crate) fn drain_requests(&self) -> Vec<serde_json::Value> {
        self.telemetry.drain_requests()
    }

    pub(crate) fn devtools(&self) -> Vec<(String, serde_json::Value)> {
        self.telemetry.devtools()
    }

    pub(crate) fn drain_debug(&self) -> Vec<(String, serde_json::Value)> {
        self.telemetry.drain_debug()
    }

    pub(crate) fn wait_reply(
        &self,
        label: &str,
        seq: u64,
        patience: Duration,
    ) -> Option<serde_json::Value> {
        self.telemetry.wait_reply(label, seq, patience)
    }

    pub(crate) fn drain_output(&self) -> Vec<PlayLine> {
        self.telemetry.drain_output()
    }

    pub(crate) fn profiles(&self) -> Arc<Mutex<Store>> {
        self.telemetry.profiles()
    }

    pub(crate) fn network(&self, since: u64) -> Option<(u64, Vec<serde_json::Value>)> {
        self.telemetry.network(since)
    }

    pub(crate) fn network_detail(&self, key: u64) -> Option<serde_json::Value> {
        self.telemetry.network_detail(key)
    }

    pub(crate) fn clear_network(&self) {
        self.telemetry.clear_network();
    }

    #[cfg(test)]
    pub(crate) fn pretend_http(&self, label: &str, record: serde_json::Value) {
        self.telemetry.pretend_http(label, record);
    }

    pub(crate) fn schedules(&self, since: u64) -> Option<(u64, Vec<(String, serde_json::Value)>)> {
        self.telemetry.schedules(since)
    }

    #[cfg(test)]
    pub(crate) fn pretend_debug_event(&self, label: &str, event: serde_json::Value) {
        self.telemetry.pretend_debug_event(label, event)
    }

    #[cfg(test)]
    pub(crate) fn pretend_devtools(&self, label: &str, state: serde_json::Value) {
        self.telemetry.pretend_devtools(label, state)
    }

    #[cfg(test)]
    pub(crate) fn pretend_schedule(&self, label: &str, schedule: serde_json::Value) {
        self.telemetry.pretend_schedule(label, schedule)
    }
}

#[cfg(test)]
mod tests;

pub(crate) fn check_content(
    runtime: &asterune_build::Runtime,
    project: &StudioProject,
    parked: &OpenScenes,
) -> Result<()> {
    let mut errors = Vec::new();
    let places =
        std::iter::once((project.scene_key().unwrap_or("place"), project)).chain(parked.iter());
    for (key, place) in places {
        let counts = crate::export::preflight::class_counts(place.document().arena());
        for missing in asterune_build::content::check_all(
            runtime,
            counts.iter().map(|(class, count)| (*class, *count)),
        ) {
            let line = format!("{key}: {missing} ({})", missing.fix(runtime.language));
            if missing.is_error() {
                errors.push(line);
            } else {
                tracing::warn!("{line}");
            }
        }
    }
    if !errors.is_empty() {
        bail!("{}", errors.join("\n"));
    }
    Ok(())
}
