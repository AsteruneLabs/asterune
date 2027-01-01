use std::process::{Command, ExitStatus};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};

use anyhow::{Context, Result};
use asterune_bridge::host::Host;

#[cfg(not(target_family = "wasm"))]
use super::output::read_stream;
use super::output::{LineRouter, OutputReader};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Ending {
    Exited(ExitStatus),
    Finished,
    Failed,
}

impl Ending {
    pub(crate) fn code(self) -> Option<i32> {
        match self {
            Self::Exited(status) => status.code(),
            Self::Finished => Some(0),
            Self::Failed => Some(1),
        }
    }

    pub(crate) fn success(self) -> bool {
        self.code() == Some(0)
    }
}

impl std::fmt::Display for Ending {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Exited(status) => status.fmt(f),
            Self::Finished => f.write_str("finished"),
            Self::Failed => f.write_str("failed"),
        }
    }
}

#[derive(Clone, Default)]
pub(super) enum DeviceStatus {
    #[default]
    Running,
    Finished(Option<String>),
}

pub(super) struct PlayProcess {
    pub(super) label: String,
    kind: ProcessKind,
    stopped: bool,
    readers: Vec<OutputReader>,
}

enum ProcessKind {
    Starting {
        started: std::sync::mpsc::Receiver<std::io::Result<(ChildProcess, Vec<OutputReader>)>>,
        control: ControlPipe,
        pid: Arc<std::sync::atomic::AtomicU32>,
        whose: &'static str,
    },
    Local {
        child: ChildProcess,
        control: Option<ControlPipe>,
    },
    Gone,
    Device {
        run: String,
        host: Arc<Host>,
        ended: Arc<Mutex<DeviceStatus>>,
    },
    #[cfg(target_family = "wasm")]
    Page(super::page::Game),
}

impl PlayProcess {
    #[cfg(target_family = "wasm")]
    pub(super) fn local(
        command: Command,
        label: &str,
        _whose: &'static str,
        router: LineRouter,
    ) -> Result<Self> {
        Ok(Self {
            label: label.to_owned(),
            kind: ProcessKind::Page(super::page::Game::start(&command, label, router)),
            stopped: false,
            readers: Vec::new(),
        })
    }

    #[cfg(not(target_family = "wasm"))]
    pub(super) fn local(
        mut command: Command,
        label: &str,
        whose: &'static str,
        router: LineRouter,
    ) -> Result<Self> {
        let program = std::path::Path::new(command.get_program());
        if program.components().count() > 1 && !asterune_platform::fs::exists(program) {
            return Err(
                anyhow::Error::new(std::io::Error::from(std::io::ErrorKind::NotFound))
                    .context(whose),
            );
        }
        let (control, inbox) = ControlPipe::channel();
        let pid = Arc::new(std::sync::atomic::AtomicU32::new(0));
        let spawned_pid = Arc::clone(&pid);
        let (sender, started) = std::sync::mpsc::sync_channel(1);
        asterune_platform::thread::Builder::new()
            .name("playtest-spawn".into())
            .spawn(move || {
                let started = start_child(&mut command).map(|mut child| {
                    spawned_pid.store(child.id(), Ordering::Release);
                    match child.take_stdin() {
                        Some(stdin) => inbox.start(stdin),
                        None => inbox.close(),
                    }
                    let mut readers = Vec::new();
                    let (stdout, stderr) = (child.take_stdout(), child.take_stderr());
                    for (stream, error) in [(stdout, false), (stderr, true)] {
                        let Some(stream) = stream else { continue };
                        match read_stream(stream, error, router.clone()) {
                            Ok(reader) => readers.push(reader),
                            Err(problem) => tracing::warn!("{whose}: {problem:#}"),
                        }
                    }
                    (child, readers)
                });
                let _ = sender.send(started);
            })
            .context(whose)?;
        Ok(Self {
            label: label.to_owned(),
            kind: ProcessKind::Starting {
                started,
                control,
                pid,
                whose,
            },
            stopped: false,
            readers: Vec::new(),
        })
    }

