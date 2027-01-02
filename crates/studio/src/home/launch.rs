use std::path::PathBuf;
#[cfg(not(test))]
use std::sync::Mutex;

use anyhow::Result;
use asterune_engine::player_settings;

use crate::{i18n, settings};

pub const RETURN_HOME: &str = "--return-home";
pub const NOTICE: &str = "--notice";
pub const NO_SPLASH: &str = "--no-splash";
pub const UPGRADE: &str = "--upgrade";

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Launch {
    Home {
        new_project: bool,
        notice: Option<String>,
    },
    Open {
        path: PathBuf,
    },
    Upgrade {
        path: PathBuf,
    },
}

#[cfg(not(test))]
static NEXT: Mutex<Option<Launch>> = Mutex::new(None);

#[cfg(not(test))]
fn with_next<R>(change: impl FnOnce(&mut Option<Launch>) -> R) -> R {
    let mut next = NEXT.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    change(&mut next)
}

#[cfg(test)]
thread_local! {
    static NEXT: std::cell::RefCell<Option<Launch>> = const { std::cell::RefCell::new(None) };
}

#[cfg(test)]
fn with_next<R>(change: impl FnOnce(&mut Option<Launch>) -> R) -> R {
    NEXT.with(|next| change(&mut next.borrow_mut()))
}

pub fn set_next(launch: Option<Launch>) {
    with_next(|next| *next = launch);
}

pub fn next() -> Option<Launch> {
    with_next(|next| next.clone())
}

pub fn take_next() -> Option<Launch> {
    with_next(Option::take)
}

pub fn opening(path: &std::path::Path) -> Vec<std::ffi::OsString> {
    vec!["open".into(), path.into(), RETURN_HOME.into()]
}

impl Launch {
    pub(crate) fn arguments(&self) -> Vec<std::ffi::OsString> {
        match self {
            Self::Home {
                new_project,
                notice,
            } => {
                let mut arguments = vec!["home".into(), NO_SPLASH.into()];
                if *new_project {
                    arguments.push("--new".into());
                }
                if let Some(notice) = notice {
                    arguments.push(NOTICE.into());
                    arguments.push(notice.into());
                }
                arguments
            }
            Self::Open { path } => opening(path),
            Self::Upgrade { path } => vec![
                "home".into(),
                NO_SPLASH.into(),
                UPGRADE.into(),
                path.clone().into_os_string(),
            ],
        }
    }
}

pub fn return_home(notice: Option<String>) -> Result<()> {
    set_next(Some(Launch::Home {
        new_project: false,
        notice,
    }));
    run_next()
}

pub fn upgrade_first(path: PathBuf) -> Result<()> {
    set_next(Some(Launch::Upgrade { path }));
    run_next()
}

pub fn could_not_open(path: &std::path::Path, error: &anyhow::Error) -> String {
    i18n::tr!(
        "home.errors.open_failed",
        name = super::projects::name_of(path),
        reason = format!("{error:#}")
    )
}

pub fn run_next() -> Result<()> {
    crate::telemetry::finish();
    let next = take_next();
    settings::flush();
    player_settings::flush();
    let arguments = next.as_ref().map(Launch::arguments);
    if crate::updates::finish(
        arguments.as_deref(),
        &asterune_engine::diagnostics::arguments(),
    ) {
        return Ok(());
    }
    match next {
        Some(launch) => start(&launch),
        None => Ok(()),
    }
}

#[cfg(target_family = "wasm")]
fn start(launch: &Launch) -> Result<()> {
    crate::web::go(launch);
    Ok(())
}

#[cfg(not(target_family = "wasm"))]
fn start(launch: &Launch) -> Result<()> {
    let program = std::env::current_exe()?;
    let mut command = std::process::Command::new(program);
    command
        .args(launch.arguments())
        .env(asterune_env::STUDIO_CONTINUED.name(), "1");
    // macOS keeps the Dock icon of a program that replaces itself, so there it starts a new one.
    #[cfg(all(unix, not(target_os = "macos")))]
    {
        use std::os::unix::process::CommandExt;
        Err(command.exec().into())
    }
    #[cfg(any(not(unix), target_os = "macos"))]
    {
        command.spawn()?;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pending_launch_is_consumed_once() {
        set_next(Some(Launch::Open {
            path: PathBuf::from("/games/kart"),
        }));
        assert_eq!(
            next().unwrap().arguments(),
            ["open", "/games/kart", RETURN_HOME].map(std::ffi::OsString::from)
        );
        assert!(take_next().is_some());
        assert!(take_next().is_none());
        assert_eq!(
            Launch::Home {
                new_project: true,
                notice: None
            }
            .arguments(),
            ["home", NO_SPLASH, "--new"].map(std::ffi::OsString::from)
        );
        assert_eq!(
            Launch::Home {
                new_project: false,
                notice: Some("Kart could not be opened.".to_owned())
            }
            .arguments(),
            ["home", NO_SPLASH, NOTICE, "Kart could not be opened."].map(std::ffi::OsString::from)
        );
    }
}
