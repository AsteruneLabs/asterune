use asterune_engine::splash::Splash;
use asterune_game_core::HostFailure;
use asterune_luau_contract::{AstraType, Domain, operation};
use serde::{Deserialize, Serialize};

use super::StudioHost;
pub(super) use crate::splash::SplashHold;

impl StudioHost {
    pub fn hold_splash(&self, splash: Option<Splash>) {
        self.splash.borrow_mut().hold(splash);
    }

    pub(super) fn splash_state(&self) -> SplashShown {
        SplashShown {
            show: self.splash.borrow().state(),
        }
    }

    pub(super) fn splash_revealed(&self) {
        self.splash.borrow_mut().revealed();
    }
}

/// Splash visibility while the main window loads.
#[derive(Clone, Debug, PartialEq, Serialize, AstraType)]
pub(crate) struct SplashShown {
    pub show: bool,
}

/// Elapsed display time. Omitted until the splash appears.
#[derive(Clone, Debug, PartialEq, Serialize, AstraType)]
#[serde(rename_all = "camelCase")]
pub(crate) struct ShownFor {
    pub shown_for: Option<f64>,
}

#[derive(Deserialize, AstraType)]
struct Status {
    #[serde(default)]
    status: String,
    fraction: Option<f32>,
}

pub(crate) static SPLASH: Domain<StudioHost, HostFailure> = Domain {
    name: "Splash",
    doc: "Displays startup progress while the main window loads.",
    source: "crates/studio/src/host/splash.rs",
    codes: &["malformed"],
    operations: &[
        operation!("shell.splash" => "state", "Returns whether the splash screen is visible.", () => SplashShown,
            |host: &StudioHost, (): ()| Ok::<_, HostFailure>(host.splash_state()), HostFailure::malformed),
        operation!("splash.status" => "status", "Updates the startup message and returns the elapsed display time.", Status => ShownFor,
            |host: &StudioHost, request: Status| Ok::<_, HostFailure>(ShownFor {
                shown_for: host.splash.borrow_mut().status(request.status, request.fraction),
            }), HostFailure::malformed),
    ],
    events: &[],
};
