use asterune_game_core::HostFailure;
use asterune_luau_contract::{AstraType, Nothing};
use asterune_studio_services::updates::{self, Phase};
use asterune_update::client::policy::{Mode, Source};
use asterune_version::{BUILD, Channel};
use serde::{Deserialize, Serialize};

/// This build and where its updates are.
#[derive(Serialize, AstraType)]
#[serde(rename_all = "camelCase")]
pub(crate) struct Status {
    /// "26.1.3", "26.2 Beta 3", "Nightly · 6 Dec".
    label: String,
    /// The full version, `26.2.0-nightly.20261206+a1b2c3d`.
    version: String,
    /// `stable`, `beta`, `nightly` or `dev`.
    channel: String,
    commit: String,
    /// The projects it makes: `26.1`.
    sdk: String,
    /// `off`, `notify` or `auto`.
    mode: String,
    /// Update policy source. The environment uses `ASTERUNE_UPDATES` and the machine uses the
    /// organization policy file.
    decided_by: String,
    /// Why this build cannot update itself at all, when it cannot (a build
    /// made locally).
    unavailable: Option<String>,
    /// `directory`, `mac-app`, `appimage`, `unmanaged`, or a package
    /// manager's id.
    install: String,
    /// The package manager that updates this install ("Flatpak").
    manager: Option<String>,
    phase: UpdatePhase,
    /// Seconds since 1970 of the last check that got an answer.
    checked_at: Option<f64>,
    error: Option<String>,
    /// The earlier build kept to go back to.
    rollback: Option<String>,
    /// A check or download is under way.
    busy: bool,
    /// The other channels, to install side by side.
    channels: Vec<OtherChannel>,
}

#[derive(Serialize, AstraType)]
#[serde(tag = "kind", rename_all = "camelCase")]
pub(crate) enum UpdatePhase {
    Idle,
    Checking,
    UpToDate,
    #[serde(rename_all = "camelCase")]
    Available {
        version: String,
        label: String,
        notes: String,
        notes_url: Option<String>,
        in_place: bool,
    },
    Downloading {
        version: String,
        fraction: f64,
    },
    Ready {
        version: String,
        rollback: bool,
    },
    #[serde(rename_all = "camelCase")]
    Yanked {
        reason: String,
        offer: Option<String>,
        in_place: bool,
    },
}

#[derive(Serialize, AstraType)]
#[serde(rename_all = "camelCase")]
pub(crate) struct OtherChannel {
    channel: String,
    name: String,
    /// Download page URL.
    url: String,
}

/// One-time startup notification.
#[derive(Serialize, AstraType)]
#[serde(rename_all = "camelCase")]
pub(crate) struct WhatsNew {
    /// Updated from this build to this one, as people read them
    /// ("26.1.3", "26.2 Beta 3").
    from: Option<String>,
    to: String,
    /// The notes of the build now running (markdown).
    notes: Option<String>,
    notes_url: Option<String>,
    /// A build that did not start properly was replaced by this one.
    rolled_back_from: Option<String>,
}

#[derive(Deserialize, AstraType)]
pub(crate) struct Restart {
    wanted: bool,
}

