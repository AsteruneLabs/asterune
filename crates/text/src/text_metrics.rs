mod custom;
mod faces;
mod fallback;
mod layout;
mod shape;
mod system;

pub use custom::{
    BUILTIN_SCHEME as BUILTIN_FONT_SCHEME, MAX_CUSTOM_FONTS, builtin_fonts,
    check as custom_font_check, custom_font, custom_font_error,
};
#[cfg(target_family = "wasm")]
pub use fallback::page as page_fonts;
pub use fallback::{
    FallbackScript, FontId, HanRegion, fallback_font, fallback_generation, han_region,
    set_han_region,
};
pub use layout::{
    Faces, PositionedGlyph, TextLayout, TextLine, TextStyle, advance_between,
    caret_advance_between, grapheme_prefix, gui_line_step, index_at_advance_between,
    layout_rich_text, layout_text, layout_with_faces, line_ranges, round_font_size,
    selection_between,
};
pub use system::{FontFile, set_system_fonts};

use crate::{GUI_LINE_SPACING, GuiFontFace, TextProperties};

pub(super) fn font_bytes(face: GuiFontFace) -> &'static [u8] {
    match face {
        GuiFontFace::Light => include_bytes!("../assets/fonts/IBMPlexSans-Light.ttf"),
        GuiFontFace::Regular => include_bytes!("../assets/fonts/IBMPlexSans-Regular.ttf"),
        GuiFontFace::Medium => include_bytes!("../assets/fonts/IBMPlexSans-Medium.ttf"),
        GuiFontFace::SemiBold => include_bytes!("../assets/fonts/IBMPlexSans-SemiBold.ttf"),
        GuiFontFace::Bold => include_bytes!("../assets/fonts/IBMPlexSans-Bold.ttf"),
        GuiFontFace::Italic => include_bytes!("../assets/fonts/IBMPlexSans-Italic.ttf"),
        GuiFontFace::Mono => include_bytes!("../assets/fonts/IBMPlexMono-Regular.ttf"),
        GuiFontFace::MonoSemiBold => {
            include_bytes!("../assets/fonts/IBMPlexMono-SemiBold.ttf")
        }
        GuiFontFace::MonoItalic => include_bytes!("../assets/fonts/IBMPlexMono-Italic.ttf"),
        GuiFontFace::System(face) => font_bytes(face.bundled()),
        GuiFontFace::Custom(font) => custom::bytes(font),
    }
}

pub fn gui_line_box(face: GuiFontFace, font_size: f32) -> f32 {
    faces::face_data(face).line_box(f32::from(round_font_size(font_size)))
}

pub fn face_covers(face: GuiFontFace, text: &str) -> bool {
    let data = faces::face_data(face);
    text.chars()
        .filter(|c| !c.is_whitespace() && !c.is_control())
        .all(|c| {
            data.covers(c)
                || fallback::Writing::of(c).is_some_and(|writing| {
                    writing
                        .scripts(han_region().script())
                        .iter()
                        .map(|script| fallback_font(*script, face))
                        .any(|font| !font.is_here() || faces::font_data(font).covers(c))
                })
                || is_format_mark(c)
        })
}

fn is_format_mark(character: char) -> bool {
    matches!(
        character,
        '\u{200B}'..='\u{200F}' | '\u{202A}'..='\u{202E}' | '\u{2060}'..='\u{2069}' | '\u{061C}' | '\u{FEFF}'
    )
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
    measure_text_tracked(text, font_size, max_width, face, 0.0, 1.0)
}

pub fn measure_text_tracked(
    text: &str,
    font_size: f32,
    max_width: f32,
    face: GuiFontFace,
    letter_spacing: f32,
    line_height: f32,
) -> [f32; 2] {
    let style = TextStyle::from_face(face, font_size).with_tracking(letter_spacing, line_height);
    measure_style(text, style, max_width)
}

pub fn line_advance_width(
    text: &str,
    font_size: f32,
    face: GuiFontFace,
    letter_spacing: f32,
) -> f32 {
    let characters: Vec<char> = text.chars().collect();
    layout::measure_characters(
        &characters,
        TextStyle::from_face(face, font_size).with_tracking(letter_spacing, 1.0),
    )
}

pub fn index_at_advance(
    text: &str,
    x: f32,
    font_size: f32,
    face: GuiFontFace,
    letter_spacing: f32,
) -> usize {
    if x <= 0.0 || text.is_empty() {
        return 0;
    }
    let mut best = 0usize;
    let mut best_distance = x.abs();
    for (index, _) in text.char_indices().skip(1) {
        let advance = line_advance_width(&text[..index], font_size, face, letter_spacing);
        let distance = (advance - x).abs();
        if distance < best_distance {
            best_distance = distance;
            best = index;
        }
        if advance > x {
            return best;
        }
    }
    let full = line_advance_width(text, font_size, face, letter_spacing);
    if (full - x).abs() < best_distance {
        return text.len();
    }
    best
}

