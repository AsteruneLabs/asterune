use asterune_platform::time::Duration;
use std::io::{BufRead, BufReader, Read};
use std::process::{Command, ExitStatus, Stdio};
use std::sync::atomic::Ordering;
use std::sync::mpsc;

use super::{BuildError, BuildOptions};

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum CargoStatus {
    #[default]
    Terminal,
    Events,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BuildEvent<'a> {
    Diagnostic(&'a super::Diagnostic),
    Status(&'a str),
    Progress {
        done: usize,
        total: usize,
        fresh: usize,
        current: &'a str,
    },
}

pub(super) enum Said<'a> {
    Json(&'a str),
    Event(BuildEvent<'a>),
}

enum Line {
    Json(String),
    Status(String),
}

const CANCEL_POLL: Duration = Duration::from_millis(100);

pub(super) fn drive(
    mut command: Command,
    what: &str,
    options: &BuildOptions,
    mut said: impl FnMut(Said<'_>),
) -> Result<ExitStatus, BuildError> {
    let cancel = options.cancel.as_deref();
    command.stdout(Stdio::piped());
    if options.background {
        below_interface(&mut command);
    }
    if options.status == CargoStatus::Events {
        command
            .stderr(Stdio::piped())
            .env("CARGO_TERM_PROGRESS_WHEN", "always")
            .env("CARGO_TERM_PROGRESS_WIDTH", "200")
            .env("CARGO_TERM_COLOR", "never");
    }
    #[cfg(unix)]
    if cancel.is_some() {
        std::os::unix::process::CommandExt::process_group(&mut command, 0);
    }
    let mut child = asterune_spawn::Child::start_with(
        &mut command,
        asterune_spawn::Piped {
            stdin: false,
            stdout: true,
            stderr: options.status == CargoStatus::Events,
        },
        asterune_spawn::Options {
            own_group: cancel.is_some(),
            nice: if options.background {
                BACKGROUND_NICE
            } else {
                0
            },
        },
    )
    .map_err(|error| {
        BuildError::Cargo(format!(
            "cannot start {what}: {error} (install Rust with rustup)"
        ))
    })?;
    #[cfg(windows)]
    let job = cancel.and_then(|_| {
        let asterune_spawn::Child::Own(own) = &child;
        Job::holding(own)
    });
    let (sender, lines) = mpsc::channel();
    let stdout = child.take_stdout().expect("piped");
    let json = sender.clone();
    let unread =
        |error: std::io::Error| BuildError::Cargo(format!("cannot read {what}'s output: {error}"));
    asterune_platform::thread::Builder::new()
        .spawn(move || {
            for line in BufReader::new(stdout).lines() {
                let Ok(line) = line else { break };
                if json.send(Line::Json(line)).is_err() {
                    break;
                }
            }
        })
        .map_err(unread)?;
    if let Some(stderr) = child.take_stderr() {
        let status = sender.clone();
        asterune_platform::thread::Builder::new()
            .spawn(move || read_status(stderr, &status))
            .map_err(unread)?;
    }
    drop(sender);
    let mut fresh = Fresh::default();
    loop {
        match lines.recv_timeout(CANCEL_POLL) {
            Ok(Line::Json(line)) => said(Said::Json(&line)),
            Ok(Line::Status(line)) => said(Said::Event(fresh.event(parse_status(&line)))),
            Err(mpsc::RecvTimeoutError::Timeout) => {}
            Err(mpsc::RecvTimeoutError::Disconnected) => break,
        }
        if cancel.is_some_and(|cancel| cancel.load(Ordering::Relaxed)) {
            #[cfg(windows)]
            if let Some(job) = &job {
                job.stop();
            }
            stop(&mut child);
            return Err(BuildError::Cancelled);
        }
    }
    child
        .wait()
        .map_err(|error| BuildError::Cargo(format!("{what} did not finish: {error}")))
}

pub fn below_interface(command: &mut Command) {
    #[cfg(not(any(unix, windows)))]
    let _ = command;
    #[cfg(unix)]
    {
        use std::os::unix::process::CommandExt;
        // SAFETY: setpriority(2) is async-signal-safe and touches only the
        // child being started.
        unsafe {
            command.pre_exec(|| {
                let current = libc::getpriority(libc::PRIO_PROCESS, 0);
                libc::setpriority(libc::PRIO_PROCESS, 0, (current + BACKGROUND_NICE).min(19));
                Ok(())
            });
        }
    }
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        const BELOW_NORMAL_PRIORITY_CLASS: u32 = 0x0000_4000;
        command.creation_flags(BELOW_NORMAL_PRIORITY_CLASS);
    }
}

fn read_status(stderr: impl Read, lines: &mpsc::Sender<Line>) {
    let mut reader = BufReader::new(stderr);
    let mut line = Vec::new();
    let mut byte = [0u8; 4096];
    loop {
        let read = match reader.read(&mut byte) {
            Ok(0) | Err(_) => break,
            Ok(read) => read,
        };
        for &b in &byte[..read] {
            if b == b'\n' || b == b'\r' {
                let text = String::from_utf8_lossy(&line);
                let text = text.trim();
                if !text.is_empty() && lines.send(Line::Status(text.to_owned())).is_err() {
                    return;
                }
                line.clear();
            } else {
                line.push(b);
            }
        }
    }
    let text = String::from_utf8_lossy(&line);
    if !text.trim().is_empty() {
        let _ = lines.send(Line::Status(text.trim().to_owned()));
    }
}

#[derive(Default)]
struct Fresh {
    first: Option<usize>,
}

impl Fresh {
    fn event<'a>(&mut self, event: BuildEvent<'a>) -> BuildEvent<'a> {
        match event {
            BuildEvent::Progress {
                done,
                total,
                current,
                ..
            } => BuildEvent::Progress {
                done,
                total,
                fresh: (*self.first.get_or_insert(done)).min(done),
                current,
            },
            event => event,
        }
    }
}

fn parse_status(line: &str) -> BuildEvent<'_> {
    let progress = line
        .strip_prefix("Building [")
        .and_then(|rest| rest.split_once("] "))
        .and_then(|(_, counts)| {
            let (counts, current) = counts.split_once(':').unwrap_or((counts, ""));
            let (done, total) = counts.trim().split_once('/')?;
            Some(BuildEvent::Progress {
                done: done.parse().ok()?,
                total: total.parse().ok()?,
                fresh: 0,
                current: current.trim(),
            })
        });
    progress.unwrap_or(BuildEvent::Status(line))
}

