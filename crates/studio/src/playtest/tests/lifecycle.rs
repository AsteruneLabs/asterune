use std::io::Write;
use std::net::{SocketAddr, TcpListener, TcpStream};
use std::path::PathBuf;
use std::process::Command;
use std::time::{Duration, Instant};

use super::super::content::{Content, Snapshot};
use super::super::output::Telemetry;
use super::super::run::Run;
use super::super::*;

const FIXTURE_MODE: &str = "PLAYTEST_PROCESS_FIXTURE";

#[test]
#[ignore = "subprocess fixture for playtest lifecycle tests"]
fn process_fixture() {
    let Ok(mode) = std::env::var(FIXTURE_MODE) else {
        return;
    };
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    println!(
        "PLAYTEST_READY {} {}",
        asterune_platform::process_id(),
        listener.local_addr().unwrap()
    );
    std::io::stdout().flush().unwrap();
    if mode == "hold" {
        // Ignore stdin closing: dropping a raw Child must not look like cleanup.
        std::thread::sleep(Duration::from_secs(30));
    }
    if mode == "echo" {
        use std::io::BufRead;
        for line in std::io::stdin().lock().lines().map_while(Result::ok) {
            println!("STDIN {} {line}", asterune_platform::process_id());
            std::io::stdout().flush().unwrap();
        }
    }
    println!("FINAL_STDOUT");
    eprintln!("FINAL_STDERR");
    drop(listener);
}

fn fixture_command(mode: &str) -> Command {
    let module = module_path!().split_once("::").unwrap().1;
    let mut command = Command::new(std::env::current_exe().unwrap());
    command.args([
        "--exact",
        &format!("{module}::process_fixture"),
        "--ignored",
        "--nocapture",
    ]);
    command.env(FIXTURE_MODE, mode);
    command
}

struct Fixture {
    pid: u32,
    address: SocketAddr,
    snapshot: PathBuf,
}

impl Fixture {
    fn assert_released(&self) {
        assert!(
            !self.snapshot.exists(),
            "temporary snapshot survived: {}",
            self.snapshot.display()
        );
        self.assert_process_released();
    }

    fn assert_process_released(&self) {
        let deadline = Instant::now() + Duration::from_secs(5);
        let released = || {
            let listening =
                TcpStream::connect_timeout(&self.address, Duration::from_millis(100)).is_ok();
            #[cfg(target_os = "linux")]
            let listening =
                listening || std::path::Path::new(&format!("/proc/{}", self.pid)).exists();
            !listening
        };
        while !released() && Instant::now() < deadline {
            std::thread::sleep(Duration::from_millis(10));
        }
        assert!(
            TcpStream::connect_timeout(&self.address, Duration::from_millis(100)).is_err(),
            "child {} still holds its listener",
            self.pid
        );
        #[cfg(target_os = "linux")]
        assert!(
            !std::path::Path::new(&format!("/proc/{}", self.pid)).exists(),
            "child {} was not reaped",
            self.pid
        );
    }
}

fn start_fixture(run: &mut Run, telemetry: &Telemetry, mode: &str) -> anyhow::Result<Fixture> {
    start_labelled(run, telemetry, mode, "Fixture")
}

fn start_labelled(
    run: &mut Run,
    telemetry: &Telemetry,
    mode: &str,
    label: &str,
) -> anyhow::Result<Fixture> {
    if run.snapshot.is_none() {
        run.snapshot = Some(std::sync::Arc::new(Snapshot::write(&Content::Place(
            b"owned snapshot".to_vec(),
        ))?));
    }
    let path = run.snapshot.as_ref().unwrap().path().to_owned();
    run.spawn(fixture_command(mode), label, "fixture should launch")?;
    let deadline = Instant::now() + Duration::from_secs(10);
    loop {
        for line in telemetry.drain_output() {
            if let Some((_, ready)) = line.text.split_once("PLAYTEST_READY ") {
                let mut fields = ready.split_whitespace();
                return Ok(Fixture {
                    pid: fields.next().unwrap().parse().unwrap(),
                    address: fields.next().unwrap().parse().unwrap(),
                    snapshot: path,
                });
            }
        }
        anyhow::ensure!(
            Instant::now() < deadline,
            "fixture did not announce its listener"
        );
        std::thread::sleep(Duration::from_millis(5));
    }
}