pub fn scaled_text_size(
    text: &str,
    weight: u32,
    italic: bool,
    width: f32,
    height: f32,
    wrapped: bool,
) -> f32 {
    const MAX: f32 = 100.0;
    if text.is_empty() || width <= 0.0 || height <= 0.0 {
        return 1.0;
    }
    let unwrapped = measure_text_weight(text, MAX, f32::INFINITY, weight, italic);
    let ratio = (width / unwrapped[0].max(0.001)).min(height / unwrapped[1].max(0.001));
    let estimate = (MAX * ratio).clamp(1.0, MAX);
    if !wrapped {
        return estimate.floor().max(1.0);
    }
    let mut size = estimate.floor().max(1.0);
    for _ in 0..3 {
        let bounds = measure_text_weight(text, size, width, weight, italic);
        if bounds[0] <= width && bounds[1] <= height {
            return size;
        }
        let shrink = (height / bounds[1].max(0.001)).min(0.9);
        let next = (size * shrink).floor().max(1.0);
        if next >= size {
            return (size - 1.0).max(1.0);
        }
        size = next;
    }
    size
}

pub fn measure_properties(text: &TextProperties, max_width: f32) -> [f32; 2] {
    let style = TextStyle::from_face(text.face(), text.text_size)
        .with_tracking(text.letter_spacing, text.line_height);
    let limit = usize::try_from(text.max_visible_graphemes).ok();
    let visible =
        |content: &str| limit.map_or(content.len(), |count| grapheme_prefix(content, count));
    if !text.rich_text || text.text.is_empty() {
        return measure_style(&text.text[..visible(&text.text)], style, max_width);
    }
    let spec = text.face_spec();
    let rich_flags =
        (spec.weight << 3) | (u32::from(spec.italic) << 2) | (u32::from(spec.mono) << 1) | 1;
    let key = MeasureKey {
        text_hash: hash_text(&text.text),
        style,
        max_width: max_width.to_bits(),
        fallbacks: fallback_generation(),
        limit: text.max_visible_graphemes.max(-1),
        rich_flags,
    };
    if let Some(size) = measure_cache_get(&key, &text.text) {
        return size;
    }
    let Some(rich) = text.rich() else {
        let size = measure_style(&text.text[..visible(&text.text)], style, max_width);
        measure_cache_put(key, &text.text, size);
        return size;
    };
    let shown = visible(&rich.content);
    if !rich.changes_faces() {
        let size = measure_style(&rich.content[..shown], style, max_width);
        measure_cache_put(key, &text.text, size);
        return size;
    }
    let wrap = (max_width.is_finite() && max_width > 0.0).then_some(max_width);
    let bounds = layout_with_faces(
        &rich.content[..shown],
        style,
        Faces::Rich { spec, rich: &rich },
        wrap,
    )
    .bounds;
    let size = [bounds[0].ceil(), bounds[1].ceil()];
    measure_cache_put(key, &text.text, size);
    size
}

fn measure_style(text: &str, style: TextStyle, max_width: f32) -> [f32; 2] {
    let key = MeasureKey {
        text_hash: hash_text(text),
        style,
        max_width: max_width.to_bits(),
        fallbacks: fallback_generation(),
        limit: -1,
        rich_flags: 0,
    };
    if let Some(size) = measure_cache_get(&key, text) {
        return size;
    }
    let wrap = (max_width.is_finite() && max_width > 0.0).then_some(max_width);
    let bounds = layout_text(text, style, wrap).bounds;
    let size = [bounds[0].ceil(), bounds[1].ceil()];
    measure_cache_put(key, text, size);
    size
}

#[derive(Clone, Copy, Eq, Hash, PartialEq)]
struct MeasureKey {
    text_hash: u64,
    style: TextStyle,
    max_width: u32,
    fallbacks: u64,
    limit: i32,
    rich_flags: u32,
}

const MEASURE_CACHE_LIMIT: usize = 4096;

thread_local! {
    static MEASURE_CACHE: std::cell::RefCell<rustc_hash::FxHashMap<MeasureKey, (String, [f32; 2])>> =
        std::cell::RefCell::new(rustc_hash::FxHashMap::default());
}