    fn settle(&mut self, wait: bool) -> bool {
        let ProcessKind::Starting { started, .. } = &self.kind else {
            return false;
        };
        let outcome = if wait {
            started.recv().unwrap_or_else(|_| {
                Err(std::io::Error::other(
                    "Playtest launch thread exited before reporting a result",
                ))
            })
        } else {
            match started.try_recv() {
                Ok(outcome) => outcome,
                Err(std::sync::mpsc::TryRecvError::Empty) => return true,
                Err(std::sync::mpsc::TryRecvError::Disconnected) => Err(std::io::Error::other(
                    "Playtest launch thread exited before reporting a result",
                )),
            }
        };
        let ProcessKind::Starting { control, whose, .. } =
            std::mem::replace(&mut self.kind, ProcessKind::Gone)
        else {
            unreachable!("matched above");
        };
        match outcome {
            Ok((child, readers)) => {
                self.readers = readers;
                self.kind = ProcessKind::Local {
                    child,
                    control: Some(control),
                };
            }
            Err(error) => {
                tracing::error!("{whose} ({}): {error}", self.label);
                self.stopped = true;
            }
        }
        false
    }

    pub(super) fn pid(&self) -> Option<u32> {
        match &self.kind {
            ProcessKind::Local { child, .. } => Some(child.id()),
            ProcessKind::Starting { pid, .. } => {
                Some(pid.load(Ordering::Acquire)).filter(|pid| *pid != 0)
            }
            ProcessKind::Device { .. } | ProcessKind::Gone => None,
            #[cfg(target_family = "wasm")]
            ProcessKind::Page(game) => Some(game.number()),
        }
    }

    pub(super) fn device(
        label: String,
        run: String,
        host: Arc<Host>,
        ended: Arc<Mutex<DeviceStatus>>,
    ) -> Self {
        Self {
            label,
            kind: ProcessKind::Device { run, host, ended },
            stopped: false,
            readers: Vec::new(),
        }
    }

    pub(super) fn control(&mut self, line: &str) -> bool {
        self.settle(false);
        if self.stopped {
            return false;
        }
        match &mut self.kind {
            ProcessKind::Starting { control, .. } => control.send(line),
            ProcessKind::Local { control, .. } => {
                if control.as_ref().is_some_and(|pipe| !pipe.send(line)) {
                    *control = None;
                }
                control.is_some()
            }
            ProcessKind::Device { run, host, .. } => host.control(run, line),
            ProcessKind::Gone => false,
            #[cfg(target_family = "wasm")]
            ProcessKind::Page(game) => game.control(line),
        }
    }

    pub(super) fn exited(&mut self) -> Option<Ending> {
        if self.settle(false) {
            return None;
        }
        let status = match &mut self.kind {
            ProcessKind::Starting { .. } => None,
            ProcessKind::Gone => Some(Ending::Failed),
            ProcessKind::Local { child, .. } => child.try_wait().ok().flatten().map(Ending::Exited),
            ProcessKind::Device { ended, .. } => match ended.lock().ok()?.clone() {
                DeviceStatus::Running => None,
                DeviceStatus::Finished(None) => Some(Ending::Finished),
                DeviceStatus::Finished(Some(_)) => Some(Ending::Failed),
            },
            #[cfg(target_family = "wasm")]
            ProcessKind::Page(game) => game.ended(),
        };
        if status.is_some() {
            self.stopped = true;
            self.finish_readers();
        }
        status
    }

