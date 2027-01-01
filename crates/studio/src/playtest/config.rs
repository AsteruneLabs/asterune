use std::process::Command;

use asterune_engine::{player::VrSupport, xr};

use crate::StudioProject;
use crate::i18n::tr;
use crate::project::application;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) struct PlayTopology {
    pub clients: usize,
    pub server: bool,
    pub connect: Option<u16>,
}

impl Default for PlayTopology {
    fn default() -> Self {
        Self::PLAY
    }
}

impl PlayTopology {
    pub(crate) const PLAY: Self = Self {
        clients: 1,
        server: false,
        connect: None,
    };

    pub(crate) const MAX_CLIENTS: usize = 8;

    pub(crate) fn new(clients: usize, server: bool) -> Self {
        Self {
            clients: clients.min(Self::MAX_CLIENTS),
            server,
            connect: None,
        }
    }

    pub(crate) fn joining(port: u16) -> Self {
        Self {
            clients: 1,
            server: false,
            connect: Some(port),
        }
    }

    pub(crate) fn label(self) -> String {
        match (self.clients, self.server) {
            (0, _) => tr!("common.labels.dedicated_server"),
            (1, false) => tr!("shell.labels.playtest"),
            (1, true) => tr!("shell.labels.client_server"),
            (clients, _) => tr!("shell.messages.clients_server_count", count = clients),
        }
    }
}

pub(super) fn vr_only_default(project: &StudioProject) -> Option<Emulation> {
    let application = application::read(project.root()).ok()?;
    (application.settings.vr == VrSupport::Required).then(|| {
        if xr::runtime_status().found() {
            Emulation::VrHeadset
        } else {
            Emulation::VrSimulator
        }
    })
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Emulation {
    Phone,
    PhonePortrait,
    Tablet,
    VrHeadset,
    VrSimulator,
}

impl Emulation {
    pub(crate) const ALL: [Emulation; 5] = [
        Self::Phone,
        Self::PhonePortrait,
        Self::Tablet,
        Self::VrHeadset,
        Self::VrSimulator,
    ];

    pub(crate) fn id(self) -> &'static str {
        match self {
            Self::Phone => "phone",
            Self::PhonePortrait => "phone-portrait",
            Self::Tablet => "tablet",
            Self::VrHeadset => "vr",
            Self::VrSimulator => "vr-sim",
        }
    }

    pub(crate) fn parse(id: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|emulation| emulation.id() == id)
    }

    pub(crate) fn label(self) -> String {
        match self {
            Self::Phone => tr!("common.labels.phone"),
            Self::PhonePortrait => tr!("shell.labels.phone_portrait"),
            Self::Tablet => tr!("common.labels.tablet"),
            Self::VrHeadset => tr!("shell.labels.vr_headset"),
            Self::VrSimulator => tr!("shell.labels.vr_simulator"),
        }
    }

    fn window(self) -> (u32, u32) {
        match self {
            Self::Phone => (1280, 576),
            Self::PhonePortrait => (432, 960),
            Self::Tablet => (1280, 800),
            Self::VrHeadset | Self::VrSimulator => (1280, 720),
        }
    }

    pub(crate) fn screen(self) -> (u32, u32) {
        match self {
            Self::Phone => (915, 412),
            Self::PhonePortrait => (412, 915),
            Self::Tablet => (1280, 800),
            Self::VrHeadset => (1097, 686),
            Self::VrSimulator => (1280, 720),
        }
    }

    pub(super) fn apply(emulation: Option<Self>, command: &mut Command) {
        use asterune_env::{EMULATE_TOUCH, GUI_SCALE, RESOLUTION, VR};
        match emulation {
            Some(Self::VrHeadset | Self::VrSimulator) => {
                let (width, height) = emulation.expect("matched").window();
                command
                    .env_remove(EMULATE_TOUCH.name())
                    .env_remove(GUI_SCALE.name())
                    .env(RESOLUTION.name(), format!("{width}x{height}"))
                    .env(
                        VR.name(),
                        if emulation == Some(Self::VrHeadset) {
                            "1"
                        } else {
                            "simulate"
                        },
                    );
            }
            Some(emulation) => {
                command.env_remove(VR.name());
                let (width, height) = emulation.window();
                let (screen_width, screen_height) = emulation.screen();
                command
                    .env(EMULATE_TOUCH.name(), "1")
                    .env(RESOLUTION.name(), format!("{width}x{height}"))
                    .env(
                        GUI_SCALE.name(),
                        format!("fit:{screen_width}x{screen_height}"),
                    );
            }
            None => {
                for var in [EMULATE_TOUCH, RESOLUTION, GUI_SCALE, VR] {
                    command.env_remove(var.name());
                }
            }
        }
    }
}

#[derive(Default)]
pub(super) struct LaunchSettings {
    pub(super) profile_settings: Option<String>,
    pub(super) debug_launch: Option<String>,
    pub(super) devtools_launch: Option<String>,
    pub(super) emulation: Option<Emulation>,
    pub(super) inspect_dir: Option<std::path::PathBuf>,
    pub(super) embed_size: Option<super::embed::EmbedSize>,
}

impl LaunchSettings {
    pub(super) fn profile_from_launch(&self, command: &mut Command) {
        match &self.profile_settings {
            Some(settings) => {
                command.env(asterune_env::PROFILE.name(), settings);
            }
            None => {
                command.env_remove(asterune_env::PROFILE.name());
            }
        }
    }

    pub(super) fn inspect_from_launch(&self, command: &mut Command) {
        match &self.inspect_dir {
            Some(dir) => {
                command.env(asterune_env::INSPECT.name(), dir);
            }
            None => {
                command.env_remove(asterune_env::INSPECT.name());
            }
        }
    }

    pub(super) fn debug_from_launch(&self, command: &mut Command) {
        match &self.debug_launch {
            Some(launch) => {
                command.env(asterune_env::DEBUG.name(), launch);
            }
            None => {
                command.env_remove(asterune_env::DEBUG.name());
            }
        }
    }

    pub(super) fn log_from_launch(&self, command: &mut Command) {
        if let Some(filter) = asterune_log::filter_for_children() {
            command.env(asterune_env::LOG.name(), filter);
        }
        if let Some(directory) = asterune_engine::diagnostics::directory() {
            command.env(asterune_env::LOG_DIR.name(), directory);
        }
    }

    pub(super) fn materials_from_launch(&self, command: &mut Command) {
        let library = asterune_game_core::materials::library::files();
        if let Some(folder) = library.first().and_then(|pack| pack.parent()) {
            command.env(asterune_env::MATERIAL_LIBRARY.name(), folder);
        }
    }

    pub(super) fn device_env(&self, token: &str) -> std::collections::BTreeMap<String, String> {
        let mut env = std::collections::BTreeMap::new();
        env.insert(asterune_env::LOG_PIPE.name().to_owned(), token.to_owned());
        if let Some(filter) = asterune_log::filter_for_children() {
            env.insert(asterune_env::LOG.name().to_owned(), filter);
        }
        for (key, value) in [
            (asterune_env::PROFILE, &self.profile_settings),
            (asterune_env::DEBUG, &self.debug_launch),
            (asterune_env::DEV_TOOLS, &self.devtools_launch),
        ] {
            if let Some(value) = value {
                env.insert(key.name().to_owned(), value.clone());
            }
        }
        env
    }
}

#[cfg(test)]
mod tests;
