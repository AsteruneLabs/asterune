macro_rules! bytes {
    ($($path:literal),+ $(,)?) => {
        include_bytes!(concat!("../../../engine/assets/", $($path),+)).as_slice()
    };
}

macro_rules! text {
    ($($path:literal),+ $(,)?) => {
        include_str!(concat!("../../../engine/assets/", $($path),+))
    };
}

pub mod branding {
    pub const ICON_RGBA: &[u8] = bytes!("branding/asterune-icon-256.rgba");
    pub const LOGO_PNG: &[u8] = bytes!("branding/asterune-256.png");
}

/// Studio's emoji (`asterune://emoji`): Twemoji (CC-BY 4.0, see
/// `emoji/LICENSE`) on one sheet, indexed by `studio/ui/EmojiData.astra` and
/// written by `dev/tools/emoji/build.py`.
pub mod emoji {
    pub const TWEMOJI_PNG: &[u8] = bytes!("emoji/twemoji.png");
}

pub mod scripts {

    pub const DEFAULT_PLACE: &str = text!("scripts/places/default.astra");
}

pub mod sounds {
    macro_rules! sounds {
        ($($name:literal),* $(,)?) => {
            &[$(($name, bytes!("sounds/", $name, ".ogg"))),*]
        };
    }

    pub const LIBRARY: &[(&str, &[u8])] = sounds![
        "character/jump",
        "character/land",
        "character/land-heavy",
        "character/fall-wind",
        "character/swim-stroke",
        "footstep/default-1",
        "footstep/default-2",
        "footstep/default-3",
        "footstep/default-4",
        "footstep/stone-1",
        "footstep/stone-2",
        "footstep/stone-3",
        "footstep/stone-4",
        "footstep/wood-1",
        "footstep/wood-2",
        "footstep/wood-3",
        "footstep/wood-4",
        "footstep/metal-1",
        "footstep/metal-2",
        "footstep/metal-3",
        "footstep/metal-4",
        "footstep/grass-1",
        "footstep/grass-2",
        "footstep/grass-3",
        "footstep/grass-4",
        "footstep/gravel-1",
        "footstep/gravel-2",
        "footstep/gravel-3",
        "footstep/gravel-4",
        "footstep/sand-1",
        "footstep/sand-2",
        "footstep/sand-3",
        "footstep/sand-4",
        "footstep/snow-1",
        "footstep/snow-2",
        "footstep/snow-3",
        "footstep/snow-4",
        "footstep/ice-1",
        "footstep/ice-2",
        "footstep/ice-3",
        "footstep/ice-4",
        "footstep/carpet-1",
        "footstep/carpet-2",
        "footstep/carpet-3",
        "footstep/carpet-4",
        "impact/water",
        "water/fall",
        "water/river",
        "water/shore",
    ];

    pub struct Pack {
        pub directory: &'static str,
        pub ambient: &'static [&'static str],
    }

    pub const PACKS: &[Pack] = &[
        Pack {
            directory: "character",
            ambient: &[],
        },
        Pack {
            directory: "footstep",
            ambient: &[],
        },
        Pack {
            directory: "impact",
            ambient: &[],
        },
        Pack {
            directory: "water",
            ambient: &[],
        },
    ];

    pub fn pack_of(name: &str) -> Option<&'static Pack> {
        let (directory, cue) = name.split_once('/')?;
        if cue.is_empty() {
            return None;
        }
        PACKS.iter().find(|pack| pack.directory == directory)
    }

    pub fn is_positional(name: &str) -> bool {
        match pack_of(name) {
            Some(pack) => {
                let cue = name.split_once('/').map_or(name, |(_, cue)| cue);
                !pack.ambient.contains(&cue)
            }
            None => true,
        }
    }

    pub fn cues_in(pack: &Pack) -> impl Iterator<Item = (&'static str, &'static [u8])> + '_ {
        let directory = pack.directory;
        LIBRARY.iter().copied().filter(move |(name, _)| {
            name.split_once('/')
                .is_some_and(|(owner, _)| owner == directory)
        })
    }

    pub fn lookup(name: &str) -> Option<(&'static str, &'static [u8])> {
        LIBRARY
            .iter()
            .copied()
            .find(|(candidate, _)| *candidate == name)
    }
}

pub mod icons {
    macro_rules! icons {
        ($($name:literal),* $(,)?) => {
            &[$(($name, text!("icons/", $name, ".svg"))),*]
        };
    }