    pub(super) fn stop(&mut self) -> Result<()> {
        if self.stopped {
            return Ok(());
        }
        if self.settle(false) {
            let ProcessKind::Starting { started, .. } =
                std::mem::replace(&mut self.kind, ProcessKind::Gone)
            else {
                unreachable!("matched above");
            };
            let _ = asterune_platform::thread::Builder::new()
                .name("playtest-reap".into())
                .spawn(move || {
                    if let Ok(Ok((mut child, readers))) = started.recv() {
                        let _ = child.kill();
                        let _ = child.wait();
                        let deadline = asterune_platform::time::Instant::now()
                            + asterune_platform::time::Duration::from_millis(250);
                        for reader in readers {
                            reader.finish(deadline);
                        }
                    }
                });
            self.stopped = true;
            return Ok(());
        }
        match &mut self.kind {
            ProcessKind::Starting { .. } => unreachable!("handled above"),
            ProcessKind::Gone => {}
            ProcessKind::Local { child, .. } => {
                if child.try_wait()?.is_none() {
                    child
                        .kill()
                        .with_context(|| format!("failed to stop the {} process", self.label))?;
                }
                let ProcessKind::Local { mut child, .. } =
                    std::mem::replace(&mut self.kind, ProcessKind::Gone)
                else {
                    unreachable!("matched above");
                };
                let readers = std::mem::take(&mut self.readers);
                let label = self.label.clone();
                let reaped = asterune_platform::thread::Builder::new()
                    .name("playtest-reap".into())
                    .spawn(move || {
                        if let Err(error) = child.wait() {
                            tracing::warn!("failed to reap the {label} process: {error}");
                        }
                        let deadline = asterune_platform::time::Instant::now()
                            + asterune_platform::time::Duration::from_millis(250);
                        for reader in readers {
                            reader.finish(deadline);
                        }
                    });
                if let Err(error) = reaped {
                    tracing::warn!(
                        "Failed to spawn reaper thread for {} process: {error}",
                        self.label
                    );
                }
            }
            ProcessKind::Device { run, host, .. } => host.stop(run),
            #[cfg(target_family = "wasm")]
            ProcessKind::Page(_) => self.kind = ProcessKind::Gone,
        }
        self.stopped = true;
        self.finish_readers();
        Ok(())
    }

    fn finish_readers(&mut self) {
        let deadline = asterune_platform::time::Instant::now()
            + asterune_platform::time::Duration::from_millis(250);
        for reader in self.readers.drain(..) {
            reader.finish(deadline);
        }
    }
}

impl Drop for PlayProcess {
    fn drop(&mut self) {
        let _ = self.stop();
    }
}

type ChildProcess = asterune_spawn::Child;

fn start_child(command: &mut Command) -> std::io::Result<ChildProcess> {
    ChildProcess::start(command, asterune_spawn::Piped::ALL)
}

const CONTROL_BACKLOG: usize = 4096;

struct ControlPipe {
    lines: std::sync::mpsc::SyncSender<String>,
    closed: Arc<AtomicBool>,
    warned: AtomicBool,
}

struct ControlInbox {
    inbox: std::sync::mpsc::Receiver<String>,
    closed: Arc<AtomicBool>,
}

impl ControlInbox {
    fn start(self, mut pipe: impl std::io::Write + Send + 'static) {
        let Self { inbox, closed } = self;
        let writer_closed = Arc::clone(&closed);
        let spawned = asterune_platform::thread::Builder::new()
            .name("playtest-control".into())
            .spawn(move || {
                while let Ok(line) = inbox.recv() {
                    if writeln!(pipe, "{line}").is_err() || pipe.flush().is_err() {
                        break;
                    }
                }
                writer_closed.store(true, Ordering::Release);
            });
        if let Err(error) = spawned {
            tracing::warn!("Failed to spawn control pipe writer for playtest process: {error}");
            closed.store(true, Ordering::Release);
        }
    }

    fn close(self) {
        self.closed.store(true, Ordering::Release);
    }
}

impl ControlPipe {
    #[cfg(all(test, unix))]
    fn new(pipe: std::process::ChildStdin) -> Self {
        let (control, inbox) = Self::channel();
        inbox.start(pipe);
        control
    }