#[test]
fn failed_launch_rolls_back_started_processes_and_snapshot() {
    let mut supervisor = PlaySupervisor::default();
    let telemetry = supervisor.telemetry.clone();
    let mut fixture = None;
    let error = supervisor
        .launch("failed-start", |run, _| {
            fixture = Some(start_fixture(run, &telemetry, "hold")?);
            let missing = fixture
                .as_ref()
                .unwrap()
                .snapshot
                .with_extension("missing-executable");
            run.spawn(Command::new(missing), "Client 2", "second client failed")
        })
        .unwrap_err();
    assert!(error.to_string().contains("second client failed"));
    assert!(!supervisor.is_running());
    assert!(supervisor.snapshot_path().is_none());
    fixture.unwrap().assert_released();
}

#[test]
fn dropping_supervisor_releases_run() {
    let mut supervisor = PlaySupervisor::default();
    let telemetry = supervisor.telemetry.clone();
    let fixture = supervisor
        .launch("drop", |run, _| start_fixture(run, &telemetry, "hold"))
        .unwrap();
    assert!(supervisor.is_running());
    assert_eq!(supervisor.snapshot_path(), Some(&fixture.snapshot));
    drop(supervisor);
    fixture.assert_released();
}

#[cfg(target_os = "linux")]
#[test]
fn stop_failure_preserves_snapshot_and_stops_other_children() {
    let mut supervisor = PlaySupervisor::default();
    let telemetry = supervisor.telemetry.clone();
    let (held, exited) = supervisor
        .launch("stop-error", |run, _| {
            let held = start_fixture(run, &telemetry, "hold")?;
            let exited = start_fixture(run, &telemetry, "exit")?;
            Ok((held, exited))
        })
        .unwrap();

    let pid = libc::pid_t::try_from(exited.pid).unwrap();
    let mut status = 0;
    // SAFETY: pid is our direct child and status points to writable storage.
    assert_eq!(unsafe { libc::waitpid(pid, &mut status, 0) }, pid);
    assert!(supervisor.stop().is_err());
    held.assert_process_released();
    exited.assert_process_released();
    assert_eq!(supervisor.labels(), ["Fixture"]);
    assert_eq!(supervisor.snapshot_path(), Some(&held.snapshot));
    assert!(
        held.snapshot.exists(),
        "failed cleanup discarded its retry state"
    );

    drop(supervisor);
    held.assert_released();
}

#[test]
fn unwinding_launch_releases_pending_run() {
    let mut supervisor = PlaySupervisor::default();
    let telemetry = supervisor.telemetry.clone();
    let mut fixture = None;
    let panic = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        let _: anyhow::Result<()> = supervisor.launch("unwind", |run, _| {
            fixture = Some(start_fixture(run, &telemetry, "hold")?);
            panic!("launch fixture panic");
        });
    }));
    assert!(panic.is_err());
    assert!(!supervisor.is_running());
    fixture.unwrap().assert_released();
}

#[test]
fn completion_keeps_output_until_next_run() {
    let mut supervisor = PlaySupervisor::default();
    let telemetry = supervisor.telemetry.clone();
    let mut path = None;
    supervisor
        .launch("finish", |run, _| {
            let snapshot = Snapshot::write(&Content::Place(vec![]))?;
            path = Some(snapshot.path().to_owned());
            run.snapshot = Some(std::sync::Arc::new(snapshot));
            run.status = Some(1);
            run.spawn(fixture_command("exit"), "Fixture", "fixture should launch")
        })
        .unwrap();
    let deadline = Instant::now() + Duration::from_secs(10);
    while supervisor.is_running() && Instant::now() < deadline {
        std::thread::sleep(Duration::from_millis(5));
    }
    assert!(!supervisor.is_running());
    assert!(!path.unwrap().exists());
    assert!(supervisor.snapshot_path().is_none());
    assert!(supervisor.server_metrics().is_none());
    let lines = supervisor.drain_output();
    assert!(
        lines.iter().any(|line| line.text == "FINAL_STDOUT"),
        "{lines:?}"
    );
    assert!(
        lines.iter().any(|line| line.text == "FINAL_STDERR"),
        "{lines:?}"
    );
    let fixture = supervisor
        .launch("restart", |run, _| start_fixture(run, &telemetry, "hold"))
        .unwrap();
    assert!(
        supervisor.take_ended().is_none(),
        "a previous run's exit escaped into its replacement"
    );
    assert!(supervisor.stop().unwrap());
    fixture.assert_released();
}