    pub const VECTOR_SOURCES: &[(&str, &str)] = icons![
        "chat",
        "people",
        "send",
        "close",
        "gear",
        "camera",
        "gallery",
        "recording",
        "audio",
        "voice",
        "graphics",
        "chevron",
        "chevron-down",
        "reset",
        "menu",
        "plus",
        "minus",
        "home",
        "person",
        "person-add",
        "flag",
        "warning",
        "info",
        "error",
        "success",
        "check",
        "spinner",
        "search",
        "screenshot",
        "video",
        "leave",
        "download",
        "cloud-download",
        "fullscreen",
        "tree",
        "folder",
        "box",
        "code",
        "mark-top",
        "mark-left",
        "mark-right",
        "arrow-left",
        "window-minimize",
        "window-maximize",
        "window-restore",
        "panel-left",
        "bell",
        "bell-slash",
        "play",
        "stop",
        "arrow-move",
        "arrow-rotate",
        "arrow-resize",
        "cursor",
        "clipboard",
        "copy",
        "cut",
        "duplicate",
        "toolbox",
        "material",
        "palette",
        "group",
        "ungroup",
        "anchor",
        "undo",
        "redo",
        "trash",
        "save",
        "lock",
        "light",
        "terrain",
        "grid",
        "magnet",
        "collision",
        "target",
        "sparkle",
        "keyboard",
        "chevron-left",
        "chevron-up",
        "shared",
        "link",
        "pause",
        "skip-start",
        "skip-end",
        "step-back",
        "step-forward",
        "key",
        "key-add",
        "loop",
        "mirror",
        "autokey",
        "timeline",
        "ik",
        "onion",
        "rig",
        "mute",
        "clock",
        "combine",
        "filter",
        "arrow-down",
        "arrow-up",
        "jump",
        "device-mobile",
        "device-tablet",
        "usb",
        "wifi",
        "battery",
        "gauge",
        "spot-light",
        "panel-light",
        "decal",
        "probe",
        "probe-grid",
        "fog",
        // Simple Icons (CC0).
        "brand/discord",
        "brand/fluxer",
        // Phosphor duotone icons (MIT, see icons/class/LICENSE) and Studio composites.
        // BEGIN class icons (generated)
        "class/airplane-tilt",
        "class/aperture",
        "class/app-window",
        "class/archive",
        "class/arrow-arc-right",
        "class/arrow-bend-up-right",
        "class/arrow-clockwise",
        "class/arrow-counter-clockwise",
        "class/arrow-right",
        "class/arrow-u-down-left",
        "class/arrow-up-right",
        "class/arrows-clockwise",
        "class/arrows-horizontal",
        "class/arrows-in-line-horizontal",
        "class/arrows-in-line-vertical",
        "class/arrows-in-simple",
        "class/arrows-left-right",
        "class/arrows-out",
        "class/arrows-out-cardinal",
        "class/arrows-out-simple",
        "class/atom",
        "class/barbell",
        "class/bell-simple-ringing",
        "class/bezier-curve",
        "class/bone",
        "class/bookmark-simple",
        "class/bounding-box",
        "class/bowling-ball",
        "class/brackets-angle",
        "class/brackets-curly",
        "class/bridge",
        "class/broadcast",
        "class/browser",
        "class/bug",
        "class/camera-rotate",
        "class/cards",
        "class/cell-signal-full",
        "class/chart-bar",
        "class/chart-line",
        "class/chat-centered",
        "class/chat-centered-text",
        "class/chats",
        "class/checkerboard",
        "class/circle-dashed",
        "class/circle-half",
        "class/circle-half-tilt",
        "class/circles-three",
        "class/client",
        "class/clock",
        "class/clock-counter-clockwise",
        "class/cloud",
        "class/cloud-fog",
        "class/cloud-sun",
        "class/code",
        "class/code-root",
        "class/compass",
        "class/copy",
        "class/core-gui",
        "class/corners-in",
        "class/corners-out",
        "class/crop",
        "class/crosshair",
        "class/crosshair-simple",
        "class/cube",
        "class/cube-focus",
        "class/cube-transparent",
        "class/cursor-click",
        "class/cylinder",
        "class/desktop-tower",
        "class/diamond",
        "class/disc",
        "class/door-open",
        "class/dots-nine",
        "class/drop",
        "class/drop-half",
        "class/drop-half-bottom",
        "class/engine",
        "class/equalizer",
        "class/eye",
        "class/eyeglasses",
        "class/eyes",
        "class/faders",
        "class/fast-forward",
        "class/file",
        "class/file-code",
        "class/files",
        "class/film-slate",
        "class/film-strip",
        "class/fire",
        "class/fire-simple",
        "class/flag",
        "class/flag-pennant",
        "class/flashlight",
        "class/flask",
        "class/flow-arrow",
        "class/folder",
        "class/footprints",
        "class/frame-corners",
        "class/funnel",
        "class/game-controller",
        "class/gauge",
        "class/gear",
        "class/gear-six",
        "class/ghost",
        "class/globe",
        "class/globe-hemisphere-west",
        "class/globe-simple",
        "class/gradient",
        "class/graph",
        "class/graphics-card",
        "class/grid-four",
        "class/grid-nine",
        "class/hammer",
        "class/hand-palm",
        "class/hand-pointing",
        "class/hand-tap",
        "class/hard-drives",
        "class/hash",
        "class/heartbeat",
        "class/highlighter",
        "class/identification-card",
        "class/image",
        "class/image-square",
        "class/images",
        "class/infinity",
        "class/intersect",
        "class/joystick",
        "class/keyboard",
        "class/ladder",
        "class/ladder-simple",
        "class/lamp",
        "class/lamp-pendant",
        "class/layout",
        "class/lego",
        "class/lightbulb",
        "class/lightbulb-filament",
        "class/lightning",
        "class/line-segment",
        "class/line-segments",
        "class/link-simple",
        "class/list",
        "class/list-bullets",
        "class/magic-wand",
        "class/magnet",
        "class/magnifying-glass",
        "class/map-pin-area",
        "class/map-trifold",
        "class/medal",
        "class/model",
        "class/monitor",
        "class/moon-stars",
        "class/mountains",
        "class/mouse",
        "class/mouse-simple",
        "class/music-note",
        "class/music-note-simple",
        "class/music-notes",
        "class/navigation-arrow",
        "class/network",
        "class/package",
        "class/paint-brush-broad",
        "class/paint-bucket",
        "class/paint-roller",
        "class/palette",
        "class/panorama",
        "class/parachute",
        "class/path",
        "class/pen-nib",
        "class/person-arms-spread",
        "class/person-simple",
        "class/person-simple-circle",
        "class/person-simple-hike",
        "class/person-simple-run",
        "class/person-simple-swim",
        "class/person-simple-tai-chi",
        "class/person-simple-walk",
        "class/picture-in-picture",
        "class/pipe",
        "class/planet",
        "class/plant",
        "class/play-circle",
        "class/player-template",
        "class/plugs-connected",
        "class/polygon",
        "class/prohibit",
        "class/projector-screen",
        "class/pulse",
        "class/puzzle-piece",
        "class/radio-button",
        "class/rainbow",
        "class/rainbow-cloud",
        "class/rectangle-dashed",
        "class/repeat",
        "class/resize",
        "class/road-horizon",
        "class/rocket",
        "class/rocket-launch",
        "class/ruler",
        "class/scan",
        "class/scribble",
        "class/scroll",
        "class/selection",
        "class/selection-all",
        "class/selection-foreground",
        "class/selection-inverse",
        "class/selection-plus",
        "class/server",
        "class/shapes",
        "class/shared",
        "class/shield",
        "class/shield-check",
        "class/shooting-star",
        "class/sliders-horizontal",
        "class/sneaker-move",
        "class/snowflake",
        "class/sparkle",
        "class/speaker-high",
        "class/sphere",
        "class/spiral",
        "class/square",
        "class/square-half",
        "class/square-half-bottom",
        "class/squares-four",
        "class/stack",
        "class/stack-simple",
        "class/star-four",
        "class/sticker",
        "class/subtract",
        "class/sun",
        "class/sun-dim",
        "class/sun-horizon",
        "class/swap",
        "class/swatches",
        "class/table",
        "class/tag",
        "class/target",
        "class/test-tube",
        "class/text-aa",
        "class/text-h",
        "class/text-t",
        "class/textbox",
        "class/timer",
        "class/toggle-left",
        "class/toggle-right",
        "class/toolbox",
        "class/translate",
        "class/trash",
        "class/tree-evergreen",
        "class/tree-structure",
        "class/unite",
        "class/user",
        "class/user-focus",
        "class/users",
        "class/users-four",
        "class/users-three",
        "class/vault",
        "class/vibrate",
        "class/video",
        "class/video-camera",
        "class/virtual-reality",
        "class/warning-circle",
        "class/warning-octagon",
        "class/wave-sawtooth",
        "class/wave-sine",
        "class/wave-square",
        "class/wave-triangle",
        "class/waveform",
        "class/waves",
        "class/wind",
        // END class icons
        "bake",
        "book",
        "broom",
        "collapse",
        "drop",
        "edit",
        "export",
        "focus",
        "import",
        "layout",
        "mesh",
        "perspective",
        "pin",
        "rename",
        "select-all",
        "sliders",
        "sync",
        "terminal",
        "panel-bottom",
        "open-external",
        "terrain/add",
        "terrain/subtract",
        "terrain/grow",
        "terrain/smooth",
        "terrain/flatten",
        "terrain/sculpt",
        "terrain/generate",
        "terrain/hill",
        "terrain/ridge",
        "terrain/mesa",
        "terrain/crater",
        "class/wedge",
        "class/corner-wedge",
        "class/ramp",
        "class/prism",
        "class/pyramid",
        "class/cracked-block",
        "class/curve-terrain",
        "class/terrain-stamp",
        "class/landform",
        "class/fog-layer",
        "class/lightmap",
        "class/water",
        "class/lake",
        "class/river",
        "class/ocean",
        "more",
        "eye",
        "eye-slash",
        // BEGIN glyphs (generated by engine/dev/tools/glyphs/build.py)
        "glyph/key",
        "glyph/mouse-left",
        "glyph/mouse-right",
        "glyph/mouse-middle",
        "glyph/mouse-move",
        "glyph/mouse-wheel",
        "glyph/dpad-up",
        "glyph/dpad-down",
        "glyph/dpad-left",
        "glyph/dpad-right",
        "glyph/stick-left",
        "glyph/stick-right",
        "glyph/stick-left-press",
        "glyph/stick-right-press",
        "glyph/shoulder-left",
        "glyph/shoulder-right",
        "glyph/trigger-left",
        "glyph/trigger-right",
        "glyph/start",
        "glyph/select",
        "glyph/xbox/a",
        "glyph/xbox/b",
        "glyph/xbox/x",
        "glyph/xbox/y",
        "glyph/playstation/cross",
        "glyph/playstation/circle",
        "glyph/playstation/square",
        "glyph/playstation/triangle",
        "glyph/switch/a",
        "glyph/switch/b",
        "glyph/switch/x",
        "glyph/switch/y",
        "glyph/generic/south",
        "glyph/generic/east",
        "glyph/generic/west",
        "glyph/generic/north",
        // END glyphs
        // BEGIN folder icons (generated by engine/dev/tools/folder-icons/build.py)
        "folder/plain",
        "folder/images",
        "folder/materials",
        "folder/texture-graphs",
        "folder/audio",
        "folder/videos",
        "folder/fonts",
        "folder/lighting",
        "folder/bakes",
        "folder/baked-lighting",
        "folder/music",
        "folder/palette",
        "folder/interface",
        "folder/characters",
        "folder/animations",
        "folder/weapons",
        "folder/environment",
        "folder/nature",
        "folder/props",
        "folder/vehicles",
        "folder/effects",
        "folder/fire",
        "folder/cinematics",
        "folder/maps",
        "folder/gameplay",
        "folder/scripts",
        "folder/decals",
        "folder/favourites",
        "folder/economy",
        "folder/levels",
        "folder/power",
        "folder/sky",
        "folder/rewards",
        "folder/experiments",
        // END folder icons
        "branch",
        "merge",
        "reaction",
        "reply",
        "check-circle",
        "at",
        "crown",
        "shield",
        "sign-out",
        "devices",
        "server",
        "cloud-slash",
        "crosshair",
        "broadcast",
        "bold",
        "italic",
        "strikethrough",
        "text-format",
        "whole-word",
        "regex",
        "code-block",
        "quote",
        "list-bullets",
        "assets",
        "wrench",
        "line-numbers",
        "device-landscape",
        "view-front",
        "view-back",
        "view-left",
        "view-right",
        "view-top",
        "view-bottom",
        "class/icosahedron",
    ];
}

