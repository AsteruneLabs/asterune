pub mod animate;
pub mod character_camera;
pub mod character_clips;
pub mod character_sounds;
pub mod character_spawn;
pub mod chat;
pub mod console_commands;
pub mod control_module;
pub mod game_ui;
pub mod hud;
pub mod movement_presets;
pub mod preferences;
pub mod saves;
pub mod shell;
pub mod touch_layout;
pub mod vr_controls;
pub mod vr_hands;

use std::collections::HashSet;

use asterune_game_core::native::CoreScript;

pub use control_module::ControlInputs;

pub const DEFAULTS: &[CoreScript] = &[
    #[cfg(feature = "characters")]
    character_spawn::SCRIPT,
    #[cfg(all(feature = "characters", feature = "animation"))]
    character_clips::SCRIPT,
    #[cfg(feature = "characters")]
    character_camera::SCRIPT,
    #[cfg(feature = "characters")]
    control_module::SCRIPT,
    #[cfg(feature = "characters")]
    #[cfg(feature = "characters")]
    vr_controls::SCRIPT,
    vr_hands::SCRIPT,
    #[cfg(all(feature = "characters", feature = "animation"))]
    animate::SCRIPT,
    #[cfg(all(feature = "characters", feature = "audio"))]
    character_sounds::SCRIPT,
    chat::SCRIPT,
];

pub const ENGINE: &[CoreScript] = &[touch_layout::SCRIPT];

pub fn all() -> Vec<CoreScript> {
    DEFAULTS.iter().chain(ENGINE).copied().collect()
}

pub fn defaults_except(deleted: &HashSet<String>) -> Vec<CoreScript> {
    let gone = |script: &CoreScript| {
        let mut at = Some(script);
        while let Some(current) = at {
            if deleted.contains(current.id) {
                return true;
            }
            at = current
                .parent
                .and_then(|parent| DEFAULTS.iter().find(|other| other.id == parent));
        }
        false
    };
    DEFAULTS
        .iter()
        .filter(|script| !gone(script))
        .copied()
        .collect()
}

pub fn default(id: &str) -> Option<&'static CoreScript> {
    DEFAULTS.iter().find(|script| script.id == id)
}

#[cfg(all(test, feature = "astra"))]
pub(crate) mod animate_tests;
#[cfg(all(test, feature = "characters", feature = "astra"))]
mod character_camera_tests;
#[cfg(all(test, feature = "characters", feature = "animation", feature = "astra"))]
mod character_clips_tests;
#[cfg(all(test, feature = "characters"))]
mod character_spawn_tests;
#[cfg(test)]
mod chat_tests;
#[cfg(all(test, feature = "characters"))]
mod control_module_tests;
#[cfg(test)]
mod preferences_tests;
#[cfg(test)]
mod saves_tests;
#[cfg(test)]
mod shell_tests;
#[cfg(all(test, feature = "astra"))]
mod tests;
#[cfg(all(test, feature = "characters"))]
mod vehicle_sample_tests;
#[cfg(all(test, feature = "astra"))]
mod vr_hands_tests;
