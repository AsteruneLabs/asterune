use asterune_platform::time::{Duration, Instant};
use std::ffi::OsString;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Condvar, Mutex, OnceLock};

use asterune_update::client::policy::{self, Mode, Policy, Source};
use asterune_update::client::{Install, Startup, Updater};
use asterune_update::decide::Decision;
use asterune_update::manifest::Release;
use asterune_version::{BUILD, Version};

use crate::settings;

const FIRST_CHECK: Duration = Duration::from_secs(20);
pub const CHECK_EVERY: Duration = Duration::from_secs(2 * 60 * 60);
pub const HEALTHY_AFTER: Duration = Duration::from_secs(10);

#[derive(Clone, Debug, PartialEq)]
pub enum Phase {
    Idle,
    Checking,
    UpToDate,
    Available {
        release: Release,
        in_place: bool,
    },
    Downloading {
        version: Version,
        fraction: f32,
    },
    Ready {
        version: Version,
        rollback: bool,
    },
    Yanked {
        reason: String,
        offer: Option<Release>,
        in_place: bool,
    },
}

#[derive(Clone, Debug)]
pub struct Snapshot {
    pub phase: Phase,
    pub policy: Policy,
    pub unavailable: Option<String>,
    pub install: &'static str,
    pub manager: Option<&'static str>,
    pub checked_at: Option<i64>,
    pub error: Option<String>,
    /// The earlier build kept to go back to.
    pub rollback: Option<Version>,
    pub busy: bool,
}

struct Service {
    updater: Updater,
    startup: Startup,
    shared: Mutex<Shared>,
    wake: Condvar,
    restart: AtomicBool,
}

struct Shared {
    phase: Phase,
    checked_at: Option<i64>,
    error: Option<String>,
    busy: bool,
    asked: bool,
    whats_new_seen: bool,
}

static SERVICE: OnceLock<Service> = OnceLock::new();

fn service() -> Option<&'static Service> {
    SERVICE.get()
}

pub fn policy() -> Policy {
    let preferences = settings::resolved();
    let flag = |name: &str, default: bool| {
        preferences
            .get(name)
            .and_then(|value| value.as_bool())
            .unwrap_or(default)
    };
    policy::resolve(
        flag(settings::UPDATES_CHECK, true),
        flag(settings::UPDATES_DOWNLOAD, false),
    )
}

pub fn start() -> bool {
    if SERVICE.get().is_some() {
        return false;
    }
    let Some(directory) = settings::config_root() else {
        return false;
    };
    let updater = Updater::for_app(BUILD, directory);
    let startup = if updater.unavailable().is_none() {
        updater.startup(!asterune_env::STUDIO_CONTINUED.is_set())
    } else {
        Startup::default()
    };
    if let Some(relaunch) = &startup.relaunch {
        if matches!(updater.install, Install::AppImage { .. }) {
            let mut command = std::process::Command::new(relaunch);
            command
                .args(std::env::args_os().skip(1))
                .env_remove(asterune_env::STUDIO_CONTINUED.name());
            if let Err(error) = asterune_spawn::detached(&mut command) {
                tracing::warn!("Cannot start the previous build: {error}");
            }
        }
        tracing::warn!(
            "{} failed to start {} times. Restoring the previous build",
            BUILD.version,
            asterune_update::layout::GIVE_UP
        );
        return true;
    }
    if let Some(from) = startup.updated_from {
        tracing::info!("Updated from {from} to {}", BUILD.version);
    }
    let _ = SERVICE.set(Service {
        updater,
        startup,
        shared: Mutex::new(Shared {
            phase: Phase::Idle,
            checked_at: None,
            error: None,
            busy: false,
            asked: false,
            whats_new_seen: false,
        }),
        wake: Condvar::new(),
        restart: AtomicBool::new(false),
    });
    let service = service().expect("just set");
    {
        let mut shared = lock(service);
        let state = service.updater.state();
        shared.checked_at = state.last_check;
        if let Some(staged) = service.updater.staged() {
            shared.phase = Phase::Ready {
                version: staged.version,
                rollback: staged.rollback,
            };
        }
    }
    if service.updater.unavailable().is_none() {
        let spawned = asterune_platform::thread::Builder::new()
            .name("updates".into())
            .spawn(checking);
        if let Err(error) = spawned {
            tracing::warn!("Cannot start checking for updates: {error}");
        }
    }
    asterune_platform::thread::Builder::new()
        .name("updates-health".into())
        .spawn(|| {
            asterune_platform::thread::sleep(HEALTHY_AFTER);
            if let Some(started) = SERVICE.get() {
                started.updater.mark_healthy();
            }
        })
        .ok();
    false
}

