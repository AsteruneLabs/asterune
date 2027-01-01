use std::path::PathBuf;
use std::process::Command;
use std::task::Poll;

use anyhow::Result;

use super::content::Snapshot;
use super::output::RunOutput;
use super::process::{Ending, PlayProcess};

pub(super) struct Relaunch {
    program: PathBuf,
    args: Vec<std::ffi::OsString>,
    envs: Vec<(std::ffi::OsString, Option<std::ffi::OsString>)>,
    dir: Option<PathBuf>,
    label: String,
}

impl Relaunch {
    fn command(&self, executable: &std::path::Path) -> Command {
        let mut command = Command::new(executable);
        command.args(&self.args);
        if let Some(dir) = &self.dir {
            command.current_dir(dir);
        }
        for (key, value) in &self.envs {
            match value {
                Some(value) => command.env(key, value),
                None => command.env_remove(key),
            };
        }
        command
    }

    pub(super) fn of(command: &Command, label: &str) -> Self {
        Self {
            program: PathBuf::from(command.get_program()),
            args: command.get_args().map(ToOwned::to_owned).collect(),
            envs: command
                .get_envs()
                .map(|(key, value)| (key.to_owned(), value.map(ToOwned::to_owned)))
                .collect(),
            dir: command.get_current_dir().map(ToOwned::to_owned),
            label: label.to_owned(),
        }
    }
}

pub(super) struct Run {
    processes: Vec<PlayProcess>,
    pub(super) relaunch: Vec<Relaunch>,
    pub(super) snapshot: Option<std::sync::Arc<Snapshot>>,
    pub(super) status: Option<u16>,
    pub(super) listen: Option<u16>,
    exits: Option<Ending>,
    pub(super) output: RunOutput,
    pub(super) waiting_clients: Option<Vec<(Command, String)>>,
    pub(super) live_dir: Option<super::inspect::LiveDir>,
    pub(super) embeds: Vec<super::embed::EmbedView>,
    kept: std::collections::BTreeMap<String, std::collections::BTreeMap<String, String>>,
}

impl Run {
    pub(super) fn new(output: RunOutput) -> Self {
        Self {
            processes: Vec::new(),
            relaunch: Vec::new(),
            snapshot: None,
            status: None,
            listen: None,
            exits: None,
            output,
            waiting_clients: None,
            live_dir: None,
            embeds: Vec::new(),
            kept: std::collections::BTreeMap::new(),
        }
    }

    pub(super) fn push(&mut self, process: PlayProcess) {
        self.processes.push(process);
    }

    pub(super) fn spawn(
        &mut self,
        command: Command,
        label: &str,
        whose: &'static str,
    ) -> Result<()> {
        self.output.forget_live(label);
        let mut process = PlayProcess::local(command, label, whose, self.output.router(label))?;
        for record in self
            .kept
            .get(label)
            .into_iter()
            .flat_map(|kept| kept.values())
        {
            process.control(&self.output.control_line(record));
        }
        self.push(process);
        self.prune_live_files();
        Ok(())
    }

    fn prune_live_files(&self) {
        let Some(dir) = &self.live_dir else {
            return;
        };
        let Ok(entries) = asterune_platform::fs::read_dir(dir.path()) else {
            return;
        };
        let running: Vec<u32> = self
            .processes
            .iter()
            .filter_map(super::process::PlayProcess::pid)
            .collect();
        for entry in entries.flatten() {
            let name = entry.file_name();
            let pid = name
                .to_str()
                .and_then(|name| name.strip_prefix("live-"))
                .and_then(|rest| rest.split('-').next())
                .and_then(|pid| pid.parse::<u32>().ok());
            if pid.is_some_and(|pid| !running.contains(&pid)) {
                let _ = asterune_platform::fs::remove_file(entry.path());
            }
        }
    }

    pub(super) fn send_kept(&mut self, label: Option<&str>, kind: &str, record: &str) {
        let labels: Vec<String> = match label {
            Some(label) => vec![label.to_owned()],
            None => self.labels().into_iter().map(str::to_owned).collect(),
        };
        for label in labels {
            self.kept
                .entry(label)
                .or_default()
                .insert(kind.to_owned(), record.to_owned());
        }
        self.send_control(label, record);
    }

    pub(super) fn restart_native(
        &mut self,
        built: &super::native::NativeExecutables,
        snapshot: &std::path::Path,
    ) -> Result<()> {
        if self.relaunch.is_empty() {
            anyhow::bail!("active playtest has no native executable to restart");
        }
        self.exits = None;
        let server = self
            .relaunch
            .iter()
            .position(|launch| launch.label == "Server");
        if let Some(server) = server {
            for index in (0..self.processes.len()).rev() {
                if self.processes[index].label != "Server" {
                    self.processes[index].stop()?;
                    self.processes.remove(index);
                }
            }
            let executable = built
                .server
                .as_deref()
                .ok_or_else(|| anyhow::anyhow!("rebuild produced no server executable"))?;
            let launch = &self.relaunch[server];
            let mut command = launch.command(executable);
            command.arg("--restore").arg(snapshot);
            let label = launch.label.clone();
            self.spawn(command, &label, "failed to restart the rebuilt server")?;
            if let Some(status) = self.status {
                self.wait_for_server(status, asterune_platform::time::Duration::from_secs(30))?;
            }
        }
        if self.relaunch.iter().all(|launch| launch.label == "Server") {
            return Ok(());
        }
        let executable = built
            .client
            .as_deref()
            .ok_or_else(|| anyhow::anyhow!("rebuild produced no client executable"))?;
        let clients: Vec<(Command, String)> = self
            .relaunch
            .iter()
            .filter(|launch| launch.label != "Server")
            .map(|launch| {
                let mut command = launch.command(executable);
                if server.is_none() {
                    command.arg("--restore").arg(snapshot);
                }
                (command, launch.label.clone())
            })
            .collect();
        for (command, label) in clients {
            self.spawn(command, &label, "failed to restart the rebuilt game")?;
        }
        Ok(())
    }

