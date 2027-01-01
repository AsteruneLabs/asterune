mod chooser;
mod contract;
mod host;
pub mod launch;
pub mod manage;
pub mod projects;
#[cfg(test)]
pub(crate) mod tests;
pub mod thumbnails;

use asterune_engine::shell;
use asterune_engine::shell::{NextWindow, ShellConfig};
pub(crate) use chooser::folder as choose_folder;
#[cfg(test)]
pub(crate) use contract::home_contract;
pub use host::HomeHost;

use crate::splash;
use crate::studio_assets::HOME_MAIN;

#[derive(Clone, Debug, Default)]
pub struct HomeStart {
    pub new_project: bool,
    pub notice: Option<String>,
    pub upgrade: Option<std::path::PathBuf>,
    pub splash: bool,
}

pub fn run(
    start: HomeStart,
    open: impl FnOnce(&std::path::Path) -> Option<NextWindow> + 'static,
) -> anyhow::Result<()> {
    let splash = if start.splash { splash::start() } else { None };
    let behind_splash = splash.is_some();
    let host = HomeHost::new(start.new_project)
        .with_notice(start.notice)
        .with_upgrade(start.upgrade);
    host.hold_splash(splash);
    let host = std::rc::Rc::new(host);
    let config = ShellConfig {
        title: asterune_version::BUILD.app_name().to_owned(),
        size: (1280, 800),
        packages: crate::studio_assets::PACKAGES,
        entry: HOME_MAIN,
    };
    shell::run_ui_then(config, host, behind_splash, || {
        let Some(launch::Launch::Open { path }) = launch::next() else {
            return None;
        };
        let window = open(&path)?;
        launch::take_next();
        Some(window)
    })?;
    launch::run_next()
}
