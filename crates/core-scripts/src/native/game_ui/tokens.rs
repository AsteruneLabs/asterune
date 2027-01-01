use asterune_game_core::world_api::Color;

pub const ASTRA_MODULE: &str = "engine/assets/scripts/game-ui/Tokens.astra";

const fn rgb(r: u8, g: u8, b: u8) -> Color {
    Color::new(r as f32 / 255.0, g as f32 / 255.0, b as f32 / 255.0)
}

trait Token {
    fn astra(&self) -> String;
}

impl Token for i32 {
    fn astra(&self) -> String {
        self.to_string()
    }
}

impl Token for f32 {
    fn astra(&self) -> String {
        self.to_string()
    }
}

impl Token for Color {
    fn astra(&self) -> String {
        let [r, g, b] = self.to_array().map(|part| (part * 255.0).round());
        format!("Color.fromRGB({r}, {g}, {b})")
    }
}

type Written = Vec<(&'static str, Vec<(&'static str, String)>)>;

macro_rules! tokens {
    ($($(#[$doc:meta])* $group:ident { $($(#[$note:meta])* $name:ident: $kind:ty = $value:expr;)* })*) => {
        $($(#[$doc])* pub mod $group {
            #[allow(unused_imports)]
            use super::{Color, rgb};
            $($(#[$note])* pub const $name: $kind = $value;)*
        })*

        fn written() -> Written {
            vec![$((stringify!($group), vec![$((stringify!($name), $group::$name.astra())),*])),*]
        }
    };
}

tokens! {
    color {
        GLASS: Color = rgb(22, 23, 29);
        SCRIM: Color = rgb(6, 7, 11);
        LIGHT: Color = rgb(255, 255, 255);
        TEXT: Color = rgb(240, 241, 245);
        MUTED: Color = rgb(176, 180, 193);
        FAINT: Color = rgb(134, 139, 155);
        INK: Color = rgb(20, 21, 27);
        PLATE: Color = rgb(240, 241, 245);
        ACCENT: Color = rgb(110, 93, 243);
        ACCENT_HOVER: Color = rgb(126, 110, 250);
        ACCENT_PRESSED: Color = rgb(94, 78, 219);
        ACCENT_TEXT: Color = rgb(186, 176, 255);
        DANGER: Color = rgb(255, 122, 128);
        DANGER_PLATE: Color = rgb(202, 50, 62);
        DANGER_PLATE_HOVER: Color = rgb(218, 66, 78);
        DANGER_PLATE_PRESSED: Color = rgb(178, 40, 52);
        SUCCESS: Color = rgb(104, 217, 160);
        WARNING: Color = rgb(247, 201, 92);
        SHADOW: Color = rgb(0, 0, 0);
        BUBBLE: Color = rgb(247, 248, 252);
        BUBBLE_BLUE: Color = rgb(209, 227, 255);
        BUBBLE_GREEN: Color = rgb(212, 245, 217);
        BUBBLE_RED: Color = rgb(255, 217, 217);
    }
    clear {
        PANEL: f32 = 0.02;
        SHEET: f32 = 0.0;
        HUD: f32 = 0.2;
        SCRIM: f32 = 0.46;
        FILL: f32 = 0.955;
        FILL_HOVER: f32 = 0.92;
        FILL_PRESSED: f32 = 0.88;
        CONTROL: f32 = 0.925;
        CONTROL_HOVER: f32 = 0.88;
        CONTROL_PRESSED: f32 = 0.84;
        LIT: f32 = 0.72;
        LIT_HOVER: f32 = 0.64;
        LIT_PRESSED: f32 = 0.58;
        TINT: f32 = 0.82;
        LINE: f32 = 0.92;
        EDGE: f32 = 0.88;
        SWITCH_OFF: f32 = 0.78;
    }
    text {
        MICRO: f32 = 11.0;
        CAPTION: f32 = 13.0;
        LABEL: f32 = 14.0;
        TITLE: f32 = 16.0;
        HEADING: f32 = 20.0;
    }
    radius {
        INNER: f32 = 6.0;
        CONTROL: f32 = 8.0;
        HUD: f32 = 12.0;
        PANEL: f32 = 16.0;
        PILL: f32 = 999.0;
    }
    motion {
        QUICK: f32 = 0.16;
        ENTER: f32 = 0.3;
        EXIT: f32 = 0.2;
        SLEEP: f32 = 0.8;
    }
    layer {
        VERSION: i32 = 10;
        PROMPTS: i32 = 40;
        PLAYER_LIST: i32 = 42;
        TOPBAR: i32 = 45;
        CHAT: i32 = 50;
        NOTICES: i32 = 60;
        MENU: i32 = 100;
        SESSION: i32 = 1000;
    }
    control {
        HEIGHT: i32 = 36;
        ICON: i32 = 18;
        WIDTH: i32 = 240;
        ROW: i32 = 32;
        SWITCH_WIDTH: i32 = 40;
        SWITCH_HEIGHT: i32 = 22;
        KNOB: i32 = 16;
        SLIDER_VALUE: i32 = 44;
        SLIDER_KNOB: i32 = 16;
        SLIDER_TRACK: i32 = 4;
        INSET: i32 = 2;
        LIST_INSET: i32 = 4;
        KEY: i32 = 20;
        CHIP: i32 = 20;
        TILE: i32 = 32;
        TILE_ICON: i32 = 18;
    }
    hud {
        MARGIN: i32 = 16;
        BAR: i32 = 40;
        BUTTON: i32 = 32;
        PAD: i32 = 4;
        GAP: i32 = 8;
        MARK: i32 = 20;
        FPS_EVERY: f32 = 0.25;
        FPS_SMOOTHING: f32 = 0.1;
    }
    menu {
        WIDTH: i32 = 1040;
        HEIGHT: i32 = 660;
        MARGIN: i32 = 24;
        NARROW: i32 = 860;
        HEADER: i32 = 56;
        MARK: i32 = 22;
        RAIL: i32 = 208;
        RAIL_NARROW: i32 = 56;
        DETAILS: i32 = 268;
        DETAILS_PAD: i32 = 24;
        DETAILS_GAP: i32 = 8;
        PAD: i32 = 10;
        ROW_PAD: i32 = 12;
        PAGE_HEADER: i32 = 60;
        ITEM: i32 = 36;
        ITEM_LARGE: i32 = 46;
        HEADING: i32 = 34;
        ROW: i32 = 44;
        ROW_LARGE: i32 = 52;
        PERSON: i32 = 48;
        AVATAR: i32 = 30;
        ROW_GAP: i32 = 2;
        RISE: i32 = 14;
        SLIDE: i32 = 12;
        CONFIRM: i32 = 380;
        GUTTER: i32 = 10;
        ACTION: i32 = 132;
    }
    list {
        WIDTH: i32 = 220;
        HEADER: i32 = 28;
        ROW: i32 = 36;
        PAD: i32 = 4;
        ROW_PAD: i32 = 8;
        AVATAR: i32 = 24;
        SLIDE: i32 = 12;
        MOST_ROWS: i32 = 10;
    }
    chat {
        WIDTH: i32 = 380;
        LOG: i32 = 184;
        TOP: i32 = 64;
        PAD: i32 = 6;
        GAP: i32 = 8;
        INPUT: i32 = 34;
        INDENT: i32 = 8;
        LINE_GAP: i32 = 1;
        LINE_PAD: i32 = 2;
        LINES: i32 = 60;
        LONGEST: i32 = 200;
        SLIDE: i32 = 12;
        IDLE: f32 = 8.0;
    }
    notice {
        WIDTH: i32 = 340;
        PAD: i32 = 10;
        GAP: i32 = 8;
        LIMIT: i32 = 3;
        BOTTOM: i32 = 16;
        TOP: i32 = 64;
        SLIDE: i32 = 24;
        CLOSE: i32 = 24;
        INFO: f32 = 7.0;
        SUCCESS: f32 = 6.0;
        WARNING: f32 = 9.0;
        ERROR: f32 = 15.0;
    }
    prompt {
        HEIGHT: i32 = 44;
        PAD: i32 = 6;
        KEY: i32 = 32;
        GAP: i32 = 8;
        TRACK: i32 = 3;
        CENTRE: f32 = 0.66;
    }
    session {
        MARK: i32 = 56;
        WIDTH: i32 = 420;
        BAR: i32 = 200;
        BAR_HEIGHT: i32 = 3;
        SHEET: i32 = 380;
        ANSWER: i32 = 104;
        LIGHT: f32 = 0.35;
        SWEEP: f32 = 1.4;
        LEAVE_AFTER: f32 = 8.0;
    }
    bubble {
        WIDTH: i32 = 260;
        HEIGHT: i32 = 120;
        LIFT: f32 = 2.3;
        LIFE: f32 = 6.0;
        FADE: f32 = 0.25;
        MOST: i32 = 24;
    }
    plate {
        WIDTH: i32 = 220;
        HEIGHT: i32 = 40;
        LIFT: f32 = 2.2;
        REACH: f32 = 100.0;
    }
}

pub const PEOPLE: [Color; 10] = [
    rgb(140, 170, 255),
    rgb(255, 160, 116),
    rgb(112, 216, 160),
    rgb(240, 196, 84),
    rgb(230, 146, 236),
    rgb(100, 206, 240),
    rgb(255, 134, 158),
    rgb(182, 212, 100),
    rgb(178, 152, 255),
    rgb(82, 208, 192),
];

pub fn person(name: &str) -> Color {
    let sum = name
        .bytes()
        .fold(0, |sum, byte| (sum * 31 + usize::from(byte)) % 65_521);
    PEOPLE[sum % PEOPLE.len()]
}

fn camel(name: &str) -> String {
    let mut words = name.split('_').map(str::to_lowercase);
    let mut out = words.next().unwrap_or_default();
    for word in words {
        let mut letters = word.chars();
        out.extend(letters.next().map(|first| first.to_ascii_uppercase()));
        out.push_str(letters.as_str());
    }
    out
}

pub fn astra_module() -> String {
    let mut out = String::from(
        "--!strict\n-- Generated from asterune_core_scripts::native::game_ui::tokens, whose\n\
         -- `astra_tokens_are_current` test keeps it current (UPDATE_GAME_UI_TOKENS=1\n\
         -- rewrites it). Do not edit.\n\nlocal Tokens = {\n",
    );
    for (group, entries) in written() {
        out.push_str(&format!("\t{group} = table.freeze({{\n"));
        for (name, value) in entries {
            out.push_str(&format!("\t\t{} = {value},\n", camel(name)));
        }
        out.push_str("\t}),\n");
    }
    out.push_str("\tpeople = table.freeze({\n");
    for color in PEOPLE {
        out.push_str(&format!("\t\t{},\n", color.astra()));
    }
    out.push_str("\t}),\n}\n\nreturn table.freeze(Tokens)\n");
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn astra_tokens_are_current() {
        let path = format!("{}/../../{ASTRA_MODULE}", env!("CARGO_MANIFEST_DIR"));
        let want = astra_module();
        if std::fs::read_to_string(&path).ok().as_deref() == Some(want.as_str()) {
            return;
        }
        if std::env::var_os("UPDATE_GAME_UI_TOKENS").is_some() {
            std::fs::write(&path, want).expect("write the tokens");
            return;
        }
        panic!("{ASTRA_MODULE} is out of date: run this test with UPDATE_GAME_UI_TOKENS=1");
    }
}
