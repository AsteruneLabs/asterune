use std::ffi::OsString;
use std::path::{Path, PathBuf};

use asterune_env::{CRASH_APP, CRASH_NOTE, CRASH_RELAUNCH, CRASH_REPORT, NO_CRASH_DIALOG};
use serde::{Deserialize, Serialize};

use crate::prompt::{Action, Button, Prompt, Tone};

#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq, Eq)]
pub(super) struct Relaunch {
    pub(super) executable: PathBuf,
    pub(super) arguments: Vec<String>,
    pub(super) directory: Option<PathBuf>,
}

impl Relaunch {
    pub(super) fn current() -> Option<Self> {
        Some(Self {
            executable: std::env::current_exe().ok()?,
            arguments: super::arguments()
                .into_iter()
                .map(|argument| argument.to_string_lossy().into_owned())
                .collect(),
            directory: std::env::current_dir().ok(),
        })
    }

    fn start(&self) -> std::io::Result<()> {
        let mut command = std::process::Command::new(&self.executable);
        command.args(&self.arguments);
        if let Some(directory) = self
            .directory
            .as_ref()
            .filter(|path| asterune_platform::fs::is_dir(path))
        {
            command.current_dir(directory);
        }
        command.spawn().map(|_| ())
    }
}

pub(super) fn suppressed() -> bool {
    if cfg!(test) || cfg!(not(desktop)) {
        return true;
    }
    let ci = std::env::var_os("CI").is_some_and(|value| !value.is_empty() && value != "0");
    NO_CRASH_DIALOG.flag() || ci || !crate::prompt::has_desktop()
}

pub(super) fn environment(
    report: &Path,
    application: &crate::ApplicationMetadata,
    note: Option<&str>,
) -> Vec<(&'static str, OsString)> {
    let mut variables = vec![
        (CRASH_REPORT.name(), report.as_os_str().to_owned()),
        (CRASH_APP.name(), OsString::from(&application.display_name)),
    ];
    if let Some(note) = note {
        variables.push((CRASH_NOTE.name(), OsString::from(note)));
    }
    if let Some(relaunch) = Relaunch::current()
        && let Ok(json) = serde_json::to_string(&relaunch)
    {
        variables.push((CRASH_RELAUNCH.name(), OsString::from(json)));
    }
    variables
}

pub(super) fn launch(
    report: &Path,
    application: &crate::ApplicationMetadata,
    note: Option<&str>,
) -> bool {
    if suppressed() {
        return false;
    }
    let Ok(executable) = std::env::current_exe() else {
        return false;
    };
    let mut command = std::process::Command::new(executable);
    command
        .envs(environment(report, application, note))
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::null());
    match command.spawn() {
        Ok(_) => true,
        Err(error) => {
            tracing::error!("Cannot show crash dialog: {error}");
            false
        }
    }
}

pub(super) fn prompt(
    application: &str,
    report_text: &str,
    note: Option<&str>,
    report: &Path,
    can_restart: bool,
) -> Prompt {
    let mut buttons = vec![
        Button::acting("copy", "Copy report", Action::Copy(report.to_path_buf())),
        Button::acting("open", "Open log", Action::Open(report.to_path_buf())),
        Button::answer("close", "Close", "secondary"),
    ];
    if can_restart {
        buttons.push(Button::answer("restart", "Restart", "primary"));
    }
    Prompt {
        title: format!("{application} crashed"),
        heading: format!("{application} crashed"),
        summary: format!("{application} stopped unexpectedly."),
        reason: headline(report_text),
        note: note.map(str::to_owned),
        detail: Some(format!("Report: {}", report.display())),
        tone: Tone::Error,
        buttons,
        dismiss: "close".to_owned(),
    }
}