fn lock(service: &Service) -> std::sync::MutexGuard<'_, Shared> {
    service
        .shared
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
}

fn checking() {
    let service = service().expect("started");
    let mut next = Instant::now() + FIRST_CHECK;
    loop {
        let manual = {
            let mut shared = lock(service);
            loop {
                if shared.asked {
                    shared.asked = false;
                    break true;
                }
                let now = Instant::now();
                if now >= next {
                    break false;
                }
                shared = service
                    .wake
                    .wait_timeout(shared, next - now)
                    .unwrap_or_else(|poisoned| poisoned.into_inner())
                    .0;
            }
        };
        if !manual {
            next = Instant::now() + CHECK_EVERY;
        }
        let policy = policy();
        if !may_check(&policy, manual) {
            continue;
        }
        check(service, manual);
        let automatic = policy.mode == Mode::Auto;
        let release = match &lock(service).phase {
            Phase::Available {
                release,
                in_place: true,
            } if automatic => Some(release.clone()),
            _ => None,
        };
        if let Some(release) = release {
            let _ = download_release(service, release, &mut |_| {}, &|| false);
        }
    }
}

fn check(service: &Service, manual: bool) {
    let before = {
        let mut shared = lock(service);
        if shared.busy {
            return;
        }
        shared.busy = true;
        if matches!(shared.phase, Phase::Ready { .. }) {
            None
        } else {
            Some(std::mem::replace(&mut shared.phase, Phase::Checking))
        }
    };
    let result = service.updater.check(manual);
    let mut shared = lock(service);
    shared.busy = false;
    shared.checked_at = Some(asterune_update::time::now());
    match result {
        Ok(checked) => {
            shared.error = None;
            let ready = service.updater.staged().map(|staged| Phase::Ready {
                version: staged.version,
                rollback: staged.rollback,
            });
            let in_place = service.updater.install.updates_itself();
            shared.phase = match (checked.decision, ready) {
                (
                    Decision::Yanked {
                        offer: Some(offer), ..
                    },
                    Some(Phase::Ready { version, rollback }),
                ) if version >= offer.version => Phase::Ready { version, rollback },
                (
                    Decision::Yanked {
                        reason,
                        offer,
                        in_place: reachable,
                    },
                    _,
                ) => Phase::Yanked {
                    reason,
                    offer,
                    in_place: reachable && in_place,
                },
                (Decision::Update(release), Some(Phase::Ready { version, rollback }))
                    if release.version <= version =>
                {
                    Phase::Ready { version, rollback }
                }
                (Decision::Update(release), _) => Phase::Available { release, in_place },
                (Decision::Download(release), _) => Phase::Available {
                    release,
                    in_place: false,
                },
                (Decision::UpToDate, Some(ready)) => ready,
                (Decision::UpToDate, None) => Phase::UpToDate,
            };
        }
        Err(error) => {
            tracing::info!("Update check failed: {error}");
            shared.error = Some(error.to_string());
            if matches!(shared.phase, Phase::Checking) {
                shared.phase = match before {
                    Some(Phase::Checking) | None => Phase::Idle,
                    Some(before) => before,
                };
            }
        }
    }
}

pub fn check_now() {
    let Some(service) = service() else { return };
    lock(service).asked = true;
    service.wake.notify_all();
}

pub struct Claim {
    release: Release,
    previous: Option<Phase>,
}

impl Claim {
    pub fn version(&self) -> Version {
        self.release.version
    }
}