fn hash_text(text: &str) -> u64 {
    use std::hash::{Hash, Hasher};
    let mut hasher = rustc_hash::FxHasher::default();
    text.hash(&mut hasher);
    hasher.finish()
}

fn measure_cache_get(key: &MeasureKey, text: &str) -> Option<[f32; 2]> {
    MEASURE_CACHE.with(|cache| {
        cache
            .borrow()
            .get(key)
            .filter(|(cached, _)| cached == text)
            .map(|(_, size)| *size)
    })
}

fn measure_cache_put(key: MeasureKey, text: &str, size: [f32; 2]) {
    MEASURE_CACHE.with(|cache| {
        let mut cache = cache.borrow_mut();
        if cache.len() >= MEASURE_CACHE_LIMIT {
            cache.clear();
        }
        cache.insert(key, (text.to_owned(), size));
    });
}

pub const ELLIPSIS: char = '\u{2026}';

pub fn truncate_text(
    text: &str,
    font_size: f32,
    max_width: f32,
    face: GuiFontFace,
    whole_words: bool,
) -> Option<String> {
    if max_width <= 0.0 || text.is_empty() {
        return None;
    }
    let measure = |candidate: &str| measure_text_face(candidate, font_size, 0.0, face)[0];
    if measure(text) <= max_width {
        return None;
    }
    let ellipsis = ELLIPSIS.to_string();
    if measure(&ellipsis) > max_width {
        return Some(String::new());
    }

    let boundaries: Vec<usize> = text
        .char_indices()
        .map(|(index, _)| index)
        .chain(std::iter::once(text.len()))
        .collect();
    let mut low = 0usize;
    let mut high = boundaries.len() - 1;
    while low < high {
        let mid = (low + high).div_ceil(2);
        let candidate = format!("{}{ellipsis}", &text[..boundaries[mid]]);
        if measure(&candidate) <= max_width {
            low = mid;
        } else {
            high = mid - 1;
        }
    }
    let mut cut = boundaries[low];
    if whole_words && cut > 0 {
        let head = &text[..cut];
        if !head.ends_with(char::is_whitespace)
            && let Some(space) = head.rfind(char::is_whitespace)
            && space as f32 > cut as f32 * 0.5
        {
            cut = space;
        }
    }
    Some(format!("{}{ellipsis}", text[..cut].trim_end()))
}

#[cfg(test)]
mod tests;

#[cfg(test)]
mod mono_tests {
    use super::*;
    use crate::FaceSpec;

    #[test]
    fn truncated_mono_text_fits() {
        let cell = line_advance_width("M", 14.0, GuiFontFace::Mono, 0.0);
        let room = cell * 7.5;
        assert_eq!(
            truncate_text("illicitly", 14.0, room, GuiFontFace::Mono, false).as_deref(),
            Some("illici\u{2026}")
        );
    }

    #[test]
    fn mono_glyphs_have_equal_width() {
        let advance = |text: &str| line_advance_width(text, 14.0, GuiFontFace::Mono, 0.0);
        let cell = advance("M");
        assert!(cell > 0.0);
        for sample in ["i", "W", "0", ".", "_", "|"] {
            assert!(
                (advance(sample) - cell).abs() < 0.01,
                "{sample:?} is {} where M is {cell}",
                advance(sample)
            );
        }
        assert!((advance("local x = 1") - cell * 11.0).abs() < 0.05);
    }

    #[test]
    fn mono_emphasis_faces_monospaced() {
        let cell = line_advance_width("M", 14.0, GuiFontFace::Mono, 0.0);
        for face in [GuiFontFace::MonoSemiBold, GuiFontFace::MonoItalic] {
            for sample in ["M", "i", "W", "."] {
                let width = line_advance_width(sample, 14.0, face, 0.0);
                assert!(
                    (width - cell).abs() < 0.01,
                    "{face:?} {sample:?} is {width}, not {cell}"
                );
            }
            assert!(face.monospaced());
        }
        assert_eq!(
            GuiFontFace::resolve(700, false, true),
            GuiFontFace::MonoSemiBold
        );
        assert_eq!(
            GuiFontFace::resolve(400, true, true),
            GuiFontFace::MonoItalic
        );
        assert_eq!(GuiFontFace::resolve(400, false, true), GuiFontFace::Mono);
        assert_eq!(GuiFontFace::resolve(700, false, false), GuiFontFace::Bold);
    }

