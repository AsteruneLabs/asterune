#![cfg_attr(not(desktop), allow(dead_code))]

use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

const SHOWN: &str = "asterune-prompt: shown";
const CHOICE: &str = "asterune-prompt: choice=";
const PATIENCE: asterune_platform::time::Duration =
    asterune_platform::time::Duration::from_secs(20);

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum Tone {
    #[default]
    Info,
    Warning,
    Error,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", tag = "kind", content = "path")]
pub enum Action {
    Open(PathBuf),
    Copy(PathBuf),
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Button {
    pub id: String,
    pub label: String,
    pub kind: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub action: Option<Action>,
}

impl Button {
    pub fn answer(id: &str, label: impl Into<String>, kind: &str) -> Self {
        Self {
            id: id.to_owned(),
            label: label.into(),
            kind: kind.to_owned(),
            action: None,
        }
    }

    pub fn acting(id: &str, label: impl Into<String>, action: Action) -> Self {
        Self {
            id: id.to_owned(),
            label: label.into(),
            kind: "subtle".to_owned(),
            action: Some(action),
        }
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Prompt {
    pub title: String,
    pub heading: String,
    pub summary: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reason: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub note: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub detail: Option<String>,
    pub tone: Tone,
    pub buttons: Vec<Button>,
    pub dismiss: String,
}

pub fn has_desktop() -> bool {
    if cfg!(not(desktop)) {
        return false;
    }
    !(cfg!(all(unix, not(target_os = "macos")))
        && std::env::var_os("DISPLAY").is_none()
        && std::env::var_os("WAYLAND_DISPLAY").is_none())
}

pub fn ask(prompt: &Prompt) -> String {
    if !has_desktop() {
        eprintln!("{}: {}", prompt.heading, prompt.summary);
        return prompt.dismiss.clone();
    }
    if let Some(answer) = ask_in_window(prompt) {
        return answer;
    }
    native::tell(prompt);
    prompt.dismiss.clone()
}

#[cfg(desktop)]
fn ask_in_window(prompt: &Prompt) -> Option<String> {
    use std::io::BufRead;
    let json = serde_json::to_string(prompt).ok()?;
    let mut child = std::process::Command::new(std::env::current_exe().ok()?)
        .env(asterune_env::PROMPT.name(), json)
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::piped())
        .spawn()
        .ok()?;
    let stdout = child.stdout.take()?;
    let (lines, heard) = std::sync::mpsc::channel::<String>();
    asterune_platform::thread::spawn(move || {
        for line in std::io::BufReader::new(stdout)
            .lines()
            .map_while(Result::ok)
        {
            if lines.send(line).is_err() {
                return;
            }
        }
    });
    let deadline = asterune_platform::time::Instant::now() + PATIENCE;
    let mut shown = false;
    while !shown {
        let left = deadline.saturating_duration_since(asterune_platform::time::Instant::now());
        match heard.recv_timeout(left) {
            Ok(line) => shown = line.trim() == SHOWN,
            Err(_) => {
                let _ = child.kill();
                let _ = child.wait();
                return None;
            }
        }
    }
    let mut answer = None;
    while let Ok(line) = heard.recv() {
        if let Some(chosen) = line.trim().strip_prefix(CHOICE) {
            answer = Some(chosen.to_owned());
        }
    }
    let _ = child.wait();
    answer
}

#[cfg(not(desktop))]
fn ask_in_window(_prompt: &Prompt) -> Option<String> {
    None
}

pub(crate) fn run_if_requested() -> bool {
    let Some(json) = asterune_env::PROMPT.os() else {
        return false;
    };
    // Safety: the start of `main`, before any thread exists.
    unsafe {
        std::env::remove_var(asterune_env::PROMPT.name());
    }
    let Ok(prompt) = serde_json::from_str::<Prompt>(&json.to_string_lossy()) else {
        std::process::exit(2);
    };
    #[cfg(desktop)]
    if let Err(error) = window::run(prompt) {
        eprintln!("Cannot show dialog window: {error:#}");
        std::process::exit(1);
    }
    #[cfg(not(desktop))]
    let _ = prompt;
    true
}

fn perform(
    action: &Action,
    clipboard: &mut Option<asterune_platform::thread::JoinHandle<()>>,
) -> Option<String> {
    match action {
        Action::Open(path) => {
            open(path);
            None
        }
        Action::Copy(path) => {
            let text = asterune_platform::fs::read_to_string(path).unwrap_or_default();
            *clipboard = copy(text).or(clipboard.take());
            clipboard.is_some().then(|| "Copied".to_owned())
        }
    }
}

pub(crate) fn open(path: &Path) {
    let launcher = if cfg!(target_os = "macos") {
        "open"
    } else if cfg!(target_os = "windows") {
        "explorer"
    } else {
        "xdg-open"
    };
    if let Err(error) = std::process::Command::new(launcher)
        .arg(asterune_fs::path::native(path))
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .spawn()
    {
        eprintln!("Cannot open {}: {error}", path.display());
    }
}

#[cfg(desktop)]
fn copy(text: String) -> Option<asterune_platform::thread::JoinHandle<()>> {
    let (set, done) = std::sync::mpsc::channel();
    let serving = asterune_platform::thread::spawn(move || {
        let Ok(mut clipboard) = arboard::Clipboard::new() else {
            let _ = set.send(false);
            return;
        };
        #[cfg(all(unix, not(target_os = "macos")))]
        {
            use arboard::SetExtLinux;
            let _ = set.send(true);
            let deadline = asterune_platform::time::Instant::now()
                + asterune_platform::time::Duration::from_secs(600);
            let _ = clipboard.set().wait_until(deadline).text(text);
        }
        #[cfg(not(all(unix, not(target_os = "macos"))))]
        {
            let _ = set.send(clipboard.set_text(text).is_ok());
        }
    });
    match done.recv() {
        Ok(true) => Some(serving),
        _ => {
            eprintln!("Clipboard unavailable");
            None
        }
    }
}

#[cfg(not(desktop))]
fn copy(_text: String) -> Option<asterune_platform::thread::JoinHandle<()>> {
    None
}

#[cfg(all(desktop, not(feature = "astra")))]
mod window {
    pub(super) fn run(prompt: super::Prompt) -> anyhow::Result<()> {
        eprintln!("{}: {} {}", prompt.title, prompt.heading, prompt.summary);
        Ok(())
    }
}

#[cfg(all(desktop, feature = "astra"))]
mod window {
    use std::cell::{Cell, RefCell};
    use std::rc::Rc;

    use asterune_game_core::Payload;
    use serde_json::{Value, json};

    use super::*;

    struct PromptBridge {
        prompt: Prompt,
        shown: Cell<bool>,
        answer: RefCell<Option<String>>,
        clipboard: RefCell<Option<asterune_platform::thread::JoinHandle<()>>>,
    }

    impl asterune_game_core::HostBridge for PromptBridge {
        fn invoke(
            &self,
            method: &str,
            payload: &Value,
        ) -> Result<Value, asterune_game_core::HostFailure> {
            Ok(self.answer(method, payload)?)
        }
    }

    impl PromptBridge {
        fn answer(&self, method: &str, payload: &Value) -> Result<Value, String> {
            let id = || payload.text("id").unwrap_or_default().to_owned();
            match method {
                "prompt.info" => {
                    if !self.shown.replace(true) {
                        println!("{SHOWN}");
                    }
                    serde_json::to_value(&self.prompt).map_err(|error| error.to_string())
                }
                "prompt.act" => {
                    let id = id();
                    let action = self
                        .prompt
                        .buttons
                        .iter()
                        .find(|button| button.id == id)
                        .and_then(|button| button.action.clone())
                        .ok_or_else(|| format!("{id:?} does nothing in place"))?;
                    Ok(json!(perform(&action, &mut self.clipboard.borrow_mut())))
                }
                "prompt.choose" => {
                    *self.answer.borrow_mut() = Some(id());
                    Ok(Value::Null)
                }
                "shell.closeRequested" => Ok(json!({ "handled": false })),
                _ => Err(format!("{method} is not part of a prompt")),
            }
        }
    }

    fn config(title: String) -> crate::shell::ShellConfig {
        crate::shell::ShellConfig {
            title,
            size: (560, 320),
            packages: &[&asterune_core_scripts::UI, &asterune_core_scripts::SHELL],
            entry: "PromptDialog",
        }
    }

    pub(super) fn run(prompt: Prompt) -> anyhow::Result<()> {
        let title = prompt.title.clone();
        let dismiss = prompt.dismiss.clone();
        let bridge = Rc::new(PromptBridge {
            prompt,
            shown: Cell::new(false),
            answer: RefCell::new(None),
            clipboard: RefCell::new(None),
        });
        crate::shell::run_dialog(
            config(title),
            Rc::clone(&bridge) as Rc<dyn asterune_game_core::HostBridge>,
        )?;
        if bridge.shown.get() {
            let answer = bridge.answer.borrow().clone().unwrap_or(dismiss);
            println!("{CHOICE}{answer}");
        }
        if let Some(serving) = bridge.clipboard.borrow_mut().take() {
            let _ = serving.join();
        }
        Ok(())
    }

    #[cfg(test)]
    mod tests {
        use super::*;

        #[test]
        fn prompt_displays_and_accepts_input() {
            let report = asterune_testkit::scratch_path("prompt-test").with_extension("log");
            asterune_platform::fs::write(&report, "the report").unwrap();
            let bridge = Rc::new(PromptBridge {
                prompt: Prompt {
                    title: "Asterune Studio crashed".into(),
                    heading: "Asterune Studio crashed".into(),
                    summary: "Asterune Studio stopped unexpectedly.".into(),
                    reason: Some("index out of bounds".into()),
                    note: Some("Unsaved changes are kept.".into()),
                    detail: Some(report.display().to_string()),
                    tone: Tone::Error,
                    buttons: vec![
                        Button::acting("open", "Open log", Action::Open(report.clone())),
                        Button::answer("close", "Close", "secondary"),
                        Button::answer("restart", "Restart", "primary"),
                    ],
                    dismiss: "close".into(),
                },
                shown: Cell::new(false),
                answer: RefCell::new(None),
                clipboard: RefCell::new(None),
            });
            let mut probe = crate::shell::probe(
                &config("crash".into()),
                Rc::clone(&bridge) as Rc<dyn asterune_game_core::HostBridge>,
                (560, 320),
                30,
                false,
            )
            .expect("mount the prompt");
            assert!(probe.logs.is_empty(), "logged: {:?}", probe.logs);
            assert!(bridge.shown.get(), "the window asked what to show");
            for name in [
                "PromptHeading",
                "PromptReason",
                "PromptNote",
                "PromptDetail",
                "Prompt_open",
                "Prompt_close",
                "Prompt_restart",
            ] {
                assert!(probe.holds(name), "{name} is drawn");
            }
            assert!(probe.press("Prompt_restart", 4));
            assert_eq!(bridge.answer.borrow().as_deref(), Some("restart"));
            assert!(probe.window_closed(), "answering closes the window");
            let _ = asterune_platform::fs::remove_file(report);
        }

        #[test]
        #[ignore]
        fn prompt_capture() {
            let Some(dir) = asterune_env::CAPTURE.os() else {
                eprintln!("set ASTERUNE_CAPTURE=<dir> to write the prompt capture");
                return;
            };
            let dir = PathBuf::from(dir);
            asterune_platform::fs::create_dir_all(&dir).unwrap();
            let _process = crate::GpuLease::acquire();
            let report = dir.join("crash-2026-10-05-120000.log");
            let dialog = crate::diagnostics::crash_prompt_for_capture(&report);
            let bridge = Rc::new(PromptBridge {
                prompt: dialog,
                shown: Cell::new(false),
                answer: RefCell::new(None),
                clipboard: RefCell::new(None),
            });
            let mut probe = crate::shell::probe(
                &config("crash".into()),
                Rc::clone(&bridge) as Rc<dyn asterune_game_core::HostBridge>,
                (560, 320),
                30,
                true,
            )
            .expect("mount the prompt");
            probe.step(10);
            probe.capture();
            if let Some(rgba) = probe.rgba.take() {
                let path = dir.join("prompt-crash.png");
                image::RgbaImage::from_raw(560, 320, rgba)
                    .unwrap()
                    .save(&path)
                    .unwrap();
                eprintln!("wrote {}", path.display());
            }
            assert!(probe.logs.is_empty(), "logged: {:?}", probe.logs);
        }
    }
}

mod native {
    use super::*;

    pub(super) fn message(prompt: &Prompt) -> String {
        [
            Some(&prompt.summary),
            prompt.reason.as_ref(),
            prompt.note.as_ref(),
            prompt.detail.as_ref(),
        ]
        .into_iter()
        .flatten()
        .filter(|line| !line.is_empty())
        .cloned()
        .collect::<Vec<_>>()
        .join("\n\n")
    }

    pub(super) fn tell(prompt: &Prompt) {
        let text = message(prompt);
        eprintln!("{}\n{text}", prompt.heading);
        asterune_telemetry::waiting(|| show(prompt, &format!("{}\n\n{text}", prompt.heading)));
    }

    #[cfg(all(unix, not(target_os = "macos"), desktop))]
    fn show(prompt: &Prompt, text: &str) {
        use std::process::{Command, Stdio};
        let zenity = match prompt.tone {
            Tone::Error => "--error",
            Tone::Warning => "--warning",
            Tone::Info => "--info",
        };
        let shown = Command::new("zenity")
            .args([zenity, "--no-markup", "--width", "480"])
            .args(["--title", &prompt.title, "--text", text])
            .stderr(Stdio::null())
            .status()
            .is_ok();
        if !shown {
            let kdialog = if prompt.tone == Tone::Error {
                "--error"
            } else {
                "--msgbox"
            };
            let _ = Command::new("kdialog")
                .args(["--title", &prompt.title, kdialog, text])
                .stderr(Stdio::null())
                .status();
        }
    }

    #[cfg(any(target_os = "windows", target_os = "macos"))]
    fn show(prompt: &Prompt, text: &str) {
        rfd::MessageDialog::new()
            .set_level(match prompt.tone {
                Tone::Error => rfd::MessageLevel::Error,
                Tone::Warning => rfd::MessageLevel::Warning,
                Tone::Info => rfd::MessageLevel::Info,
            })
            .set_title(&prompt.title)
            .set_description(text)
            .set_buttons(rfd::MessageButtons::Ok)
            .show();
    }

    #[cfg(not(desktop))]
    fn show(_prompt: &Prompt, _text: &str) {}
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn prompt_json_round_trip() {
        let prompt = Prompt {
            title: "t".into(),
            heading: "h".into(),
            summary: "s".into(),
            tone: Tone::Warning,
            buttons: vec![
                Button::acting("log", "Open log", Action::Open("/tmp/x.log".into())),
                Button::answer("ok", "OK", "primary"),
            ],
            dismiss: "ok".into(),
            ..Prompt::default()
        };
        let json = serde_json::to_value(&prompt).unwrap();
        assert_eq!(json["tone"], "warning");
        assert_eq!(json["buttons"][0]["action"]["kind"], "open");
        assert_eq!(serde_json::from_value::<Prompt>(json).unwrap(), prompt);
    }
}