impl Drop for Claim {
    fn drop(&mut self) {
        if let (Some(previous), Some(service)) = (self.previous.take(), service()) {
            let mut shared = lock(service);
            shared.busy = false;
            shared.phase = previous;
        }
    }
}

pub fn claim() -> Result<Option<Claim>, String> {
    let service = service().ok_or("updates are not running")?;
    let mut shared = lock(service);
    if matches!(
        shared.phase,
        Phase::Ready { .. } | Phase::Downloading { .. }
    ) {
        return Ok(None);
    }
    if shared.busy {
        return Err("update check already in progress".to_owned());
    }
    let release = match &shared.phase {
        Phase::Available { release, .. } => release.clone(),
        Phase::Yanked {
            offer: Some(release),
            in_place: true,
            ..
        } => release.clone(),
        Phase::Yanked { offer: Some(_), .. } => {
            return Err(
                "Download the update manually. This build cannot update in place".to_owned(),
            );
        }
        _ => return Err("no update available".to_owned()),
    };
    shared.busy = true;
    let previous = std::mem::replace(
        &mut shared.phase,
        Phase::Downloading {
            version: release.version,
            fraction: 0.0,
        },
    );
    Ok(Some(Claim {
        release,
        previous: Some(previous),
    }))
}

pub fn download(
    mut claim: Claim,
    progress: &mut dyn FnMut(f32),
    cancelled: &dyn Fn() -> bool,
) -> Result<Version, String> {
    let service = service().ok_or("updates are not running")?;
    let previous = claim.previous.take().expect("a claim is used once");
    let release = claim.release.clone();
    stage_release(service, release, previous, progress, cancelled)
}

fn download_release(
    service: &Service,
    release: Release,
    progress: &mut dyn FnMut(f32),
    cancelled: &dyn Fn() -> bool,
) -> Result<Version, String> {
    let previous = {
        let mut shared = lock(service);
        if shared.busy {
            return Err("update download already in progress".to_owned());
        }
        shared.busy = true;
        std::mem::replace(
            &mut shared.phase,
            Phase::Downloading {
                version: release.version,
                fraction: 0.0,
            },
        )
    };
    stage_release(service, release, previous, progress, cancelled)
}

fn stage_release(
    service: &Service,
    release: Release,
    previous: Phase,
    progress: &mut dyn FnMut(f32),
    cancelled: &dyn Fn() -> bool,
) -> Result<Version, String> {
    let cancel = AtomicBool::new(false);
    let result = service.updater.stage(
        &release,
        &mut |done| {
            let fraction = done.fraction();
            progress(fraction);
            if let Phase::Downloading { fraction: at, .. } = &mut lock(service).phase {
                *at = fraction;
            }
            if cancelled() {
                cancel.store(true, Ordering::Relaxed);
            }
        },
        &cancel,
    );
    let mut shared = lock(service);
    shared.busy = false;
    match result {
        Ok(staged) => {
            shared.error = None;
            shared.phase = Phase::Ready {
                version: staged.version,
                rollback: staged.rollback,
            };
            Ok(staged.version)
        }
        Err(error) => {
            shared.phase = previous;
            let message = error.to_string();
            if !matches!(error, asterune_update::client::Error::Cancelled) {
                shared.error = Some(message.clone());
            }
            Err(message)
        }
    }
}

pub fn roll_back() -> Result<Version, String> {
    let service = service().ok_or("updates are not running")?;
    let staged = service
        .updater
        .stage_rollback()
        .map_err(|error| error.to_string())?;
    lock(service).phase = Phase::Ready {
        version: staged.version,
        rollback: true,
    };
    Ok(staged.version)
}

pub fn restart_when_closed(wanted: bool) -> Result<(), String> {
    let service = service().ok_or("updates are not running")?;
    if wanted && service.updater.staged().is_none() {
        return Err("No downloaded update is ready to install".to_owned());
    }
    service.restart.store(wanted, Ordering::Relaxed);
    Ok(())
}

pub fn restart_asked() -> bool {
    service().is_some_and(|service| service.restart.load(Ordering::Relaxed))
}

