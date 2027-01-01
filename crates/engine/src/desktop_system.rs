use std::path::PathBuf;
use std::process::Command;

use asterune_game_core::providers::system::{
    HardwareInfo, Pick, PickRequest, Picked, PowerInfo, ProcessOutput, ProcessRequest,
    SystemProvider, local_hardware, local_locale, local_time_zone, run_local,
};

pub struct DesktopSystem {
    game: String,
}

impl DesktopSystem {
    pub fn new(game: impl Into<String>) -> Self {
        Self { game: game.into() }
    }
}

fn launch(launcher: &str, argument: &str) -> Result<(), String> {
    let mut command = Command::new(launcher);
    command.arg(argument);
    match asterune_spawn::spawn(&command, asterune_spawn::Piped::NONE) {
        Err(error) if error.kind() == std::io::ErrorKind::NotConnected => {
            command.spawn().map(|_| ())
        }
        other => other.map(|_| ()),
    }
    .map_err(|error| format!("could not start {launcher}: {error}"))
}

#[cfg(all(
    unix,
    not(any(
        target_os = "macos",
        target_os = "android",
        target_os = "ios",
        target_family = "wasm"
    ))
))]
fn dialog(program: &str, arguments: &[String]) -> Option<Option<String>> {
    let output = run_local(&ProcessRequest {
        program: program.to_owned(),
        arguments: arguments.to_vec(),
        ..Default::default()
    })
    .ok()?;
    match output.code {
        Some(0) => Some(Some(
            String::from_utf8_lossy(&output.stdout)
                .trim_end()
                .to_owned(),
        )),
        Some(127) | None => None,
        Some(_) => Some(None),
    }
}

#[cfg(all(
    unix,
    not(any(
        target_os = "macos",
        target_os = "android",
        target_os = "ios",
        target_family = "wasm"
    ))
))]
fn zenity_filters(request: &PickRequest) -> Vec<String> {
    request
        .filters
        .iter()
        .map(|filter| {
            let patterns: Vec<String> = filter
                .extensions
                .iter()
                .map(|ext| format!("*.{ext}"))
                .collect();
            format!("--file-filter={} | {}", filter.label, patterns.join(" "))
        })
        .collect()
}

#[cfg(any(target_os = "windows", target_os = "macos"))]
fn rfd_dialog(request: &PickRequest) -> rfd::FileDialog {
    let mut dialog = rfd::FileDialog::new();
    if let Some(title) = &request.title {
        dialog = dialog.set_title(title);
    }
    for filter in &request.filters {
        dialog = dialog.add_filter(&filter.label, &filter.extensions);
    }
    if let Some(name) = &request.name {
        dialog = dialog.set_file_name(name);
    }
    if let Some(folder) = &request.folder {
        dialog = dialog.set_directory(folder);
    }
    dialog
}

fn pick_open(request: &PickRequest) -> Result<Vec<PathBuf>, String> {
    #[cfg(any(target_os = "windows", target_os = "macos"))]
    {
        let dialog = rfd_dialog(request);
        Ok(if request.multiple {
            dialog.pick_files().unwrap_or_default()
        } else {
            dialog.pick_file().into_iter().collect()
        })
    }
    #[cfg(all(
        unix,
        not(any(
            target_os = "macos",
            target_os = "android",
            target_os = "ios",
            target_family = "wasm"
        ))
    ))]
    {
        let mut arguments = vec!["--file-selection".to_owned()];
        if request.multiple {
            arguments.extend(["--multiple".into(), "--separator=\n".into()]);
        }
        linux_pick(request, arguments).map(|picked| {
            picked
                .map(|text| text.lines().map(PathBuf::from).collect())
                .unwrap_or_default()
        })
    }
    #[cfg(any(target_os = "android", target_os = "ios", target_family = "wasm"))]
    {
        let _ = request;
        Err("file pickers are not available on this platform".into())
    }
}

