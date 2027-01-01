use std::path::Path;
use std::process::Command;

use anyhow::{Result, bail};
use asterune_build::native::{self, Sdk};

use crate::args::Matches;
use crate::game;
use crate::outln;
use crate::project::{self, shown};
use crate::ui::progress::Progress;
use crate::ui::style;
use crate::ui::widgets::{self, Status};
use crate::ui::{self, text};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum State {
    Ok,
    Warn,
    Fail,
    Optional,
}

impl State {
    fn id(self) -> &'static str {
        match self {
            State::Ok => "ok",
            State::Warn => "warning",
            State::Fail => "missing",
            State::Optional => "optional",
        }
    }

    fn status(self) -> Status {
        match self {
            State::Ok => Status::Ok,
            State::Warn => Status::Warn,
            State::Fail => Status::Fail,
            State::Optional => Status::Skip,
        }
    }
}

struct Check {
    section: &'static str,
    name: String,
    state: State,
    detail: String,
    fix: Option<String>,
}

fn version_of(program: &str, args: &[&str]) -> Option<String> {
    let output = Command::new(program).args(args).output().ok()?;
    output.status.success().then(|| {
        String::from_utf8_lossy(&output.stdout)
            .lines()
            .next()
            .unwrap_or("")
            .trim()
            .to_owned()
    })
}

#[derive(Default)]
struct Checks(Vec<Check>);

impl Checks {
    fn add(
        &mut self,
        section: &'static str,
        name: &str,
        state: State,
        detail: String,
        fix: Option<String>,
    ) {
        self.0.push(Check {
            section,
            name: name.to_owned(),
            state,
            detail,
            fix,
        });
    }

    fn program(
        &mut self,
        section: &'static str,
        name: &str,
        program: &str,
        missing: State,
        fix: &str,
    ) {
        match version_of(program, &["--version"]) {
            Some(version) => self.add(section, name, State::Ok, version, None),
            None => self.add(section, name, missing, "not found".into(), Some(fix.into())),
        }
    }
}

#[cfg(any(windows, test))]
fn msvc_component(host: &str) -> Option<&'static str> {
    let arch = host.strip_suffix("-pc-windows-msvc")?;
    Some(if arch == "aarch64" {
        "Microsoft.VisualStudio.Component.VC.Tools.ARM64"
    } else {
        "Microsoft.VisualStudio.Component.VC.Tools.x86.x64"
    })
}

#[cfg(windows)]
fn msvc(checks: &mut Checks, rustc: &str) {
    const FIX: &str = "install Visual Studio Build Tools with \"Desktop development with C++\": \
                       https://visualstudio.microsoft.com/visual-cpp-build-tools/";
    let Some(host) = Command::new(rustc)
        .arg("-vV")
        .output()
        .ok()
        .and_then(|output| {
            String::from_utf8_lossy(&output.stdout)
                .lines()
                .find_map(|line| line.strip_prefix("host: ").map(str::to_owned))
        })
    else {
        return;
    };
    let Some(component) = msvc_component(&host) else {
        return;
    };
    if let Some(vc) = std::env::var_os("VCINSTALLDIR") {
        let detail = shown(Path::new(&vc));
        checks.add("Toolchain", "msvc", State::Ok, detail, None);
        return;
    }
    let installer = std::env::var_os("ProgramFiles(x86)")
        .map(std::path::PathBuf::from)
        .unwrap_or_else(|| r"C:\Program Files (x86)".into())
        .join(r"Microsoft Visual Studio\Installer\vswhere.exe");
    let found = Command::new(installer)
        .args(["-latest", "-products", "*", "-requires", component])
        .args(["-property", "displayName"])
        .output()
        .ok()
        .filter(|output| output.status.success())
        .map(|output| String::from_utf8_lossy(&output.stdout).trim().to_owned())
        .filter(|name| !name.is_empty());
    match found {
        Some(name) => checks.add("Toolchain", "msvc", State::Ok, name, None),
        None => checks.add(
            "Toolchain",
            "msvc",
            State::Fail,
            "Visual C++ build tools not found".into(),
            Some(FIX.into()),
        ),
    }
}