const BACKGROUND_NICE: i32 = 10;

fn stop(child: &mut asterune_spawn::Child) {
    #[cfg(unix)]
    {
        if let Ok(group) = i32::try_from(child.id()) {
            // SAFETY: kill(2) on our own child's process group; no memory is
            // shared.
            unsafe {
                libc::kill(-group, libc::SIGTERM);
            }
        }
    }
    let _ = child.kill();
    let _ = child.wait();
}

#[cfg(windows)]
struct Job(windows_sys::Win32::Foundation::HANDLE);

#[cfg(windows)]
impl Job {
    fn holding(child: &std::process::Child) -> Option<Self> {
        use std::os::windows::io::AsRawHandle;
        use windows_sys::Win32::System::JobObjects::{AssignProcessToJobObject, CreateJobObjectW};
        // SAFETY: a new unnamed job, and our own child's handle, alive for
        // the call.
        unsafe {
            let job = CreateJobObjectW(std::ptr::null(), std::ptr::null());
            if job.is_null() {
                return None;
            }
            let job = Self(job);
            (AssignProcessToJobObject(job.0, child.as_raw_handle()) != 0).then_some(job)
        }
    }

    fn stop(&self) {
        // SAFETY: the job is ours and open until dropped.
        unsafe {
            windows_sys::Win32::System::JobObjects::TerminateJobObject(self.0, 1);
        }
    }
}