pub fn finish(next: Option<&[OsString]>, current: &[OsString]) -> bool {
    let Some(service) = service() else {
        return false;
    };
    if service.restart.load(Ordering::Relaxed) {
        match service.updater.restart(next.unwrap_or(current)) {
            Ok(()) => return true,
            Err(error) => tracing::warn!("Cannot restart Studio to apply the update: {error}"),
        }
    }
    if next.is_none() {
        service.updater.apply_on_exit();
    }
    false
}

pub fn snapshot() -> Snapshot {
    let policy = policy();
    if let Some(phase) = PINNED_PHASE.with(|pinned| pinned.borrow().clone()) {
        return Snapshot {
            phase,
            policy,
            unavailable: None,
            install: "directory",
            manager: None,
            checked_at: None,
            error: None,
            rollback: None,
            busy: false,
        };
    }
    let Some(service) = service() else {
        return Snapshot {
            phase: Phase::Idle,
            policy,
            unavailable: Some("updates are not running".to_owned()),
            install: "unmanaged",
            manager: None,
            checked_at: None,
            error: None,
            rollback: None,
            busy: false,
        };
    };
    let shared = lock(service);
    Snapshot {
        phase: shared.phase.clone(),
        policy,
        unavailable: service.updater.unavailable().map(str::to_owned),
        install: service.updater.install.id(),
        manager: match &service.updater.install {
            Install::Managed(manager) => Some(manager.name()),
            _ => None,
        },
        checked_at: shared.checked_at,
        error: shared.error.clone(),
        rollback: service.updater.local_rollback(),
        busy: shared.busy,
    }
}

thread_local! {
    static PINNED: std::cell::RefCell<Option<(Startup, bool)>> = const { std::cell::RefCell::new(None) };
    static PINNED_PHASE: std::cell::RefCell<Option<Phase>> = const { std::cell::RefCell::new(None) };
}

pub fn pin_phase_for_test(phase: Option<Phase>) {
    PINNED_PHASE.with(|pinned| *pinned.borrow_mut() = phase);
}

pub fn pin_startup_for_test(startup: Option<Startup>) {
    PINNED.with(|pinned| *pinned.borrow_mut() = startup.map(|startup| (startup, false)));
}

fn pinned<T>(read: impl FnOnce(&mut (Startup, bool)) -> T) -> Option<T> {
    PINNED.with(|pinned| pinned.borrow_mut().as_mut().map(read))
}

pub fn startup() -> Startup {
    if let Some(startup) = pinned(|(startup, _)| startup.clone()) {
        return startup;
    }
    service()
        .map(|service| service.startup.clone())
        .unwrap_or_default()
}

pub fn whats_new_seen() -> bool {
    if let Some(seen) = pinned(|(_, seen)| *seen) {
        return seen;
    }
    service().is_some_and(|service| lock(service).whats_new_seen)
}

pub fn see_whats_new() {
    if pinned(|(_, seen)| *seen = true).is_some() {
        return;
    }
    if let Some(service) = service() {
        lock(service).whats_new_seen = true;
    }
}

fn may_check(policy: &Policy, manual: bool) -> bool {
    policy.mode != Mode::Off || (manual && policy.source != Source::Machine)
}

pub fn managed(policy: &Policy) -> bool {
    matches!(policy.source, Source::Machine | Source::Environment)
}

pub fn run_helper(args: &[OsString]) -> anyhow::Result<()> {
    asterune_update::client::run_helper(args).map_err(|error| anyhow::anyhow!("{error}"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_organization_policy_blocks_manual_update_check() {
        let policy = |mode, source| Policy { mode, source };
        assert!(may_check(&policy(Mode::Notify, Source::Settings), false));
        assert!(!may_check(&policy(Mode::Off, Source::Settings), false));
        assert!(may_check(&policy(Mode::Off, Source::Settings), true));
        assert!(may_check(&policy(Mode::Off, Source::Environment), true));
        assert!(!may_check(&policy(Mode::Off, Source::Machine), true));
    }
}