pub(crate) fn status() -> Status {
    let snapshot = updates::snapshot();
    let phase = match snapshot.phase {
        Phase::Idle => UpdatePhase::Idle,
        Phase::Checking => UpdatePhase::Checking,
        Phase::UpToDate => UpdatePhase::UpToDate,
        Phase::Available { release, in_place } => UpdatePhase::Available {
            version: release.version.to_string(),
            label: release.version.label(),
            notes: release.notes,
            notes_url: release.notes_url,
            in_place,
        },
        Phase::Downloading { version, fraction } => UpdatePhase::Downloading {
            version: version.to_string(),
            fraction: f64::from(fraction),
        },
        Phase::Ready { version, rollback } => UpdatePhase::Ready {
            version: version.to_string(),
            rollback,
        },
        Phase::Yanked {
            reason,
            offer,
            in_place,
        } => UpdatePhase::Yanked {
            reason,
            offer: offer.map(|release| release.version.to_string()),
            in_place,
        },
    };
    Status {
        label: BUILD.label(),
        version: BUILD.full.to_owned(),
        channel: BUILD.channel.id().to_owned(),
        commit: BUILD.short_commit().to_owned(),
        sdk: BUILD.sdk().to_string(),
        mode: match snapshot.policy.mode {
            Mode::Off => "off",
            Mode::Notify => "notify",
            Mode::Auto => "auto",
        }
        .to_owned(),
        decided_by: match snapshot.policy.source {
            Source::Settings => "settings",
            Source::Environment => "environment",
            Source::Machine => "machine",
        }
        .to_owned(),
        unavailable: snapshot.unavailable,
        install: snapshot.install.to_owned(),
        manager: snapshot.manager.map(str::to_owned),
        phase,
        checked_at: snapshot.checked_at.map(|at| at as f64),
        error: snapshot.error,
        rollback: snapshot.rollback.map(|version| version.to_string()),
        busy: snapshot.busy,
        channels: Channel::PUBLISHED
            .into_iter()
            .filter(|channel| *channel != BUILD.channel)
            .map(|channel| OtherChannel {
                channel: channel.id().to_owned(),
                name: channel.app_name().to_owned(),
                url: match channel {
                    Channel::Stable => "https://asterune.com/download".to_owned(),
                    other => format!("https://asterune.com/download/{}", other.id()),
                },
            })
            .collect(),
    }
}

pub(crate) fn whats_new() -> Option<WhatsNew> {
    if updates::whats_new_seen() {
        return None;
    }
    let startup = updates::startup();
    if startup.updated_from.is_none() && startup.rolled_back_from.is_none() {
        return None;
    }
    Some(WhatsNew {
        from: startup.updated_from.map(|version| version.label()),
        to: BUILD.version.label(),
        notes: startup.notes.as_ref().map(|notes| notes.notes.clone()),
        notes_url: startup.notes.and_then(|notes| notes.url),
        rolled_back_from: startup.rolled_back_from.map(|version| version.label()),
    })
}

pub(crate) fn failed(problem: String) -> HostFailure {
    HostFailure::new("failed", problem)
}

pub(crate) trait Downloads {
    fn download_update(&self) -> Result<Nothing, HostFailure>;
}

impl Downloads for crate::home::HomeHost {
    fn download_update(&self) -> Result<Nothing, HostFailure> {
        let Some(claim) = updates::claim().map_err(failed)? else {
            return Ok(Nothing);
        };
        asterune_platform::thread::Builder::new()
            .name("updates-download".into())
            .spawn(move || {
                if let Err(error) = updates::download(claim, &mut |_| {}, &|| false) {
                    tracing::warn!("Update download failed: {error}");
                }
            })
            .map_err(|error| failed(error.to_string()))?;
        Ok(Nothing)
    }
}

impl Downloads for crate::host::StudioHost {
    fn download_update(&self) -> Result<Nothing, HostFailure> {
        use crate::tasks::{Commit, Spec, TaskContext, TaskError};
        let Some(claim) = updates::claim().map_err(failed)? else {
            return Ok(Nothing);
        };
        let label = claim.version().label();
        self.run_task(
            Spec::new(
                "updates.download",
                crate::i18n::tr!("updates.task_title", version = label),
            )
            .icon("download")
            .claim("updates")
            .writes(),
            move |_: &crate::host::StudioHost| {
                Ok(move |context: &TaskContext| -> Result<(), TaskError> {
                    updates::download(claim, &mut |fraction| context.progress(fraction), &|| {
                        context.cancelled()
                    })
                    .map(|_| ())
                    .map_err(TaskError::failed)
                })
            },
            |_: &crate::host::StudioHost, _| Ok(Commit::done()),
        );
        Ok(Nothing)
    }
}

