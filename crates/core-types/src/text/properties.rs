use super::{FaceSpec, GuiFontFace, custom_font, rich_text};

#[derive(Clone, Debug, PartialEq)]
pub struct TextBoxProperties {
    pub clear_text_on_focus: bool,
    pub multi_line: bool,
    pub text_editable: bool,
    pub focus_request: i8,
    pub cursor_position: usize,
    pub selection_start: Option<usize>,
}

impl Default for TextBoxProperties {
    fn default() -> Self {
        Self {
            clear_text_on_focus: true,
            multi_line: false,
            text_editable: true,
            focus_request: 0,
            cursor_position: 0,
            selection_start: None,
        }
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum TextXAlignment {
    Left,
    Center,
    Right,
}

impl TextXAlignment {
    pub const fn wire_value(self) -> u32 {
        match self {
            Self::Left => 0,
            Self::Right => 1,
            Self::Center => 2,
        }
    }

    pub const fn from_wire(value: u32) -> Option<Self> {
        match value {
            0 => Some(Self::Left),
            1 => Some(Self::Right),
            2 => Some(Self::Center),
            _ => None,
        }
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum TextYAlignment {
    Top,
    Center,
    Bottom,
}

impl TextYAlignment {
    pub const fn wire_value(self) -> u32 {
        match self {
            Self::Top => 0,
            Self::Center => 1,
            Self::Bottom => 2,
        }
    }

    pub const fn from_wire(value: u32) -> Option<Self> {
        match value {
            0 => Some(Self::Top),
            1 => Some(Self::Center),
            2 => Some(Self::Bottom),
            _ => None,
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct TextProperties {
    pub text: String,
    pub font_weight: u32,
    pub font_italic: bool,
    pub font_mono: bool,
    /// Set for a program's own interface, never for a game's.
    pub system_font: bool,
    pub font_size: u16,
    pub text_color: [f32; 3],
    pub text_transparency: f32,
    pub text_stroke_color: [f32; 3],
    pub text_stroke_transparency: f32,
    pub text_x_alignment: TextXAlignment,
    pub text_y_alignment: TextYAlignment,
    pub text_wrapped: bool,
    pub text_size: f32,
    pub text_scaled: bool,
    pub text_truncate: u8,
    pub rich_text: bool,
    pub line_height: f32,
    pub letter_spacing: f32,
    pub max_visible_graphemes: i32,
    pub font_face: String,
    pub placeholder: String,
    pub placeholder_color: [f32; 3],
    pub stroke_thickness: f32,
    pub scaled_size_range: [u8; 2],
}

impl TextProperties {
    pub fn face(&self) -> GuiFontFace {
        self.face_spec().face()
    }

    pub fn face_spec(&self) -> FaceSpec {
        FaceSpec {
            weight: self.font_weight,
            italic: self.font_italic,
            mono: self.font_mono,
            custom: custom_font(&self.font_face),
            system: self.system_font,
        }
    }

    pub fn rich(&self) -> Option<std::sync::Arc<rich_text::RichText>> {
        if !self.rich_text || self.text.is_empty() {
            return None;
        }
        rich_text::parse_cached(&self.text)
    }

    pub fn content(&self) -> TextContent<'_> {
        match self.rich() {
            Some(rich) => TextContent::Rich(rich),
            None => TextContent::Plain(&self.text),
        }
    }

    pub fn caret_in_content(&self, text_box: &super::TextBoxProperties) -> bool {
        !text_box.text_editable && self.rich().is_some()
    }
}

#[derive(Clone, Debug)]
pub enum TextContent<'a> {
    Plain(&'a str),
    Rich(std::sync::Arc<rich_text::RichText>),
}

impl TextContent<'_> {
    pub fn as_str(&self) -> &str {
        match self {
            TextContent::Plain(text) => text,
            TextContent::Rich(rich) => &rich.content,
        }
    }

    pub fn rich(&self) -> Option<&rich_text::RichText> {
        match self {
            TextContent::Plain(_) => None,
            TextContent::Rich(rich) => Some(rich),
        }
    }
}

pub const MAX_TEXT_CHARS: usize = 1 << 20;

pub fn limit_text(text: String) -> String {
    if text.len() <= MAX_TEXT_CHARS {
        return text;
    }
    match text.char_indices().nth(MAX_TEXT_CHARS) {
        Some((cut, _)) => text[..cut].to_owned(),
        None => text,
    }
}

impl TextProperties {
    pub fn new(text: impl Into<String>) -> Self {
        Self {
            text: text.into(),
            font_weight: 400,
            font_italic: false,
            font_mono: false,
            system_font: false,
            font_size: 8,
            text_color: [0.0; 3],
            text_transparency: 0.0,
            text_stroke_color: [0.0; 3],
            text_stroke_transparency: 1.0,
            text_x_alignment: TextXAlignment::Center,
            text_y_alignment: TextYAlignment::Center,
            text_wrapped: false,
            text_size: 8.0,
            text_scaled: false,
            text_truncate: 0,
            rich_text: false,
            line_height: 1.0,
            letter_spacing: 0.0,
            max_visible_graphemes: -1,
            font_face: String::new(),
            placeholder: String::new(),
            placeholder_color: [178.0 / 255.0; 3],
            stroke_thickness: 1.0,
            scaled_size_range: [1, 100],
        }
    }
}