    #[test]
    fn rich_run_uses_requested_face() {
        let rich = crate::rich_text::parse("ab<b>cd</b>ef").unwrap();
        let spec = FaceSpec {
            weight: 400,
            italic: false,
            mono: false,
            custom: None,
            system: false,
        };
        let style = TextStyle::from_face(GuiFontFace::Regular, 20.0);
        let layout = layout_rich_text(&rich, spec, style, None);
        let faces: Vec<GuiFontFace> = layout.lines[0]
            .glyphs
            .iter()
            .map(|glyph| glyph.face)
            .collect();
        assert_eq!(faces[1], GuiFontFace::Regular);
        assert_eq!(faces[2], GuiFontFace::Bold);
        assert_eq!(faces[4], GuiFontFace::Regular);
        let bytes: Vec<usize> = layout.lines[0]
            .glyphs
            .iter()
            .map(|glyph| glyph.byte)
            .collect();
        assert_eq!(bytes, vec![0, 1, 2, 3, 4, 5]);
        let plain = layout_text("abcdef", style, None);
        assert!(layout.bounds[0] > plain.bounds[0]);
        let faces = Faces::Rich { spec, rich: &rich };
        let measured = advance_between(&rich.content, 0, 6, style, faces);
        assert!((measured - layout.lines[0].width).abs() < 0.01);
        let third = layout.lines[0].glyphs[3].x;
        assert_eq!(
            index_at_advance_between(&rich.content, 0, 6, third + 0.4, style, faces),
            3
        );
    }

    #[test]
    fn single_walk_hit_test_matches_prefix_measure() {
        let text = "AVATAR Tokyo, WAVE.";
        let style = TextStyle::from_face(GuiFontFace::Regular, 17.0);
        for step in 0..160 {
            let x = step as f32 * 1.1 - 5.0;
            assert_eq!(
                index_at_advance_between(
                    text,
                    0,
                    text.len(),
                    x,
                    style,
                    Faces::Uniform(GuiFontFace::Regular)
                ),
                index_at_advance(text, x, 17.0, GuiFontFace::Regular, 0.0),
                "at x = {x}"
            );
        }
    }

    #[test]
    fn click_finds_nearest_boundary() {
        let text = "local part";
        let cell = line_advance_width("M", 14.0, GuiFontFace::Mono, 0.0);
        let index = index_at_advance(text, cell * 5.9, 14.0, GuiFontFace::Mono, 0.0);
        assert_eq!(index, 6);
        assert_eq!(
            index_at_advance(text, -10.0, 14.0, GuiFontFace::Mono, 0.0),
            0
        );
        assert_eq!(
            index_at_advance(text, 10_000.0, 14.0, GuiFontFace::Mono, 0.0),
            text.len()
        );
    }
}

#[cfg(test)]
mod tab_tests {
    use super::*;

    #[test]
    fn tab_advances_to_next_stop() {
        let space = line_advance_width(" ", 14.0, GuiFontFace::Mono, 0.0);
        let stop = space * layout::TAB_COLUMNS as f32;
        assert!((line_advance_width("\t", 14.0, GuiFontFace::Mono, 0.0) - stop).abs() < 0.01);
        assert!((line_advance_width("x\t", 14.0, GuiFontFace::Mono, 0.0) - stop).abs() < 0.01);
        assert!(
            (line_advance_width("xxxx\t", 14.0, GuiFontFace::Mono, 0.0) - stop * 2.0).abs() < 0.01
        );

        let laid = layout::layout_text(
            "\tend",
            layout::TextStyle::from_face(GuiFontFace::Mono, 14.0),
            None,
        );
        let line = &laid.lines[0];
        assert_eq!(line.glyphs.len(), 3, "a tab draws no glyph");
        assert!(
            (line.glyphs[0].x - stop).abs() < 0.01,
            "and the glyph after it starts at the stop"
        );
    }
}

fn previous_grapheme_boundary(text: &str, index: usize) -> usize {
    use unicode_segmentation::UnicodeSegmentation;
    text[..index]
        .grapheme_indices(true)
        .next_back()
        .map_or(0, |(at, _)| at)
}

fn next_grapheme_boundary(text: &str, index: usize) -> usize {
    use unicode_segmentation::UnicodeSegmentation;
    text[index..]
        .graphemes(true)
        .next()
        .map_or(index, |grapheme| index + grapheme.len())
}

inventory::submit! {
    asterune_core_types::text::TextBackend {
        measure_properties,
        measure_text_face,
        grapheme_prefix,
        previous_grapheme_boundary,
        next_grapheme_boundary,
        custom_font,
        system_font_start: FontId::SYSTEM_START,
        custom_font_start: FontId::COUNT,
        custom_font_source: custom::source,
        custom_font_weight: custom::weight,
        font_bytes,
        font_generation: fallback_generation,
    }
}