pub mod textures {
    pub mod display {
        pub const TONY_MC_MAPFACE: &[u8] = bytes!("textures/display/tony_mc_mapface.ktx2");
        pub const WARM_FILM: &[u8] = bytes!("textures/display/warm-film.cube");
        pub const TEAL_ORANGE: &[u8] = bytes!("textures/display/teal-orange.cube");
    }

    pub mod lighting {
        pub const LTC: &[u8] = bytes!("textures/lighting/ltc.ktx2");
        pub const IES_DOWNLIGHT: &[u8] = bytes!("textures/lighting/ies/downlight.ies");
        pub const IES_SPOT_NARROW: &[u8] = bytes!("textures/lighting/ies/spot-narrow.ies");
        pub const IES_BOLLARD: &[u8] = bytes!("textures/lighting/ies/bollard.ies");
        pub const IES_SCONCE: &[u8] = bytes!("textures/lighting/ies/sconce.ies");
        pub const IES_WALL_WASH: &[u8] = bytes!("textures/lighting/ies/wall-wash.ies");
        pub const COOKIE_WINDOW: &[u8] = bytes!("textures/lighting/cookies/window.png");
        pub const COOKIE_BLINDS: &[u8] = bytes!("textures/lighting/cookies/blinds.png");
        pub const COOKIE_LEAVES: &[u8] = bytes!("textures/lighting/cookies/leaves.png");
    }