macro_rules! updates_domain {
    ($name:ident, $host:ty) => {
        pub(crate) static $name: asterune_luau_contract::Domain<$host, asterune_game_core::HostFailure> =
            asterune_luau_contract::Domain {
                name: "Updates",
                doc: "Checks for Studio updates, downloads releases and manages restarts and rollbacks.",
                source: "crates/studio/src/updates_contract.rs",
                codes: &["malformed", "failed"],
                operations: &[
                    asterune_luau_contract::operation!("updates.status" => "status", "This build and where its updates are.", () => $crate::updates_contract::Status,
                        |_host: &$host, (): ()| Ok::<_, asterune_game_core::HostFailure>($crate::updates_contract::status()), asterune_game_core::HostFailure::malformed),
                    asterune_luau_contract::operation!("updates.check" => "check", "Checks now: the answer shows in status.", () => asterune_luau_contract::Nothing,
                        |_host: &$host, (): ()| {
                            asterune_studio_services::updates::check_now();
                            Ok::<_, asterune_game_core::HostFailure>(asterune_luau_contract::Nothing)
                        }, asterune_game_core::HostFailure::malformed),
                    asterune_luau_contract::operation!("updates.download" => "download", "Downloads and checks the update on offer: a task in a project window. Its progress shows in status.", () => asterune_luau_contract::Nothing,
                        |host: &$host, (): ()| <$host as $crate::updates_contract::Downloads>::download_update(host), asterune_game_core::HostFailure::malformed),
                    asterune_luau_contract::operation!("updates.restart" => "restart", "Restarts into the downloaded update once this window has closed (the caller closes it).", $crate::updates_contract::Restart => asterune_luau_contract::Nothing,
                        |_host: &$host, request: $crate::updates_contract::Restart| {
                            asterune_studio_services::updates::restart_when_closed(request.wanted)
                                .map_err($crate::updates_contract::failed)?;
                            Ok::<_, asterune_game_core::HostFailure>(asterune_luau_contract::Nothing)
                        }, asterune_game_core::HostFailure::malformed),
                    asterune_luau_contract::operation!("updates.rollBack" => "rollBack", "Gets the earlier build ready: the next restart goes back to it.", () => asterune_luau_contract::Nothing,
                        |_host: &$host, (): ()| {
                            asterune_studio_services::updates::roll_back().map_err($crate::updates_contract::failed)?;
                            Ok::<_, asterune_game_core::HostFailure>(asterune_luau_contract::Nothing)
                        }, asterune_game_core::HostFailure::malformed),
                    asterune_luau_contract::operation!("updates.whatsNew" => "whatsNew", "Returns a one-time notification after an update or rollback.", () => Option<$crate::updates_contract::WhatsNew>,
                        |_host: &$host, (): ()| Ok::<_, asterune_game_core::HostFailure>($crate::updates_contract::whats_new()), asterune_game_core::HostFailure::malformed),
                    asterune_luau_contract::operation!("updates.seenWhatsNew" => "seenWhatsNew", "\"What's new\" was shown.", () => asterune_luau_contract::Nothing,
                        |_host: &$host, (): ()| {
                            asterune_studio_services::updates::see_whats_new();
                            Ok::<_, asterune_game_core::HostFailure>(asterune_luau_contract::Nothing)
                        }, asterune_game_core::HostFailure::malformed),
                ],
                events: &[],
            };
    };
}

updates_domain!(STUDIO_UPDATES, crate::host::StudioHost);
updates_domain!(HOME_UPDATES, crate::home::HomeHost);

#[cfg(test)]
pub(crate) fn updates_contract() -> (&'static str, String) {
    (
        STUDIO_UPDATES.name,
        asterune_luau_contract::generate(&STUDIO_UPDATES),
    )
}