fn checks(dir: &Path, progress: &Progress) -> Vec<Check> {
    let mut checks = Checks::default();

    progress.set_detail("the Rust toolchain");
    const TOOLCHAIN: &str = "Toolchain";
    const RUSTUP: &str = "install Rust with rustup: https://rustup.rs";
    let cargo = std::env::var("CARGO").unwrap_or_else(|_| "cargo".into());
    let rustc = std::env::var("RUSTC").unwrap_or_else(|_| "rustc".into());
    checks.program(TOOLCHAIN, "cargo", &cargo, State::Fail, RUSTUP);
    checks.program(TOOLCHAIN, "rustc", &rustc, State::Fail, RUSTUP);
    checks.program(
        TOOLCHAIN,
        "rustup",
        "rustup",
        State::Warn,
        "cross builds add their targets with rustup: https://rustup.rs",
    );
    #[cfg(windows)]
    msvc(&mut checks, &rustc);

    progress.set_detail("the Asterune SDK");
    const ENGINE: &str = "Asterune";
    let sdk = Sdk::locate();
    match &sdk {
        Ok(sdk) => checks.add(
            ENGINE,
            "sdk",
            State::Ok,
            format!("{}  {}", asterune_build::runtime::sdk(), shown(sdk.root())),
            None,
        ),
        Err(error) => checks.add(
            ENGINE,
            "sdk",
            State::Fail,
            error.to_string(),
            Some(format!(
                "set {} to the SDK's folder",
                asterune_env::SDK.name()
            )),
        ),
    }
    if let Ok(sdk) = &sdk {
        checks.add(
            ENGINE,
            "build cache",
            State::Ok,
            shown(&sdk.target_dir()),
            None,
        );
    }
    match game::find_studio() {
        Some(studio) => checks.add(ENGINE, "studio", State::Ok, shown(&studio), None),
        None => checks.add(
            ENGINE,
            "studio",
            State::Optional,
            "asterune-studio not found (required to export or run Astra games)".into(),
            Some("cargo build -p asterune-studio, or install Studio beside asterune".into()),
        ),
    }

    progress.set_detail("cross-build toolchains");
    const CROSS: &str = "Cross builds";
    match native::desktop::Desktop::host() {
        Some(host) => {
            let found = native::desktop::Found::here();
            for target in native::desktop::Desktop::ALL {
                if target == host {
                    checks.add(CROSS, target.key(), State::Ok, "this machine".into(), None);
                    continue;
                }
                match native::desktop::toolchain(target, host, &found) {
                    Ok(Some(toolchain)) => checks.add(
                        CROSS,
                        target.key(),
                        State::Ok,
                        format!(
                            "{} {}",
                            toolchain
                                .program
                                .file_name()
                                .map(|name| name.to_string_lossy().into_owned())
                                .unwrap_or_default(),
                            toolchain.triple
                        ),
                        None,
                    ),
                    Ok(None) => {
                        checks.add(CROSS, target.key(), State::Ok, "this machine".into(), None)
                    }
                    Err(error) => checks.add(
                        CROSS,
                        target.key(),
                        State::Optional,
                        "not set up".into(),
                        Some(error.to_string()),
                    ),
                }
            }
        }
        None => checks.add(
            CROSS,
            "host",
            State::Optional,
            "this machine builds no desktop target".into(),
            None,
        ),
    }

    progress.set_detail("Android's NDK");
    const ANDROID: &str = "Android";
    for abi in native::android::Abi::ALL {
        match native::android::toolchain(abi) {
            Ok(toolchain) => checks.add(ANDROID, abi.id(), State::Ok, shown(&toolchain.ndk), None),
            Err(error) => checks.add(
                ANDROID,
                abi.id(),
                State::Optional,
                "not set up".into(),
                Some(error.to_string()),
            ),
        }
    }

    progress.set_detail("git");
    const GIT: &str = "Git";
    checks.program(
        GIT,
        "git",
        "git",
        State::Optional,
        "install git to keep the project in a repository",
    );
    let is_project = project::is_project(dir);
    let in_repo = Command::new("git")
        .arg("-C")
        .arg(dir)
        .args(["rev-parse", "--is-inside-work-tree"])
        .output()
        .is_ok_and(|output| output.status.success());
    if is_project && in_repo {
        let driver = Command::new("git")
            .arg("-C")
            .arg(dir)
            .args(["config", "--get", "merge.asterune.driver"])
            .output()
            .ok()
            .filter(|output| output.status.success())
            .map(|output| String::from_utf8_lossy(&output.stdout).trim().to_owned());
        match driver {
            Some(driver) => checks.add(GIT, "merge driver", State::Ok, driver, None),
            None => checks.add(
                GIT,
                "merge driver",
                State::Warn,
                "scene files merge line by line".into(),
                Some(
                    "asterune init-git sets the merge driver that merges them per instance".into(),
                ),
            ),
        }
    }

    if is_project {
        progress.set_detail("the project");
        const PROJECT: &str = "Project";
        match project::runtime_of(dir) {
            Ok(runtime) => {
                let problems = runtime.problems();
                if problems.is_empty() {
                    checks.add(
                        PROJECT,
                        "composition",
                        State::Ok,
                        format!("{} {}", runtime.language.id(), runtime.preset.id()),
                        None,
                    );
                } else {
                    checks.add(
                        PROJECT,
                        "composition",
                        State::Fail,
                        problems
                            .iter()
                            .map(ToString::to_string)
                            .collect::<Vec<_>>()
                            .join("; "),
                        Some(
                            "asterune config set runtime.preset <preset>, or asterune modules"
                                .into(),
                        ),
                    );
                }
                let engine = asterune_build::runtime::sdk();
                if !runtime.sdk.is_empty() && runtime.sdk != engine {
                    checks.add(
                        PROJECT,
                        "sdk version",
                        State::Warn,
                        format!("made with {}; this asterune is {engine}", runtime.sdk),
                        Some("asterune shaders status shows overrides the engine changed".into()),
                    );
                }
            }
            Err(error) => checks.add(
                PROJECT,
                "asterune.json",
                State::Fail,
                format!("{error:#}"),
                None,
            ),
        }
        match asterune_game_core::game::read_manifest(dir) {
            Ok(game) => checks.add(
                PROJECT,
                "scenes",
                State::Ok,
                format!(
                    "{}, starting in {}",
                    text::count(game.scenes.len(), "scene", "scenes"),
                    game.start
                ),
                None,
            ),
            Err(error) => checks.add(
                PROJECT,
                "scenes",
                State::Fail,
                error.to_string(),
                Some("run `asterune check` for details".into()),
            ),
        }
        let (_, problems) = asterune_game_core::project_settings::SettingsLayers::read_project(dir);
        match problems.first() {
            None => checks.add(
                PROJECT,
                "settings",
                State::Ok,
                "settings.json valid".into(),
                None,
            ),
            Some(problem) => checks.add(
                PROJECT,
                "settings",
                State::Warn,
                format!("{} {}", problem.at, problem.reason),
                Some("asterune config list shows what each takes".into()),
            ),
        }
        let declared = asterune_game_core::packages::project_requirements(dir)
            .map(|requirements| requirements.len())
            .unwrap_or(0);
        let locked = asterune_game_core::packages::Lock::read(dir).ok().flatten();
        match (declared, locked) {
            (0, _) => {}
            (_, Some(lock)) => checks.add(
                PROJECT,
                "packages",
                State::Ok,
                format!(
                    "{} locked",
                    text::count(lock.packages.len(), "package", "packages")
                ),
                None,
            ),
            (_, None) => checks.add(
                PROJECT,
                "packages",
                State::Warn,
                "asterune.json lists packages but there is no asterune.lock".into(),
                Some("asterune package update".into()),
            ),
        }
    }
    checks.0
}

