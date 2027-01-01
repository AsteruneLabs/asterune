use std::path::PathBuf;
use std::sync::atomic::AtomicBool;
use std::sync::mpsc;
use std::time::Duration;

use anyhow::{Context, Result, bail};
use asterune_update::client::policy::{self, Mode, Source};
use asterune_update::client::{Install, Updater, config_dir};
use asterune_update::decide::Decision;
use asterune_update::manifest::Release;
use asterune_version::{BUILD, Version};

use crate::args::Matches;
use crate::ui::progress::Progress;
use crate::ui::widgets::{self, Status};
use crate::ui::{self, style};
use crate::{errln, outln, say};

const NOTICE_EVERY: i64 = 24 * 60 * 60;
const NOTICE_WAIT: Duration = Duration::from_millis(1500);

fn updater() -> Result<Updater> {
    let directory = config_dir(&BUILD)
        .context("no config folder (HOME or APPDATA is not set)")?
        .join("cli");
    Ok(Updater::for_binary(BUILD, directory).uncounted())
}

pub fn run(m: &Matches) -> Result<()> {
    let check_only = m.has("check");
    let wanted: Option<Version> = m
        .positional(0)
        .map(|text| {
            text.trim_start_matches('v')
                .parse()
                .map_err(|error| anyhow::anyhow!("{text:?} is not a version: {error}"))
        })
        .transpose()?;
    let updater = updater()?;
    if let Some(why) = updater.unavailable() {
        bail!("this build cannot update: {why}");
    }
    let policy = policy::resolve(true, false);
    if policy.mode == Mode::Off && policy.source == Source::Machine {
        bail!(
            "updates are turned off on this machine by its policy file ({})",
            policy::machine_policy_file()
                .map(|path| path.display().to_string())
                .unwrap_or_default()
        );
    }
    let checked = updater
        .check(true)
        .map_err(|error| anyhow::anyhow!("{error}"))?;
    let release = match wanted {
        Some(version) => find(&checked.manifest, version)?,
        None => match checked.decision {
            Decision::UpToDate => {
                say!(
                    "{}",
                    widgets::status(
                        Status::Ok,
                        &format!(
                            "asterune {} is up to date ({})",
                            BUILD.version, BUILD.channel
                        )
                    )
                );
                return Ok(());
            }
            Decision::Update(release) | Decision::Download(release) => release,
            Decision::Yanked { reason, offer, .. } => {
                errln!(
                    "{}",
                    widgets::status(
                        Status::Warn,
                        &format!("asterune {} was withdrawn: {reason}", BUILD.version)
                    )
                );
                match offer {
                    Some(release) => release,
                    None => bail!("no build to move to yet"),
                }
            }
        },
    };
    if release.version == BUILD.version {
        say!(
            "{}",
            widgets::status(
                Status::Ok,
                &format!("asterune {} is already this version", BUILD.version)
            )
        );
        return Ok(());
    }
    if check_only {
        outln!(
            "asterune {} is available {}",
            style::value(release.version.to_string()),
            style::faint(format!("(this is {})", BUILD.version))
        );
        if let Some(url) = &release.notes_url {
            say!("  {} {url}", style::faint("notes:"));
        }
        return Ok(());
    }
    match &updater.install {
        Install::Binary { .. } => {}
        Install::Managed(manager) => bail!(
            "asterune {} is available (managed by {}); update it with {}",
            release.version,
            manager.name(),
            manager.name()
        ),
        _ => bail!(
            "asterune {} is available, but this copy cannot replace itself: download it from https://asterune.com/download",
            release.version
        ),
    }
    let progress = Progress::start(format!("Downloading asterune {}", release.version));
    let cancel = AtomicBool::new(false);
    updater
        .stage(
            &release,
            &mut |download| progress.set((download.fraction() * 1000.0) as usize, 1000),
            &cancel,
        )
        .map_err(|error| anyhow::anyhow!("{error}"))?;
    progress.set_label("Replacing this asterune");
    let version = updater
        .replace_binary()
        .map_err(|error| anyhow::anyhow!("{error}"))?;
    progress.finish();
    say!(
        "{}",
        widgets::status(
            Status::Ok,
            &format!("Updated asterune from {} to {version}", BUILD.version)
        )
    );
    Ok(())
}

fn find(manifest: &asterune_update::manifest::Manifest, version: Version) -> Result<Release> {
    if let Some(yank) = manifest.yanked.iter().find(|yank| yank.version == version) {
        bail!("{version} was withdrawn: {}", yank.reason);
    }
    manifest
        .latest
        .iter()
        .chain(&manifest.previous)
        .find(|release| release.version == version)
        .cloned()
        .with_context(|| {
            let offered: Vec<String> = manifest
                .latest
                .iter()
                .chain(&manifest.previous)
                .map(|release| release.version.to_string())
                .collect();
            format!(
                "the {} channel does not offer {version} (it has {})",
                BUILD.channel,
                if offered.is_empty() {
                    "none".to_owned()
                } else {
                    offered.join(", ")
                }
            )
        })
}

pub struct Notice {
    answer: Option<mpsc::Receiver<Option<Version>>>,
    marker: PathBuf,
}

impl Notice {
    pub fn start(m: &Matches) -> Option<Self> {
        if matches!(
            m.path[0],
            "update" | "version" | "help" | "completions" | "__complete" | "merge-driver"
        ) || m.has("json")
            || ui::ui().quiet
            || !ui::ui().out_tty
            || !ui::ui().err_tty
            || std::env::var_os("CI").is_some()
            || policy::resolve(true, false).mode == Mode::Off
        {
            return None;
        }
        let updater = updater().ok()?;
        updater.unavailable().is_none().then_some(())?;
        let marker = updater.directory.join("notice");
        let now = asterune_update::time::now();
        let last = std::fs::read_to_string(&marker)
            .ok()
            .and_then(|text| text.trim().parse::<i64>().ok());
        if last.is_some_and(|last| now - last < NOTICE_EVERY) {
            return None;
        }
        let state = updater.state();
        let (sender, answer) = mpsc::channel();
        if state
            .last_check
            .is_some_and(|checked| now - checked < NOTICE_EVERY)
        {
            let _ = sender.send(state.available);
        } else {
            std::thread::Builder::new()
                .name("update-notice".into())
                .spawn(move || {
                    let found = match updater.check(false) {
                        Ok(checked) => match checked.decision {
                            Decision::Update(release) | Decision::Download(release) => {
                                Some(release.version)
                            }
                            Decision::Yanked { offer, .. } => offer.map(|release| release.version),
                            Decision::UpToDate => None,
                        },
                        Err(_) => None,
                    };
                    let _ = sender.send(found);
                })
                .ok()?;
        }
        Some(Self {
            answer: Some(answer),
            marker,
        })
    }

    pub fn finish(mut self) {
        let Some(answer) = self.answer.take() else {
            return;
        };
        let Ok(Some(version)) = answer.recv_timeout(NOTICE_WAIT) else {
            return;
        };
        if version <= BUILD.version {
            return;
        }
        errln!();
        errln!(
            "{} asterune {} is available {}: run {}",
            style::accent("update:"),
            style::value(version.to_string()),
            style::faint(format!("(this is {})", BUILD.version)),
            style::command("asterune update")
        );
        if let Some(folder) = self.marker.parent() {
            let _ = std::fs::create_dir_all(folder);
        }
        let _ = std::fs::write(&self.marker, asterune_update::time::now().to_string());
    }
}
