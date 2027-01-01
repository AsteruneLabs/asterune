use super::{GUI_LINE_SPACING, GuiFontFace, TextProperties};

pub fn grapheme_prefix(text: &str, count: usize) -> usize {
    text.char_indices()
        .nth(count)
        .map_or(text.len(), |(at, _)| at)
}

pub fn measure_text_face(
    text: &str,
    font_size: f32,
    max_width: f32,
    _face: GuiFontFace,
) -> [f32; 2] {
    let em = font_size.max(0.0) * 0.5;
    let line = font_size.max(0.0) * GUI_LINE_SPACING;
    let wrap = (max_width.is_finite() && max_width > 0.0).then_some(max_width);
    let (mut width, mut lines) = (0.0f32, 0usize);
    for row in text.split('\n') {
        let full = row.chars().count() as f32 * em;
        match wrap {
            Some(limit) if full > limit && em > 0.0 => {
                let per_line = (limit / em).floor().max(1.0);
                lines += (row.chars().count() as f32 / per_line).ceil() as usize;
                width = width.max(per_line * em);
            }
            _ => {
                lines += 1;
                width = width.max(full);
            }
        }
    }
    [width.ceil(), (lines as f32 * line).ceil()]
}

pub fn measure_properties(text: &TextProperties, max_width: f32) -> [f32; 2] {
    let limit = usize::try_from(text.max_visible_graphemes).ok();
    let shown = limit.map_or(text.text.len(), |count| grapheme_prefix(&text.text, count));
    measure_text_face(&text.text[..shown], text.text_size, max_width, text.face())
}

pub fn previous_grapheme_boundary(text: &str, index: usize) -> usize {
    text[..index]
        .char_indices()
        .next_back()
        .map_or(0, |(at, _)| at)
}

pub fn next_grapheme_boundary(text: &str, index: usize) -> usize {
    text[index..]
        .chars()
        .next()
        .map_or(index, |character| index + character.len_utf8())
}