    pub mod decals {
        pub const PUDDLE: &[u8] = bytes!("textures/decals/puddle.png");
        pub const PUDDLE_NORMAL: &[u8] = bytes!("textures/decals/puddle-normal.png");
        pub const PUDDLE_SURFACE: &[u8] = bytes!("textures/decals/puddle-surface.png");
        pub const CRACKS: &[u8] = bytes!("textures/decals/cracks.png");
        pub const CRACKS_NORMAL: &[u8] = bytes!("textures/decals/cracks-normal.png");
        pub const CRACKS_SURFACE: &[u8] = bytes!("textures/decals/cracks-surface.png");
        pub const GRIME: &[u8] = bytes!("textures/decals/grime.png");
        pub const GRIME_NORMAL: &[u8] = bytes!("textures/decals/grime-normal.png");
        pub const GRIME_SURFACE: &[u8] = bytes!("textures/decals/grime-surface.png");
        pub const ARROW: &[u8] = bytes!("textures/decals/arrow.png");
        pub const ARROW_NORMAL: &[u8] = bytes!("textures/decals/arrow-normal.png");
        pub const ARROW_SURFACE: &[u8] = bytes!("textures/decals/arrow-surface.png");
        pub const TREAD_COLOR: &[u8] = bytes!("textures/decals/surfaces/tread-color.png");
        pub const TREAD_NORMAL: &[u8] = bytes!("textures/decals/surfaces/tread-normal.png");
        pub const TREAD_ROUGHNESS: &[u8] = bytes!("textures/decals/surfaces/tread-roughness.png");
        pub const TREAD_METALNESS: &[u8] = bytes!("textures/decals/surfaces/tread-metalness.png");