fn pick_save(request: &PickRequest) -> Result<Option<PathBuf>, String> {
    #[cfg(any(target_os = "windows", target_os = "macos"))]
    {
        Ok(rfd_dialog(request).save_file())
    }
    #[cfg(all(
        unix,
        not(any(
            target_os = "macos",
            target_os = "android",
            target_os = "ios",
            target_family = "wasm"
        ))
    ))]
    {
        let mut arguments = vec![
            "--file-selection".to_owned(),
            "--save".into(),
            "--confirm-overwrite".into(),
        ];
        if let Some(name) = &request.name {
            let folder = request.folder.clone().unwrap_or_default();
            arguments.push(format!("--filename={}", folder.join(name).display()));
        }
        linux_pick(request, arguments).map(|picked| picked.map(PathBuf::from))
    }
    #[cfg(any(target_os = "android", target_os = "ios", target_family = "wasm"))]
    {
        let _ = request;
        Err("file pickers are not available on this platform".into())
    }
}

fn pick_folder(request: &PickRequest) -> Result<Option<PathBuf>, String> {
    #[cfg(any(target_os = "windows", target_os = "macos"))]
    {
        Ok(rfd_dialog(request).pick_folder())
    }
    #[cfg(all(
        unix,
        not(any(
            target_os = "macos",
            target_os = "android",
            target_os = "ios",
            target_family = "wasm"
        ))
    ))]
    {
        let arguments = vec!["--file-selection".to_owned(), "--directory".into()];
        linux_pick(request, arguments).map(|picked| picked.map(PathBuf::from))
    }
    #[cfg(any(target_os = "android", target_os = "ios", target_family = "wasm"))]
    {
        let _ = request;
        Err("file pickers are not available on this platform".into())
    }
}

impl SystemProvider for DesktopSystem {
    fn set_clipboard(&self, text: &str) -> Result<(), String> {
        arboard::Clipboard::new()
            .and_then(|mut clipboard| clipboard.set_text(text.to_owned()))
            .map_err(|error| format!("the clipboard is unavailable: {error}"))
    }

    fn clipboard(&self) -> Result<String, String> {
        arboard::Clipboard::new()
            .and_then(|mut clipboard| clipboard.get_text())
            .or_else(|error| match error {
                arboard::Error::ContentNotAvailable => Ok(String::new()),
                other => Err(other),
            })
            .map_err(|error| format!("the clipboard is unavailable: {error}"))
    }

    fn open_url(&self, url: &str) -> Result<bool, String> {
        let question = format!(
            "{} wants to open this link:\n\n{url}\n\nOpen it?",
            self.game
        );
        if !confirm(&self.game, &question) {
            return Ok(false);
        }
        let launcher = if cfg!(target_os = "macos") {
            "open"
        } else if cfg!(target_os = "windows") {
            "explorer"
        } else {
            "xdg-open"
        };
        launch(launcher, url)?;
        Ok(true)
    }

    fn notify(&self, title: &str, body: &str) -> Result<(), String> {
        if cfg!(target_os = "macos") {
            let script = format!(
                "display notification {} with title {}",
                applescript_text(body),
                applescript_text(title)
            );
            let mut command = Command::new("osascript");
            command.args(["-e", &script]);
            return asterune_spawn::detached(&mut command)
                .map_err(|error| format!("could not notify: {error}"));
        }
        if cfg!(target_os = "windows") {
            return Err("desktop notifications are not supported on Windows yet".into());
        }
        let mut command = Command::new("notify-send");
        command.args(["--app-name", &self.game, title, body]);
        asterune_spawn::spawn(&command, asterune_spawn::Piped::NONE)
            .map(|_| ())
            .map_err(|error| format!("could not notify (is notify-send installed?): {error}"))
    }

    fn hardware(&self) -> HardwareInfo {
        local_hardware()
    }

    fn power(&self) -> Option<PowerInfo> {
        linux_power()
    }

    fn locale(&self) -> String {
        local_locale()
    }

    fn time_zone(&self) -> String {
        local_time_zone()
    }

    fn pick(&self, what: Pick, request: &PickRequest, answer: Picked) {
        answer(match what {
            Pick::Open => pick_open(request),
            Pick::Save => pick_save(request).map(Vec::from_iter),
            Pick::Folder => pick_folder(request).map(Vec::from_iter),
        });
    }

    fn run(&self, request: &ProcessRequest) -> Result<ProcessOutput, String> {
        run_local(request)
    }
}