#[cfg(target_os = "linux")]
#[test]
fn process_selection_excludes_exited_client() {
    let mut supervisor = PlaySupervisor::default();
    let telemetry = supervisor.telemetry.clone();
    let token = format!("views{}", asterune_platform::process_id());
    let (first, second) = supervisor
        .launch(&token, |run, _| {
            let first = start_labelled(run, &telemetry, "hold", "Client 1")?;
            let second = start_labelled(run, &telemetry, "hold", "Client 2")?;
            run.embeds.push(super::super::embed::EmbedView::create(
                &token, "Client 1", 0,
            )?);
            run.embeds.push(super::super::embed::EmbedView::create(
                &token, "Client 2", 1,
            )?);
            Ok((first, second))
        })
        .unwrap();
    assert_eq!(supervisor.play_view().unwrap().1.process, first.pid);
    supervisor.show_view("Client 2");
    assert_eq!(supervisor.play_view().unwrap().1.process, second.pid);
    let pid = libc::pid_t::try_from(second.pid).unwrap();
    // SAFETY: a signal to our own child, still unreaped.
    assert_eq!(unsafe { libc::kill(pid, libc::SIGKILL) }, 0);
    let deadline = Instant::now() + Duration::from_secs(10);
    while supervisor.labels().len() > 1 {
        assert!(Instant::now() < deadline, "the exit was noticed");
        supervisor.is_running();
        std::thread::sleep(Duration::from_millis(5));
    }
    let views = supervisor.views_json();
    assert_eq!(views["views"].as_array().unwrap().len(), 1, "{views}");
    assert_eq!(views["views"][0]["label"], "Client 1");
    assert_eq!(views["shown"], "Client 1");
    assert_eq!(supervisor.play_view().unwrap().0, "Client 1");
    assert!(supervisor.stop().unwrap());
    first.assert_process_released();
}

#[test]
fn restarted_process_resumes_live_snapshots() {
    let mut supervisor = PlaySupervisor::default();
    let telemetry = supervisor.telemetry.clone();
    let first = supervisor
        .launch("kept", |run, _| {
            start_labelled(run, &telemetry, "echo", "Client")
        })
        .unwrap();
    let heard = |want: Option<u32>, not: Option<u32>| {
        let deadline = Instant::now() + Duration::from_secs(10);
        loop {
            for line in telemetry.drain_output() {
                let Some(rest) = line.text.strip_prefix("STDIN ") else {
                    continue;
                };
                let pid: u32 = rest.split(' ').next().unwrap().parse().unwrap();
                if want.is_none_or(|want| want == pid)
                    && not != Some(pid)
                    && line.text.contains("\"live\"")
                {
                    return line.text;
                }
            }
            assert!(Instant::now() < deadline, "asked for live snapshots");
            std::thread::sleep(Duration::from_millis(5));
        }
    };
    supervisor.send_inspect(
        Some("Client"),
        &asterune_game_core::inspect::Command::Live { rate: 4.0 },
    );
    assert!(heard(Some(first.pid), None).contains("\"rate\":4"));
    let run = supervisor.active.as_mut().unwrap();
    run.spawn(fixture_command("echo"), "Client", "fixture should launch")
        .unwrap();
    assert!(heard(None, Some(first.pid)).contains("\"rate\":4"));
    assert!(supervisor.stop().unwrap());
}
