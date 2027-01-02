use std::sync::LazyLock;

mod face;
mod headless;
mod properties;
pub mod rich_text;

pub use face::{GuiFontFace, SystemFace};
pub use properties::{
    MAX_TEXT_CHARS, TextBoxProperties, TextContent, TextProperties, TextXAlignment, TextYAlignment,
    limit_text,
};
use rich_text::RichStyle;

pub const GUI_LINE_SPACING: f32 = 1.3;

#[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
pub struct CustomFont(u8);

impl CustomFont {
    #[doc(hidden)]
    pub const fn from_slot(slot: u8) -> Self {
        Self(slot)
    }

    pub fn index(self) -> usize {
        usize::from(self.0)
    }

    pub fn bytes(self) -> &'static [u8] {
        (backend().font_bytes)(GuiFontFace::Custom(self))
    }

    pub fn source(self) -> String {
        (backend().custom_font_source)(self)
    }

    pub fn weight(self) -> u32 {
        (backend().custom_font_weight)(self)
    }
}

#[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
pub struct FaceSpec {
    pub weight: u32,
    pub italic: bool,
    pub mono: bool,
    pub custom: Option<CustomFont>,
    /// Take the operating system's fonts in place of the bundled ones.
    pub system: bool,
}

impl FaceSpec {
    pub fn face(self) -> GuiFontFace {
        match self.custom {
            Some(font) if !self.mono => GuiFontFace::Custom(font),
            _ => self.family(GuiFontFace::resolve(self.weight, self.italic, self.mono)),
        }
    }

    fn family(self, face: GuiFontFace) -> GuiFontFace {
        if self.system { face.on_system() } else { face }
    }

    pub fn with(self, style: &RichStyle) -> GuiFontFace {
        let mono = style.mono.unwrap_or(self.mono);
        match self.custom {
            Some(font) if !mono => GuiFontFace::Custom(font),
            _ => self.family(GuiFontFace::resolve(
                style.weight.unwrap_or(self.weight),
                style.italic.unwrap_or(self.italic),
                mono,
            )),
        }
    }
}

#[doc(hidden)]
pub struct TextBackend {
    pub measure_properties: fn(&TextProperties, f32) -> [f32; 2],
    pub measure_text_face: fn(&str, f32, f32, GuiFontFace) -> [f32; 2],
    pub grapheme_prefix: fn(&str, usize) -> usize,
    pub previous_grapheme_boundary: fn(&str, usize) -> usize,
    pub next_grapheme_boundary: fn(&str, usize) -> usize,
    pub custom_font: fn(&str) -> Option<CustomFont>,
    pub system_font_start: usize,
    pub custom_font_start: usize,
    pub custom_font_source: fn(CustomFont) -> String,
    pub custom_font_weight: fn(CustomFont) -> u32,
    pub font_bytes: fn(GuiFontFace) -> &'static [u8],
    pub font_generation: fn() -> u64,
}

inventory::collect!(TextBackend);

static HEADLESS: TextBackend = TextBackend {
    measure_properties: headless::measure_properties,
    measure_text_face: headless::measure_text_face,
    grapheme_prefix: headless::grapheme_prefix,
    previous_grapheme_boundary: headless::previous_grapheme_boundary,
    next_grapheme_boundary: headless::next_grapheme_boundary,
    custom_font: |_| None,
    system_font_start: GuiFontFace::ALL.len(),
    custom_font_start: GuiFontFace::ALL.len() * 2,
    custom_font_source: |_| String::new(),
    custom_font_weight: |_| 400,
    font_bytes: |_| &[],
    font_generation: || 0,
};

fn backend() -> &'static TextBackend {
    static BACKEND: LazyLock<&TextBackend> = LazyLock::new(|| {
        inventory::iter::<TextBackend>
            .into_iter()
            .next()
            .unwrap_or(&HEADLESS)
    });
    &BACKEND
}

pub fn custom_font(source: &str) -> Option<CustomFont> {
    (backend().custom_font)(source)
}

/// Grows each time text has to be measured again because other fonts are in use.
pub fn font_generation() -> u64 {
    (backend().font_generation)()
}

pub fn measure_properties(text: &TextProperties, max_width: f32) -> [f32; 2] {
    (backend().measure_properties)(text, max_width)
}

pub fn measure_text(text: &str, font_size: f32, max_width: f32) -> [f32; 2] {
    measure_text_face(text, font_size, max_width, GuiFontFace::DEFAULT)
}

pub fn measure_text_weight(
    text: &str,
    font_size: f32,
    max_width: f32,
    weight: u32,
    italic: bool,
) -> [f32; 2] {
    measure_text_face(
        text,
        font_size,
        max_width,
        GuiFontFace::from_weight(weight, italic),
    )
}

pub fn measure_text_face(
    text: &str,
    font_size: f32,
    max_width: f32,
    face: GuiFontFace,
) -> [f32; 2] {
    (backend().measure_text_face)(text, font_size, max_width, face)
}

pub fn grapheme_prefix(text: &str, count: usize) -> usize {
    (backend().grapheme_prefix)(text, count)
}

pub fn previous_grapheme_boundary(text: &str, index: usize) -> usize {
    (backend().previous_grapheme_boundary)(text, clamp_text_index(text, index))
}

pub fn next_grapheme_boundary(text: &str, index: usize) -> usize {
    (backend().next_grapheme_boundary)(text, clamp_text_index(text, index))
}

pub fn clamp_text_index(text: &str, index: usize) -> usize {
    let mut index = index.min(text.len());
    while index > 0 && !text.is_char_boundary(index) {
        index -= 1;
    }
    index
}