        pub fn builtin(source: &str) -> Option<&'static [u8]> {
            let source = source.trim();
            if let Some(name) = source.strip_prefix("astasset://decals/") {
                return Some(match name {
                    "puddle" => PUDDLE,
                    "puddle-normal" => PUDDLE_NORMAL,
                    "puddle-surface" => PUDDLE_SURFACE,
                    "cracks" => CRACKS,
                    "cracks-normal" => CRACKS_NORMAL,
                    "cracks-surface" => CRACKS_SURFACE,
                    "grime" => GRIME,
                    "grime-normal" => GRIME_NORMAL,
                    "grime-surface" => GRIME_SURFACE,
                    "arrow" => ARROW,
                    "arrow-normal" => ARROW_NORMAL,
                    "arrow-surface" => ARROW_SURFACE,
                    _ => return None,
                });
            }
            let name = source.strip_prefix("astasset://surfaces/")?;
            Some(match name {
                "tread-color" => TREAD_COLOR,
                "tread-normal" => TREAD_NORMAL,
                "tread-roughness" => TREAD_ROUGHNESS,
                "tread-metalness" => TREAD_METALNESS,
                _ => return None,
            })
        }
    }

    pub mod particles {
        pub const SHEETS: &[(&str, &[u8])] = &[
            (
                "textures/particles/explosion_main.dds",
                bytes!("textures/particles/explosion.png"),
            ),
            (
                "textures/particles/fire_main.dds",
                bytes!("textures/particles/fire.png"),
            ),
            (
                "textures/particles/smoke_main.dds",
                bytes!("textures/particles/smoke.png"),
            ),
            (
                "textures/particles/sparkles_main.dds",
                bytes!("textures/particles/sparkles.png"),
            ),
            (
                "textures/particles/glow_main.dds",
                bytes!("textures/particles/glow.png"),
            ),
            (
                "textures/particles/smoke_flipbook_main.dds",
                bytes!("textures/particles/smoke-flipbook.png"),
            ),
            (
                "textures/particles/streak_main.dds",
                bytes!("textures/particles/streak.png"),
            ),
            (
                "textures/particles/white_main.dds",
                bytes!("textures/particles/white.png"),
            ),
            (
                "textures/particles/spray_main.dds",
                bytes!("textures/particles/spray.png"),
            ),
            (
                "textures/particles/drops_main.dds",
                bytes!("textures/particles/drops.png"),
            ),
        ];

        pub fn sheet(content_path: &str) -> Option<&'static [u8]> {
            SHEETS
                .iter()
                .find(|(id, _)| *id == content_path)
                .map(|(_, bytes)| *bytes)
        }
    }
}
