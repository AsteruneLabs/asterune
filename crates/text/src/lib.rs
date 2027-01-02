#[cfg(feature = "raster")]
pub mod raster;
mod text_metrics;

pub use asterune_core_types::text::{
    CustomFont, FaceSpec, GUI_LINE_SPACING, GuiFontFace, MAX_TEXT_CHARS, SystemFace,
    TextBoxProperties, TextContent, TextProperties, TextXAlignment, TextYAlignment,
    clamp_text_index, limit_text, next_grapheme_boundary, previous_grapheme_boundary, rich_text,
};
pub use text_metrics::*;