    pub(super) fn restart_astra(
        &mut self,
        snapshot: &std::path::Path,
        place: super::content::Snapshot,
    ) -> Result<()> {
        if self.relaunch.is_empty() {
            anyhow::bail!("active playtest has no processes to restart");
        }
        self.exits = None;
        let old = self
            .snapshot
            .as_ref()
            .map(|snapshot| snapshot.path().to_path_buf());
        for launch in &mut self.relaunch {
            if let Some(old) = &old {
                for arg in &mut launch.args {
                    if std::path::Path::new(arg) == old.as_path() {
                        *arg = place.path().as_os_str().to_owned();
                    }
                }
            }
        }
        self.snapshot = Some(std::sync::Arc::new(place));
        let server = self
            .relaunch
            .iter()
            .position(|launch| launch.label == "Server");
        if let Some(server) = server {
            for index in (0..self.processes.len()).rev() {
                if self.processes[index].label != "Server" {
                    self.processes[index].stop()?;
                    self.processes.remove(index);
                }
            }
            let launch = &self.relaunch[server];
            let mut command = launch.command(&launch.program);
            command.arg("--restore").arg(snapshot);
            self.spawn(command, "Server", "failed to restart the playtest server")?;
            if let Some(status) = self.status {
                self.wait_for_server(status, asterune_platform::time::Duration::from_secs(30))?;
            }
        }
        let clients: Vec<(Command, String)> = self
            .relaunch
            .iter()
            .filter(|launch| launch.label != "Server")
            .map(|launch| {
                let mut command = launch.command(&launch.program);
                if server.is_none() {
                    command.arg("--restore").arg(snapshot);
                }
                (command, launch.label.clone())
            })
            .collect();
        for (command, label) in clients {
            self.spawn(command, &label, "failed to restart the playtest")?;
        }
        Ok(())
    }

    pub(super) fn restart_clients(
        &mut self,
        built: &super::native::NativeExecutables,
    ) -> Result<()> {
        let executable = built
            .client
            .as_deref()
            .ok_or_else(|| anyhow::anyhow!("rebuild produced no client executable"))?;
        for index in (0..self.processes.len()).rev() {
            if self.processes[index].label != "Server" {
                self.processes[index].stop()?;
                self.processes.remove(index);
            }
        }
        let clients: Vec<(Command, String)> = self
            .relaunch
            .iter()
            .filter(|launch| launch.label != "Server")
            .map(|launch| (launch.command(executable), launch.label.clone()))
            .collect();
        for (command, label) in clients {
            self.spawn(command, &label, "failed to restart the rebuilt client")?;
        }
        Ok(())
    }

    pub(super) fn running(&mut self, label: &str) -> bool {
        self.processes
            .iter_mut()
            .any(|process| process.label == label && process.exited().is_none())
    }

    pub(super) fn has(&self, label: &str) -> bool {
        self.processes.iter().any(|process| process.label == label)
    }

    pub(super) fn pid(&self, label: &str) -> Option<u32> {
        self.processes
            .iter()
            .find(|process| process.label == label)
            .and_then(super::process::PlayProcess::pid)
    }

    pub(super) fn labels(&self) -> Vec<&str> {
        self.processes.iter().map(|p| p.label.as_str()).collect()
    }

    pub(super) fn snapshot_path(&self) -> Option<&PathBuf> {
        self.snapshot.as_ref().map(|snapshot| snapshot.path_buf())
    }

    pub(super) fn send_control(&mut self, label: Option<&str>, record: &str) {
        let line = self.output.control_line(record);
        for process in &mut self.processes {
            if label.is_none_or(|label| label == process.label) {
                process.control(&line);
            }
        }
    }

    pub(super) fn poll(&mut self) -> Poll<Option<Ending>> {
        self.processes.retain_mut(|process| {
            if let Some(status) = process.exited() {
                if !self.exits.is_some_and(|previous| !previous.success()) {
                    self.exits = Some(status);
                }
                false
            } else {
                true
            }
        });
        if self.processes.is_empty() {
            Poll::Ready(self.exits.take())
        } else {
            Poll::Pending
        }
    }

    pub(super) fn stop(&mut self) -> Result<bool> {
        let was_running = !self.processes.is_empty();
        self.exits = None;
        let mut first_error = None;
        // A failed stop must not drop or skip the remaining children. Keep
        // failed handles and their snapshot so another stop can retry.
        for index in (0..self.processes.len()).rev() {
            match self.processes[index].stop() {
                Ok(()) => {
                    self.processes.remove(index);
                }
                Err(error) => {
                    if first_error.is_none() {
                        first_error = Some(error);
                    }
                }
            }
        }
        if self.processes.is_empty() {
            self.status = None;
            self.snapshot.take();
            self.output.finish();
        }
        match first_error {
            Some(error) => Err(error),
            None => Ok(was_running),
        }
    }
}

impl Drop for Run {
    fn drop(&mut self) {
        let _ = self.stop();
        self.output.finish();
    }
}