#[cfg(all(
    unix,
    not(any(
        target_os = "macos",
        target_os = "android",
        target_os = "ios",
        target_family = "wasm"
    ))
))]
fn linux_pick(request: &PickRequest, mut arguments: Vec<String>) -> Result<Option<String>, String> {
    if let Some(title) = &request.title {
        arguments.push(format!("--title={title}"));
    }
    if request.name.is_none()
        && let Some(folder) = &request.folder
    {
        arguments.push(format!("--filename={}/", folder.display()));
    }
    arguments.extend(zenity_filters(request));
    if let Some(picked) = dialog("zenity", &arguments) {
        return Ok(picked.filter(|text| !text.is_empty()));
    }
    let start = request
        .folder
        .clone()
        .or_else(|| std::env::var_os("HOME").map(PathBuf::from))
        .unwrap_or_default()
        .display()
        .to_string();
    let kdialog = if arguments.iter().any(|argument| argument == "--directory") {
        vec!["--getexistingdirectory".to_owned(), start]
    } else if arguments.iter().any(|argument| argument == "--save") {
        vec!["--getsavefilename".to_owned(), start]
    } else if request.multiple {
        vec![
            "--getopenfilename".to_owned(),
            start,
            "--multiple".into(),
            "--separate-output".into(),
        ]
    } else {
        vec!["--getopenfilename".to_owned(), start]
    };
    dialog("kdialog", &kdialog)
        .map(|picked| picked.filter(|text| !text.is_empty()))
        .ok_or_else(|| "no file picker is installed (zenity or kdialog)".to_owned())
}

fn confirm(title: &str, question: &str) -> bool {
    #[cfg(any(target_os = "windows", target_os = "macos"))]
    {
        matches!(
            rfd::MessageDialog::new()
                .set_level(rfd::MessageLevel::Info)
                .set_title(title)
                .set_description(question)
                .set_buttons(rfd::MessageButtons::YesNo)
                .show(),
            rfd::MessageDialogResult::Yes
        )
    }
    #[cfg(all(
        unix,
        not(any(
            target_os = "macos",
            target_os = "android",
            target_os = "ios",
            target_family = "wasm"
        ))
    ))]
    {
        let zenity = [
            "--question".to_owned(),
            "--no-markup".into(),
            format!("--title={title}"),
            format!("--text={question}"),
        ];
        if let Some(answer) = dialog("zenity", &zenity) {
            return answer.is_some();
        }
        let kdialog = [
            "--title".to_owned(),
            title.to_owned(),
            "--yesno".into(),
            question.to_owned(),
        ];
        dialog("kdialog", &kdialog).is_some_and(|answer| answer.is_some())
    }
    #[cfg(any(target_os = "android", target_os = "ios", target_family = "wasm"))]
    {
        let _ = (title, question);
        false
    }
}

fn applescript_text(text: &str) -> String {
    format!("\"{}\"", text.replace('\\', "\\\\").replace('"', "\\\""))
}

fn linux_power() -> Option<PowerInfo> {
    if !cfg!(target_os = "linux") {
        return None;
    }
    let supplies = asterune_platform::fs::read_dir("/sys/class/power_supply").ok()?;
    let mut battery = None;
    let mut on_mains = false;
    for supply in supplies.flatten() {
        let path = supply.path();
        let read = |name: &str| asterune_platform::fs::read_to_string(path.join(name)).ok();
        match read("type").as_deref().map(str::trim) {
            Some("Battery") => {
                let percent = read("capacity").and_then(|text| text.trim().parse::<f32>().ok());
                let discharging =
                    read("status").is_some_and(|status| status.trim() == "Discharging");
                battery = Some((percent, discharging));
            }
            Some("Mains") => on_mains |= read("online").is_some_and(|online| online.trim() == "1"),
            _ => {}
        }
    }
    let (percent, discharging) = battery?;
    Some(PowerInfo {
        on_battery: discharging && !on_mains,
        percent,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn applescript_text_escapes_quotes() {
        assert_eq!(
            applescript_text(r#"say "hi" \ bye"#),
            r#""say \"hi\" \\ bye""#
        );
    }
}