pub(super) fn run_if_requested() -> bool {
    let Some(report) = CRASH_REPORT.path() else {
        return false;
    };
    let application = CRASH_APP.string().unwrap_or_else(|| "Asterune".to_owned());
    let note = CRASH_NOTE.string();
    let relaunch: Option<Relaunch> = CRASH_RELAUNCH
        .string()
        .and_then(|json| serde_json::from_str(&json).ok());
    // Nothing this process starts (a restart above all) may inherit the
    // request, or the restarted program would only show this dialog again.
    // Safety: this runs at the start of `main`, before any thread exists.
    unsafe {
        for var in [CRASH_REPORT, CRASH_APP, CRASH_NOTE, CRASH_RELAUNCH] {
            std::env::remove_var(var.name());
        }
    }
    let text = asterune_platform::fs::read_to_string(&report).unwrap_or_default();
    let dialog = prompt(
        &application,
        &text,
        note.as_deref(),
        &report,
        relaunch.is_some(),
    );
    if crate::prompt::ask(&dialog) == "restart"
        && let Some(relaunch) = &relaunch
        && let Err(error) = relaunch.start()
    {
        eprintln!("Cannot restart the program: {error}");
    }
    true
}

pub(super) fn headline(report: &str) -> Option<String> {
    const LIMIT: usize = 400;
    let line = report.lines().find_map(|line| {
        ["panic: ", "error: ", "native crash: "]
            .iter()
            .find_map(|prefix| line.strip_prefix(prefix))
    })?;
    let line = line.trim();
    if line.is_empty() {
        return None;
    }
    if line.chars().count() <= LIMIT {
        return Some(line.to_owned());
    }
    let mut short: String = line.chars().take(LIMIT).collect();
    short.push('…');
    Some(short)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn crash_headline_identifies_failure() {
        let report = "Asterune Studio 26.1.0-beta.1\nengine 26.1.0-beta.1\n\npanic: index out of bounds\nat: src/a.rs:1:2\n";
        assert_eq!(headline(report).as_deref(), Some("index out of bounds"));
        assert_eq!(
            headline("x\nnative crash: SIGSEGV (invalid memory access)\n").as_deref(),
            Some("SIGSEGV (invalid memory access)")
        );
        assert_eq!(
            headline("error: the graphics device was lost: Unknown\n").as_deref(),
            Some("the graphics device was lost: Unknown")
        );
        assert_eq!(headline("nothing to see"), None);
        let long = format!("panic: {}", "x".repeat(1000));
        assert!(headline(&long).unwrap().chars().count() <= 401);
    }

    #[test]
    fn restart_option_requires_relaunch_support() {
        let report = Path::new("/tmp/crash-1.log");
        let with = prompt("Asterune Studio", "panic: boom\n", None, report, true);
        assert_eq!(with.reason.as_deref(), Some("boom"));
        assert_eq!(
            with.buttons
                .iter()
                .map(|b| b.id.as_str())
                .collect::<Vec<_>>(),
            ["copy", "open", "close", "restart"]
        );
        let without = prompt("Game", "", None, report, false);
        assert!(without.buttons.iter().all(|button| button.id != "restart"));
        assert_eq!(without.dismiss, "close");
    }

    #[test]
    fn dialog_environment_carries_report_name_and_relaunch() {
        let application = crate::ApplicationMetadata {
            display_name: "Asterune Studio".into(),
            ..crate::ApplicationMetadata::asterune_client()
        };
        let variables = environment(
            Path::new("/tmp/crash-1.log"),
            &application,
            Some("Unsaved changes are kept."),
        );
        let get = |name: &str| {
            variables
                .iter()
                .find(|(key, _)| *key == name)
                .map(|(_, value)| value.to_string_lossy().into_owned())
        };
        assert_eq!(
            get(CRASH_REPORT.name()).as_deref(),
            Some("/tmp/crash-1.log")
        );
        assert_eq!(get(CRASH_APP.name()).as_deref(), Some("Asterune Studio"));
        assert_eq!(
            get(CRASH_NOTE.name()).as_deref(),
            Some("Unsaved changes are kept.")
        );
        let relaunch: Relaunch =
            serde_json::from_str(&get(CRASH_RELAUNCH.name()).unwrap()).unwrap();
        assert_eq!(relaunch.executable, std::env::current_exe().unwrap());
    }
}