pub fn doctor(m: &Matches) -> Result<()> {
    let dir = m.project_dir(true);
    let json = m.has("json");
    let progress = Progress::start("Examining this machine");
    let checks = checks(&dir, &progress);
    progress.finish();
    let fails = checks
        .iter()
        .filter(|check| check.state == State::Fail)
        .count();
    if json {
        let rows: Vec<serde_json::Value> = checks
            .iter()
            .map(|check| {
                serde_json::json!({
                    "section": check.section,
                    "name": check.name,
                    "state": check.state.id(),
                    "detail": check.detail,
                    "fix": check.fix,
                })
            })
            .collect();
        outln!("{}", serde_json::to_string_pretty(&rows)?);
    } else {
        let host = native::desktop::Desktop::host()
            .map_or("an unknown platform".to_owned(), |host| {
                host.key().to_owned()
            });
        outln!(
            "{}",
            widgets::header(
                "Doctor",
                &[host, format!("SDK {}", asterune_build::runtime::sdk())]
            )
        );
        let width = ui::ui().page_width();
        let name_width = checks
            .iter()
            .map(|check| text::width(&check.name))
            .max()
            .unwrap_or(0);
        let mut section = "";
        let mut number = 0;
        for check in &checks {
            if check.section != section {
                section = check.section;
                number += 1;
                ui::out_lines(widgets::section(Some(number), section, width));
            }
            let name = text::pad(&check.name, name_width);
            let (name, detail) = match check.state {
                State::Ok => (
                    style::muted(name).to_string(),
                    style::faint(&check.detail).to_string(),
                ),
                State::Warn => (style::warn(name).to_string(), check.detail.clone()),
                State::Fail => (style::error(name).to_string(), check.detail.clone()),
                State::Optional => (
                    style::faint(name).to_string(),
                    style::faint(&check.detail).to_string(),
                ),
            };
            let line = format!(
                "  {} {name}  {detail}",
                widgets::status_glyph(check.state.status())
            );
            outln!(
                "{}",
                text::truncate(&line, ui::ui().out_width().unwrap_or(usize::MAX))
            );
            if let Some(fix) = &check.fix
                && check.state != State::Ok
            {
                let column = " ".repeat(name_width + 6);
                let room = width.saturating_sub(name_width + 10);
                let lines: Vec<String> = fix
                    .lines()
                    .flat_map(|line| text::wrap(line.trim(), room))
                    .collect();
                for (index, line) in lines.iter().enumerate() {
                    if index == 0 {
                        outln!("{column}{} {}", style::accent("fix"), style::muted(line));
                    } else {
                        outln!("{column}    {}", style::muted(line));
                    }
                }
            }
        }
        let count = |state| checks.iter().filter(|check| check.state == state).count();
        let g = widgets::glyphs();
        let mut parts = vec![style::ok(format!("{} passed", count(State::Ok))).to_string()];
        if count(State::Warn) > 0 {
            parts.push(style::warn(format!("{} warnings", count(State::Warn))).to_string());
        }
        if fails > 0 {
            parts.push(style::error(format!("{fails} failed")).to_string());
        }
        if count(State::Optional) > 0 {
            parts.push(
                style::faint(format!(
                    "{} optional (not installed)",
                    count(State::Optional)
                ))
                .to_string(),
            );
        }
        outln!();
        outln!(
            "  {} {}",
            widgets::status_glyph(if fails > 0 { Status::Fail } else { Status::Ok }),
            parts.join(&format!(" {} ", style::faint(g.dot)))
        );
    }
    if fails > 0 {
        bail!(
            "{} failed (see above)",
            text::count(fails, "check", "checks")
        );
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::msvc_component;

    #[test]
    fn msvc_component_follows_host_arch() {
        assert_eq!(
            msvc_component("x86_64-pc-windows-msvc"),
            Some("Microsoft.VisualStudio.Component.VC.Tools.x86.x64")
        );
        assert_eq!(
            msvc_component("aarch64-pc-windows-msvc"),
            Some("Microsoft.VisualStudio.Component.VC.Tools.ARM64")
        );
        assert_eq!(msvc_component("x86_64-pc-windows-gnu"), None);
        assert_eq!(msvc_component("x86_64-unknown-linux-gnu"), None);
    }
}
