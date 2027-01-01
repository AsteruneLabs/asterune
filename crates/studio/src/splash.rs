use asterune_platform::time::Duration;

use asterune_engine::splash::{Splash, SplashInfo, SplashLook, SplashStatus};
use asterune_game_core::Payload;

use crate::i18n::tr;
use crate::settings;

const DELAY: Duration = Duration::from_millis(500);

pub fn start() -> Option<Splash> {
    let wanted = settings::resolved()
        .boolean("general.splash")
        .unwrap_or(true);
    if !wanted || asterune_env::NO_SPLASH.flag() {
        return None;
    }
    Splash::start(&info(), DELAY)
}

fn info() -> SplashInfo {
    SplashInfo {
        title: asterune_version::BUILD.app_name().to_owned(),
        name: asterune_version::BUILD.app_name().to_owned(),
        version: asterune_version::BUILD.label(),
        channel: channel(),
        status: tr!("shell.labels.splash_starting"),
        footnote: tr!("shell.labels.splash_free_open_source"),
        look: Some(look(&settings::resolved())),
    }
}

fn look(preferences: &serde_json::Map<String, serde_json::Value>) -> SplashLook {
    let text = |name: &str| {
        preferences
            .get(name)
            .and_then(serde_json::Value::as_str)
            .unwrap_or_default()
            .to_owned()
    };
    SplashLook {
        theme: text("appearance.theme"),
        accent: text("appearance.accent"),
        custom_theme: preferences
            .get("appearance.customTheme")
            .filter(|custom| custom.is_object())
            .cloned(),
        dark: None,
    }
}

pub(crate) fn channel() -> Option<String> {
    use asterune_version::Channel;
    match asterune_version::BUILD.channel {
        Channel::Stable => None,
        Channel::Beta => Some(tr!("shell.labels.splash_channel_beta")),
        Channel::Nightly => Some(tr!("shell.labels.splash_channel_nightly")),
        Channel::Dev => Some(tr!("shell.labels.splash_channel_dev")),
    }
}

#[derive(Default)]
pub(crate) struct SplashHold {
    process: Option<Splash>,
    #[cfg(test)]
    pub(crate) pretend: Option<Option<f64>>,
    pub(crate) said: Option<SplashStatus>,
}

impl SplashHold {
    pub(crate) fn hold(&mut self, splash: Option<Splash>) {
        self.process = splash;
    }

    pub(crate) fn up(&self) -> bool {
        #[cfg(test)]
        if self.pretend.is_some() {
            return true;
        }
        self.process.is_some()
    }

    pub(crate) fn state(&self) -> bool {
        self.up()
    }

    pub(crate) fn status(&mut self, status: String, fraction: Option<f32>) -> Option<f64> {
        let status = SplashStatus { status, fraction };
        if self.said.as_ref() != Some(&status) {
            if let Some(process) = self.process.as_mut() {
                process.update(&status);
            }
            self.said = Some(status);
        }
        #[cfg(test)]
        if let Some(shown_for) = self.pretend {
            return shown_for;
        }
        self.process
            .as_ref()
            .and_then(Splash::shown_for)
            .map(|shown| shown.as_secs_f64())
    }

    pub(crate) fn revealed(&mut self) {
        if let Some(process) = self.process.take() {
            process.close();
        }
        #[cfg(test)]
        {
            self.pretend = None;
        }
    }
}