    fn channel() -> (Self, ControlInbox) {
        let (lines, inbox) = std::sync::mpsc::sync_channel::<String>(CONTROL_BACKLOG);
        let closed = Arc::new(AtomicBool::new(false));
        (
            Self {
                lines,
                closed: Arc::clone(&closed),
                warned: AtomicBool::new(false),
            },
            ControlInbox { inbox, closed },
        )
    }

    fn send(&self, line: &str) -> bool {
        if self.closed.load(Ordering::Acquire) {
            return false;
        }
        match self.lines.try_send(line.to_owned()) {
            Ok(()) => true,
            Err(std::sync::mpsc::TrySendError::Full(_)) => {
                if !self.warned.swap(true, Ordering::Relaxed) {
                    tracing::warn!(
                        "Playtest process is not draining control pipe (possibly suspended); \
                         dropping incoming control messages"
                    );
                }
                true
            }
            Err(std::sync::mpsc::TrySendError::Disconnected(_)) => false,
        }
    }
}

#[cfg(all(test, unix))]
mod tests {
    use super::*;
    use std::process::Stdio;

    fn router() -> LineRouter {
        super::super::output::Telemetry::default()
            .begin("test-token")
            .expect("a run's output")
            .router("Client")
    }

    fn exit_of(process: &mut PlayProcess) -> Option<Ending> {
        let deadline = asterune_platform::time::Instant::now()
            + asterune_platform::time::Duration::from_secs(10);
        while asterune_platform::time::Instant::now() < deadline {
            if let Some(status) = process.exited() {
                return Some(status);
            }
            asterune_platform::thread::sleep(asterune_platform::time::Duration::from_millis(5));
        }
        None
    }

    #[test]
    fn background_process_start_queues_input_lines() {
        let mut command = Command::new("sh");
        command
            .arg("-c")
            .arg("read line; [ \"$line\" = hello ] && exit 3; exit 1");
        let mut process = PlayProcess::local(command, "Client", "test", router()).unwrap();
        assert!(process.control("hello"));
        let status = exit_of(&mut process).expect("it read the line and left");
        assert_eq!(status.code(), Some(3));

        let missing = Command::new("/nonexistent/asterune-player");
        assert!(PlayProcess::local(missing, "Client", "test", router()).is_err());
        let unrunnable = Command::new("/");
        let mut process = PlayProcess::local(unrunnable, "Client", "test", router()).unwrap();
        let status = exit_of(&mut process).expect("a start that failed ends");
        assert!(!status.success());
        let mut slow = Command::new("sleep");
        slow.arg("30");
        let mut process = PlayProcess::local(slow, "Client", "test", router()).unwrap();
        let started = asterune_platform::time::Instant::now();
        process.stop().unwrap();
        assert!(started.elapsed() < asterune_platform::time::Duration::from_millis(100));
    }

    #[test]
    fn child_that_does_not_read_never_blocks_sender() {
        let mut child = Command::new("sleep")
            .arg("30")
            .stdin(Stdio::piped())
            .spawn()
            .expect("sleep");
        let pipe = ControlPipe::new(child.stdin.take().expect("its stdin"));
        let line = "x".repeat(1024);
        let started = asterune_platform::time::Instant::now();
        for _ in 0..(CONTROL_BACKLOG * 3) {
            assert!(pipe.send(&line));
        }
        assert!(
            started.elapsed() < asterune_platform::time::Duration::from_secs(5),
            "sending took {:?}",
            started.elapsed()
        );
        child.kill().expect("killed");
        child.wait().expect("reaped");
        let deadline = asterune_platform::time::Instant::now()
            + asterune_platform::time::Duration::from_secs(5);
        while pipe.send(&line) {
            assert!(
                asterune_platform::time::Instant::now() < deadline,
                "the closed pipe was noticed"
            );
            asterune_platform::thread::sleep(asterune_platform::time::Duration::from_millis(10));
        }
    }
}