#[cfg(windows)]
impl Drop for Job {
    fn drop(&mut self) {
        // SAFETY: closed once, here.
        unsafe {
            windows_sys::Win32::Foundation::CloseHandle(self.0);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::AtomicBool;

    #[test]
    fn cargo_status_lines_and_bar_become_events() {
        assert_eq!(
            parse_status("Building [========>      ] 45/120: naga, wgpu-core"),
            BuildEvent::Progress {
                done: 45,
                total: 120,
                fresh: 0,
                current: "naga, wgpu-core"
            }
        );
        assert_eq!(
            parse_status("Building [>     ] 0/3"),
            BuildEvent::Progress {
                done: 0,
                total: 3,
                fresh: 0,
                current: ""
            }
        );
        assert_eq!(
            parse_status("Compiling itoa v1.0.19"),
            BuildEvent::Status("Compiling itoa v1.0.19")
        );
        assert_eq!(
            parse_status("Building the docs"),
            BuildEvent::Status("Building the docs"),
            "not a bar"
        );
    }

    #[cfg(unix)]
    #[test]
    fn build_captures_stdout_and_stderr() {
        let mut command = Command::new("sh");
        command.arg("-c").arg(
            "printf '    Building [>   ] 1/3\\r   Compiling a v1\\n    Building [=> ] 3/3: b\\r' >&2; \
             echo '{\"reason\":\"build-finished\"}'",
        );
        let mut json = Vec::new();
        let mut events = Vec::new();
        let options = BuildOptions {
            status: CargoStatus::Events,
            ..BuildOptions::default()
        };
        let status = drive(command, "sh", &options, |said| match said {
            Said::Json(line) => json.push(line.to_owned()),
            Said::Event(BuildEvent::Status(line)) => events.push(line.to_owned()),
            Said::Event(BuildEvent::Progress {
                done,
                total,
                fresh,
                current,
            }) => events.push(format!("{done}/{total} ({fresh} fresh) {current}")),
            Said::Event(BuildEvent::Diagnostic(_)) => {}
        })
        .unwrap();
        assert!(status.success());
        assert_eq!(json, [r#"{"reason":"build-finished"}"#]);
        assert_eq!(
            events,
            ["1/3 (1 fresh) ", "Compiling a v1", "3/3 (1 fresh) b"]
        );
    }

    #[test]
    fn cancelled_build_stops_processes() {
        let cancel = std::sync::Arc::new(AtomicBool::new(false));
        let flag = std::sync::Arc::clone(&cancel);
        asterune_platform::thread::spawn(move || {
            asterune_platform::thread::sleep(Duration::from_millis(150));
            flag.store(true, Ordering::Relaxed);
        });
        let dir = asterune_platform::fs::temp_dir().join(format!(
            "asterune-build-cancel-{}",
            asterune_platform::process_id()
        ));
        asterune_platform::fs::create_dir_all(&dir).unwrap();
        let late = dir.join("late.txt");
        let _ = asterune_platform::fs::remove_file(&late);
        let mut command;
        #[cfg(windows)]
        {
            use std::os::windows::process::CommandExt;
            command = Command::new("cmd");
            command.raw_arg(r#"/c cmd /c "ping -n 2 127.0.0.1 >nul & echo late> late.txt""#);
        }
        #[cfg(not(windows))]
        {
            command = Command::new("sh");
            command
                .arg("-c")
                .arg("(sleep 1; echo late > late.txt) & wait");
        }
        command.current_dir(&dir).stdin(Stdio::null());
        let started = asterune_platform::time::Instant::now();
        let options = BuildOptions {
            cancel: Some(cancel),
            ..BuildOptions::default()
        };
        let answer = drive(command, "a shell", &options, |_| {});
        assert!(matches!(answer, Err(BuildError::Cancelled)), "{answer:?}");
        assert!(
            started.elapsed() < Duration::from_secs(5),
            "{:?}",
            started.elapsed()
        );
        asterune_platform::thread::sleep(Duration::from_secs(2));
        assert!(!late.exists(), "what the build started ran on");
        let _ = asterune_platform::fs::remove_dir_all(&dir);
    }

    #[cfg(unix)]
    #[test]
    fn background_build_runs_at_lower_priority() {
        let mut command = Command::new("sh");
        command.arg("-c").arg("sh -c 'ps -o nice= -p $$; :'");
        let options = BuildOptions {
            background: true,
            ..BuildOptions::default()
        };
        // SAFETY: getpriority(2) reads this process's own niceness.
        let ours = unsafe { libc::getpriority(libc::PRIO_PROCESS, 0) };
        let mut said = Vec::new();
        drive(command, "sh", &options, |line| {
            if let Said::Json(line) = line {
                said.push(line.trim().to_owned());
            }
        })
        .unwrap();
        assert_eq!(said, [(ours + 10).min(19).to_string()]);
    }

    #[test]
    fn carriage_returns_end_lines_as_newlines_do() {
        let (sender, lines) = mpsc::channel();
        read_status(
            &b"   Compiling a v1\n    Building [>  ] 0/2: a   \r    Building [=> ] 1/2: b\r\n"[..],
            &sender,
        );
        drop(sender);
        let read: Vec<String> = lines
            .iter()
            .map(|line| match line {
                Line::Status(text) | Line::Json(text) => text,
            })
            .collect();
        assert_eq!(
            read,
            [
                "Compiling a v1",
                "Building [>  ] 0/2: a",
                "Building [=> ] 1/2: b"
            ]
        );
    }
}
