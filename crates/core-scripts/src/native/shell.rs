mod chat;
mod console;
mod loading;
mod menu;
mod menu_view;
mod nameplates;
mod notices;
mod player_list;
mod prompts;
mod topbar;
pub mod ui;
mod version_tag;
mod vr;

pub use chat::{
    CHAT, CHAT_WINDOW, ChatRelay, RELAY_CHATTED, RELAY_FOLDER, RELAY_SUBMITTED, RELAY_SYSTEM,
    chat_relay, window_shows as chat_window_shows,
};
pub use console::CONSOLE;
pub use loading::{Cover, LOADING, session_cover};
pub use menu::MENU;
pub use nameplates::{NAMEPLATES, plate_shows};
pub use notices::{NOTICES, notice_lifetime};
pub use player_list::{PLAYER_LIST, RosterRow, roster};
pub use prompts::PROMPTS;
pub use topbar::TOPBAR;
pub use version_tag::{VERSION_TAG, version_label};
pub use vr::{VR, comfort as vr_comfort, hides_desktop_hud};

pub const SCRIPTS: &[asterune_game_core::native::CoreScript] = &[
    MENU,
    CONSOLE,
    LOADING,
    CHAT,
    CHAT_WINDOW,
    PROMPTS,
    PLAYER_LIST,
    NAMEPLATES,
    NOTICES,
    TOPBAR,
    VERSION_TAG,
    VR,
];
