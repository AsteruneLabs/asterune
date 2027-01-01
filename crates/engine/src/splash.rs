#![cfg_attr(not(desktop), allow(dead_code))]

use asterune_platform::time::{Duration, Instant};
use std::io::Write;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Condvar, Mutex, MutexGuard, OnceLock, PoisonError};

use serde::{Deserialize, Serialize};

use crate::prompt;

const SHOWN: &str = "asterune-splash: shown";
pub const SIZE: (u32, u32) = (640, 416);

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SplashInfo {
    pub title: String,
    pub name: String,
    pub version: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub channel: Option<String>,
    pub status: String,
    pub footnote: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub look: Option<SplashLook>,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SplashLook {
    pub theme: String,
    pub accent: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub custom_theme: Option<serde_json::Value>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub dark: Option<bool>,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SplashStatus {
    pub status: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub fraction: Option<f32>,
}

pub struct Splash {
    held: Arc<Held>,
}

#[derive(Default)]
struct Held {
    stage: Mutex<Stage>,
    closed: Condvar,
    created: OnceLock<Instant>,
    shown_after: AtomicU64,
}

#[derive(Default)]
enum Stage {
    #[default]
    Waiting,
    Told(SplashStatus),
    Up {
        child: asterune_spawn::Child,
        stdin: Option<Box<dyn Write + Send>>,
    },
    Closed,
}

impl Held {
    fn stage(&self) -> MutexGuard<'_, Stage> {
        self.stage.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn since_created(&self) -> Duration {
        self.created.get_or_init(Instant::now).elapsed()
    }

    fn start_after(
        &self,
        delay: Duration,
        launch: impl FnOnce() -> Option<asterune_spawn::Child>,
    ) -> Option<Box<dyn std::io::Read + Send>> {
        let (mut stage, _) = self
            .closed
            .wait_timeout_while(self.stage(), delay, |stage| !matches!(stage, Stage::Closed))
            .unwrap_or_else(PoisonError::into_inner);
        if matches!(*stage, Stage::Closed) {
            return None;
        }
        let mut child = launch()?;
        let mut stdin = child.take_stdin();
        let stdout = child.take_stdout();
        if let Stage::Told(status) = &*stage {
            tell(&mut stdin, status);
        }
        *stage = Stage::Up { child, stdin };
        stdout
    }

    fn close(&self) -> Option<asterune_spawn::Child> {
        let before = std::mem::replace(&mut *self.stage(), Stage::Closed);
        self.closed.notify_all();
        match before {
            Stage::Up { child, .. } => Some(child),
            _ => None,
        }
    }
}

fn tell(stdin: &mut Option<Box<dyn Write + Send>>, status: &SplashStatus) {
    let Some(pipe) = stdin.as_mut() else {
        return;
    };
    let Ok(mut line) = serde_json::to_vec(status) else {
        return;
    };
    line.push(b'\n');
    if pipe.write_all(&line).and_then(|()| pipe.flush()).is_err() {
        *stdin = None;
    }
}

impl Splash {
    pub fn start(info: &SplashInfo, delay: Duration) -> Option<Self> {
        if !prompt::has_desktop() {
            return None;
        }
        let json = serde_json::to_string(info).ok()?;
        let program = std::env::current_exe().ok()?;
        let held = Arc::new(Held::default());
        held.since_created();
        let starting = Arc::clone(&held);
        asterune_platform::thread::Builder::new()
            .name("splash".to_owned())
            .spawn(move || {
                use std::io::BufRead;
                let launch = || {
                    let mut command = std::process::Command::new(program);
                    command.env(asterune_env::SPLASH.name(), json);
                    let piped = asterune_spawn::Piped {
                        stdin: true,
                        stdout: true,
                        stderr: false,
                    };
                    asterune_spawn::Child::start(&mut command, piped).ok()
                };
                let Some(stdout) = starting.start_after(delay, launch) else {
                    return;
                };
                for line in std::io::BufReader::new(stdout)
                    .lines()
                    .map_while(Result::ok)
                {
                    if line.trim() == SHOWN {
                        let after = starting.since_created().as_millis().max(1) as u64;
                        starting.shown_after.store(after, Ordering::Relaxed);
                    }
                }
            })
            .ok()?;
        Some(Self { held })
    }

    pub fn update(&mut self, status: &SplashStatus) {
        match &mut *self.held.stage() {
            Stage::Up { stdin, .. } => tell(stdin, status),
            Stage::Closed => {}
            waiting => *waiting = Stage::Told(status.clone()),
        }
    }

    pub fn shown_for(&self) -> Option<Duration> {
        match self.held.shown_after.load(Ordering::Relaxed) {
            0 => None,
            after => Some(
                self.held
                    .since_created()
                    .saturating_sub(Duration::from_millis(after)),
            ),
        }
    }

    pub fn close(self) {
        let shown = self.shown_for().is_some();
        if let Some(child) = self.held.close() {
            reap(child, shown);
        }
    }
}

impl Drop for Splash {
    fn drop(&mut self) {
        if let Some(mut child) = self.held.close() {
            let _ = child.kill();
            let _ = child.wait();
        }
    }
}

fn reap(mut child: asterune_spawn::Child, fading: bool) {
    asterune_platform::thread::later(move || {
        let fade = if fading { 2 } else { 0 };
        let deadline = Instant::now() + Duration::from_secs(fade);
        while Instant::now() < deadline {
            if let Ok(Some(_)) = child.try_wait() {
                return;
            }
            asterune_platform::thread::sleep(Duration::from_millis(20));
        }
        let _ = child.kill();
        let _ = child.wait();
    });
}

#[derive(Default)]
struct Heard {
    status: Option<SplashStatus>,
    closed: bool,
}

pub(crate) fn run_if_requested() -> bool {
    let Some(json) = asterune_env::SPLASH.os() else {
        return false;
    };
    // Safety: the start of `main`, before any thread exists.
    unsafe {
        std::env::remove_var(asterune_env::SPLASH.name());
    }
    #[cfg_attr(not(desktop), allow(unused_mut))]
    let Ok(mut info) = serde_json::from_str::<SplashInfo>(&json.to_string_lossy()) else {
        std::process::exit(2);
    };
    #[cfg(desktop)]
    if let Some(look) = info.look.as_mut()
        && look.theme == "system"
        && look.dark.is_none()
    {
        look.dark = crate::app::window_chrome::read_system_dark();
    }
    let heard = Arc::new(Mutex::new(Heard::default()));
    let listening = Arc::clone(&heard);
    asterune_platform::thread::later(move || {
        use std::io::BufRead;
        for line in std::io::stdin().lock().lines().map_while(Result::ok) {
            if let Ok(status) = serde_json::from_str::<SplashStatus>(&line)
                && let Ok(mut heard) = listening.lock()
            {
                heard.status = Some(status);
            }
        }
        if let Ok(mut heard) = listening.lock() {
            heard.closed = true;
        }
    });
    #[cfg(desktop)]
    if let Err(error) = window::run(info, heard) {
        eprintln!("Cannot show splash screen: {error:#}");
    }
    #[cfg(not(desktop))]
    let _ = (info, heard);
    true
}

#[cfg(all(desktop, not(feature = "astra")))]
mod window {
    pub(super) fn run(
        _info: super::SplashInfo,
        _heard: std::sync::Arc<std::sync::Mutex<super::Heard>>,
    ) -> anyhow::Result<()> {
        Ok(())
    }
}

#[cfg(all(desktop, feature = "astra"))]
mod window {
    use std::cell::Cell;
    use std::rc::Rc;

    use serde_json::{Value, json};

    use super::*;

    pub(super) struct SplashBridge {
        pub(super) info: SplashInfo,
        pub(super) heard: Arc<Mutex<Heard>>,
        pub(super) shown: Cell<bool>,
    }

    impl asterune_game_core::HostBridge for SplashBridge {
        fn invoke(
            &self,
            method: &str,
            payload: &Value,
        ) -> Result<Value, asterune_game_core::HostFailure> {
            Ok(self.answer(method, payload)?)
        }
    }

    impl SplashBridge {
        fn answer(&self, method: &str, _payload: &Value) -> Result<Value, String> {
            match method {
                "splash.info" => {
                    if !self.shown.replace(true) {
                        println!("{SHOWN}");
                    }
                    serde_json::to_value(&self.info).map_err(|error| error.to_string())
                }
                "splash.poll" => {
                    let heard = self.heard.lock().map_err(|error| error.to_string())?;
                    Ok(json!({
                        "status": heard.status.as_ref().map(|status| &status.status),
                        "fraction": heard.status.as_ref().and_then(|status| status.fraction),
                        "closed": heard.closed,
                    }))
                }
                "shell.closeRequested" => Ok(json!({ "handled": false })),
                _ => Err(format!("{method} is not part of a splash screen")),
            }
        }
    }

    pub(super) fn config(title: String) -> crate::shell::ShellConfig {
        crate::shell::ShellConfig {
            title,
            size: SIZE,
            packages: &[&asterune_core_scripts::UI, &asterune_core_scripts::SHELL],
            entry: "SplashScreen",
        }
    }

    pub(super) fn run(info: SplashInfo, heard: Arc<Mutex<Heard>>) -> anyhow::Result<()> {
        let title = info.title.clone();
        let bridge = Rc::new(SplashBridge {
            info,
            heard,
            shown: Cell::new(false),
        });
        crate::shell::run_splash(config(title), bridge)
    }

    #[cfg(test)]
    mod tests {
        use super::*;

        fn sample() -> SplashInfo {
            SplashInfo {
                title: "Asterune Studio".into(),
                name: "Asterune Studio".into(),
                version: "26.1.0-beta.1".into(),
                channel: Some("Pre-release 1".into()),
                status: "Starting…".into(),
                footnote: "Free and open source".into(),
                look: None,
            }
        }

        fn probe(
            heard: &Arc<Mutex<Heard>>,
            capture: bool,
        ) -> (Rc<SplashBridge>, crate::shell::ShellProbe) {
            probe_with(sample(), heard, capture)
        }

        fn probe_with(
            info: SplashInfo,
            heard: &Arc<Mutex<Heard>>,
            capture: bool,
        ) -> (Rc<SplashBridge>, crate::shell::ShellProbe) {
            let bridge = Rc::new(SplashBridge {
                info,
                heard: Arc::clone(heard),
                shown: Cell::new(false),
            });
            let probe = crate::shell::probe(
                &config("splash".into()),
                Rc::clone(&bridge) as Rc<dyn asterune_game_core::HostBridge>,
                SIZE,
                4,
                capture,
            )
            .expect("mount the splash");
            (bridge, probe)
        }

        fn x_of(probe: &crate::shell::ShellProbe, name: &str) -> f32 {
            probe
                .rect(name)
                .unwrap_or_else(|| panic!("{name} is drawn"))[0]
        }

        #[test]
        fn splash_shows_heard_status_and_closes() {
            let heard = Arc::new(Mutex::new(Heard::default()));
            let (bridge, mut probe) = probe(&heard, false);
            assert!(probe.logs.is_empty(), "logged: {:?}", probe.logs);
            assert!(bridge.shown.get(), "it asked what to show");
            for name in ["SplashSky", "SplashTitle", "SplashStatus", "SplashComet"] {
                assert!(probe.holds(name), "{name} is drawn");
            }
            assert_eq!(
                probe.text_under("SplashName"),
                vec!["Asterune Studio".to_owned()],
                "just the name: the version is not on the splash"
            );
            assert_eq!(
                probe.text_under("SplashChannel"),
                vec!["Pre-release 1".to_owned()]
            );
            assert!(!probe.holds("SplashPercent"), "nothing measured yet");

            let start = x_of(&probe, "SplashComet");
            assert!(
                probe.step_until(2.0, |probe| (x_of(probe, "SplashComet") - start).abs()
                    > 20.0),
                "the comet moves while nothing is measured"
            );

            heard.lock().unwrap().status = Some(SplashStatus {
                status: "Loading Lobby".into(),
                fraction: Some(0.4),
            });
            let panel = probe.rect("SplashPanel").expect("the panel is drawn");
            let filled = |probe: &crate::shell::ShellProbe| {
                probe
                    .rect("SplashFill")
                    .map_or(0.0, |fill| fill[2] / panel[2])
            };
            assert!(
                probe.step_until(3.0, |probe| (filled(probe) - 0.4).abs() < 0.01),
                "the line fills to 40% of the panel, at {}",
                filled(&probe)
            );
            assert!(!probe.holds("SplashComet"));
            let mut footer = probe.text_under("SplashFooter");
            footer.sort();
            assert_eq!(footer, vec!["40%", "Loading Lobby"]);

            heard.lock().unwrap().closed = true;
            assert!(
                probe.step_until(2.0, |probe| probe.window_closed()),
                "it closes its window"
            );
        }

        fn looking(theme: &str, dark: Option<bool>) -> SplashInfo {
            SplashInfo {
                look: Some(SplashLook {
                    theme: theme.into(),
                    accent: "teal".into(),
                    custom_theme: None,
                    dark,
                }),
                ..sample()
            }
        }

        fn ground_lightness(info: SplashInfo) -> Option<f32> {
            let heard = Arc::new(Mutex::new(Heard::default()));
            let (_bridge, mut probe) = probe_with(info, &heard, true);
            probe.capture();
            let rgba = probe.rgba.take()?;
            let at = ((200 * SIZE.0 + 3) * 4) as usize;
            Some(
                rgba[at..at + 3]
                    .iter()
                    .map(|&c| c as f32 / 255.0)
                    .sum::<f32>()
                    / 3.0,
            )
        }

        #[test]
        fn splash_uses_theme() {
            let _process = crate::GpuLease::acquire();
            let Some(default) = ground_lightness(sample()) else {
                return;
            };
            assert!(default < 0.2, "no look: the dark default, at {default}");
            let paper = ground_lightness(looking("paper", None)).unwrap();
            assert!(paper > 0.8, "paper is light, at {paper}");
            let light_desktop = ground_lightness(looking("system", Some(false))).unwrap();
            assert!(
                light_desktop > 0.8,
                "system on a light desktop, at {light_desktop}"
            );
            let dark_desktop = ground_lightness(looking("system", Some(true))).unwrap();
            assert!(
                dark_desktop < 0.2,
                "system on a dark desktop, at {dark_desktop}"
            );
        }

        #[test]
        #[ignore]
        fn splash_capture() {
            let Some(dir) = asterune_env::CAPTURE.os() else {
                eprintln!("set ASTERUNE_CAPTURE=<dir> to write the splash captures");
                return;
            };
            let dir = std::path::PathBuf::from(dir);
            asterune_platform::fs::create_dir_all(&dir).unwrap();
            let _process = crate::GpuLease::acquire();
            for (file, status, info) in [
                (
                    "splash.png",
                    Some(("Opening Flex Lab…", Some(0.62))),
                    sample(),
                ),
                ("splash-starting.png", None, sample()),
                (
                    "splash-paper-teal.png",
                    Some(("Opening Flex Lab…", Some(0.62))),
                    looking("paper", None),
                ),
            ] {
                let heard = Arc::new(Mutex::new(Heard::default()));
                heard.lock().unwrap().status = status.map(|(status, fraction)| SplashStatus {
                    status: status.into(),
                    fraction,
                });
                let (_bridge, mut probe) = probe_with(info, &heard, true);
                let until = Instant::now() + Duration::from_millis(850);
                while Instant::now() < until {
                    probe.step(1);
                    asterune_platform::thread::sleep(Duration::from_millis(8));
                }
                probe.capture();
                if let Some(rgba) = probe.rgba.take() {
                    let path = dir.join(file);
                    image::RgbaImage::from_raw(SIZE.0, SIZE.1, rgba)
                        .unwrap()
                        .save(&path)
                        .unwrap();
                    eprintln!("wrote {}", path.display());
                }
                assert!(probe.logs.is_empty(), "logged: {:?}", probe.logs);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn splash_lines_travel_as_json() {
        let status = SplashStatus {
            status: "Opening Lobby…".into(),
            fraction: None,
        };
        let line = serde_json::to_string(&status).unwrap();
        assert_eq!(line, r#"{"status":"Opening Lobby…"}"#);
        assert_eq!(serde_json::from_str::<SplashStatus>(&line).unwrap(), status);
    }
}

#[cfg(test)]
mod delay_tests {
    use super::*;

    #[test]
    fn splash_closed_within_delay_never_starts() {
        let held = Arc::new(Held::default());
        let waiting = Arc::clone(&held);
        let started = Instant::now();
        let thread = asterune_platform::thread::spawn(move || {
            let mut launched = false;
            let stdout = waiting.start_after(Duration::from_secs(30), || {
                launched = true;
                None
            });
            launched || stdout.is_some()
        });
        assert!(held.close().is_none(), "there was no process to stop");
        assert!(!thread.join().unwrap());
        assert!(
            started.elapsed() < Duration::from_secs(10),
            "closing ends the wait"
        );
    }

    #[cfg(unix)]
    #[test]
    fn delayed_splash_displays_latest_status() {
        use std::io::Read;
        let mut splash = Splash {
            held: Arc::new(Held::default()),
        };
        for (status, fraction) in [("Starting", None), ("Opening Lobby", Some(0.5))] {
            splash.update(&SplashStatus {
                status: status.into(),
                fraction,
            });
        }
        let mut stdout = splash
            .held
            .start_after(Duration::ZERO, || {
                asterune_spawn::Child::start(
                    std::process::Command::new("head").args(["-n", "1"]),
                    asterune_spawn::Piped {
                        stdin: true,
                        stdout: true,
                        stderr: false,
                    },
                )
                .ok()
            })
            .expect("the splash started");
        let mut heard = String::new();
        stdout.read_to_string(&mut heard).unwrap();
        assert_eq!(heard.trim(), r#"{"status":"Opening Lobby","fraction":0.5}"#);
    }
}
