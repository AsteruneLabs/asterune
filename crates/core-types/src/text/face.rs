use super::CustomFont;

#[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
pub enum GuiFontFace {
    Light,
    Regular,
    Medium,
    SemiBold,
    Bold,
    Italic,
    Mono,
    MonoSemiBold,
    MonoItalic,
    System(SystemFace),
    Custom(CustomFont),
}

/// The operating system's counterpart of a bundled face.
#[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
pub struct SystemFace(u8);

impl SystemFace {
    pub fn index(self) -> usize {
        usize::from(self.0)
    }

    pub fn bundled(self) -> GuiFontFace {
        GuiFontFace::ALL[self.index()]
    }
}

impl GuiFontFace {
    pub fn index(self) -> usize {
        match self {
            GuiFontFace::Light => 0,
            GuiFontFace::Regular => 1,
            GuiFontFace::Medium => 2,
            GuiFontFace::SemiBold => 3,
            GuiFontFace::Bold => 4,
            GuiFontFace::Italic => 5,
            GuiFontFace::Mono => 6,
            GuiFontFace::MonoSemiBold => 7,
            GuiFontFace::MonoItalic => 8,
            GuiFontFace::System(face) => super::backend().system_font_start + face.index(),
            GuiFontFace::Custom(font) => super::backend().custom_font_start + font.index(),
        }
    }

    pub fn bytes(self) -> &'static [u8] {
        (super::backend().font_bytes)(self)
    }

    pub const ALL: [GuiFontFace; 9] = [
        GuiFontFace::Light,
        GuiFontFace::Regular,
        GuiFontFace::Medium,
        GuiFontFace::SemiBold,
        GuiFontFace::Bold,
        GuiFontFace::Italic,
        GuiFontFace::Mono,
        GuiFontFace::MonoSemiBold,
        GuiFontFace::MonoItalic,
    ];

    pub const DEFAULT: GuiFontFace = GuiFontFace::Regular;

    pub fn monospaced(self) -> bool {
        match self {
            GuiFontFace::System(face) => face.bundled().monospaced(),
            _ => matches!(
                self,
                GuiFontFace::Mono | GuiFontFace::MonoSemiBold | GuiFontFace::MonoItalic
            ),
        }
    }

    pub fn on_system(self) -> GuiFontFace {
        match self {
            GuiFontFace::System(_) | GuiFontFace::Custom(_) => self,
            bundled => GuiFontFace::System(SystemFace(bundled.index() as u8)),
        }
    }

    pub fn resolve(weight: u32, italic: bool, mono: bool) -> GuiFontFace {
        if !mono {
            return GuiFontFace::from_weight(weight, italic);
        }
        if italic {
            GuiFontFace::MonoItalic
        } else if weight >= 550 {
            GuiFontFace::MonoSemiBold
        } else {
            GuiFontFace::Mono
        }
    }

    pub fn weight(self) -> u32 {
        match self {
            GuiFontFace::Light => 300,
            GuiFontFace::Medium => 500,
            GuiFontFace::SemiBold | GuiFontFace::MonoSemiBold => 600,
            GuiFontFace::Bold => 700,
            GuiFontFace::Regular
            | GuiFontFace::Italic
            | GuiFontFace::Mono
            | GuiFontFace::MonoItalic => 400,
            GuiFontFace::System(face) => face.bundled().weight(),
            GuiFontFace::Custom(font) => font.weight(),
        }
    }

    pub fn from_weight(weight: u32, italic: bool) -> GuiFontFace {
        if italic {
            return GuiFontFace::Italic;
        }
        match weight {
            0..=349 => GuiFontFace::Light,
            350..=449 => GuiFontFace::Regular,
            450..=549 => GuiFontFace::Medium,
            550..=649 => GuiFontFace::SemiBold,
            _ => GuiFontFace::Bold,
        }
    }

    pub fn from_font_wire(value: u32) -> (u32, bool, bool) {
        match value {
            2 | 4 | 13 | 19 | 20 => (700, false, false),
            3 => (400, false, true),
            5 => (300, false, false),
            6 => (400, true, false),
            9 | 12 | 21 => (500, false, false),
            16 | 18 => (600, false, false),
            _ => (400, false, false),
        }
    }
}
