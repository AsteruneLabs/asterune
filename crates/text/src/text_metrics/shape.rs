use std::cell::RefCell;
use std::collections::HashMap;
use std::ops::Range;

use harfrust::{Buffer, Direction, ShapeOptions, ShapePlan, ShaperFont};
use unicode_bidi::{BidiClass, BidiInfo, Level, bidi_class};
use unicode_segmentation::UnicodeSegmentation;

use super::GuiFontFace;
use super::faces::{face_data, font_data};
use super::fallback::{FallbackScript, FontId, Writing, fallback_font, han_region};
use super::layout::{Faces, PositionedGlyph, TextLine, TextStyle, tab_advance};

pub(super) fn needed(text: &str, range: Range<usize>, faces: Faces<'_>) -> bool {
    let Some(slice) = text.get(range.clone()) else {
        return false;
    };
    if slice.is_ascii() {
        return false;
    }
    let mut hint = 0usize;
    slice.char_indices().any(|(offset, character)| {
        if character.is_ascii() {
            return false;
        }
        if bidi_relevant(character) {
            return true;
        }
        let (face, _) = faces.at(range.start + offset, &mut hint);
        (Writing::of(character).is_some()
            || is_symbol(character)
            || matches!(face, GuiFontFace::System(_)))
            && !face_data(face).covers(character)
    })
}

fn is_symbol(character: char) -> bool {
    matches!(u32::from(character), 0x2010..=0x2BFF)
}

fn bidi_relevant(character: char) -> bool {
    use BidiClass::*;
    matches!(
        bidi_class(character),
        R | AL | AN | RLE | RLO | RLI | LRE | LRO | LRI | FSI | PDF | PDI
    )
}

#[derive(Clone, Debug)]
struct Cluster {
    byte: usize,
    end: usize,
    index: usize,
    character: char,
    face: GuiFontFace,
    run: u32,
    font: FontId,
    level: Level,
    glyphs: Range<usize>,
    width: f32,
    tab: bool,
    image: Option<f32>,
    whitespace: bool,
    break_before: bool,
}

#[derive(Clone, Copy, Debug)]
struct Glyph {
    id: u16,
    advance: f32,
    x_offset: f32,
    y_offset: f32,
}

struct Paragraph {
    clusters: Vec<Cluster>,
    glyphs: Vec<Glyph>,
    level: Level,
}

#[derive(Clone, Copy, Debug)]
pub(super) struct Placed {
    pub byte: usize,
    pub end: usize,
    pub rtl: bool,
    pub left: f32,
    pub right: f32,
}

pub(super) struct PlacedLine {
    pub line: TextLine,
    pub placed: Vec<Placed>,
    pub bytes: Range<usize>,
    pub rtl: bool,
}

pub(super) fn lines(
    text: &str,
    style: TextStyle,
    faces: Faces<'_>,
    max_width: Option<f32>,
) -> Vec<PlacedLine> {
    let limit = max_width.filter(|width| width.is_finite() && *width > 0.0);
    let mut output = Vec::new();
    for (bytes, first) in paragraphs(text) {
        let paragraph = shape_paragraph(text, bytes.clone(), first, style, faces, limit.is_some());
        for (clusters, wrapped) in break_paragraph(&paragraph, style, limit) {
            output.push(place_line(
                &paragraph,
                clusters,
                wrapped,
                bytes.start,
                style,
            ));
        }
    }
    output
}

pub(super) fn line_between(
    text: &str,
    start: usize,
    end: usize,
    style: TextStyle,
    faces: Faces<'_>,
) -> PlacedLine {
    let start = start.min(text.len());
    let end = end.clamp(start, text.len());
    let para_start = text[..start].rfind('\n').map_or(0, |at| at + 1);
    let para_end = text[end..].find('\n').map_or(text.len(), |at| end + at);
    let first = text[..para_start].graphemes(true).count();
    let paragraph = shape_paragraph(text, para_start..para_end, first, style, faces, false);
    let from = paragraph
        .clusters
        .partition_point(|cluster| cluster.byte < start);
    let to = paragraph
        .clusters
        .partition_point(|cluster| cluster.byte < end);
    place_line(&paragraph, from..to, false, para_start, style)
}

fn paragraphs(text: &str) -> Vec<(Range<usize>, usize)> {
    let mut output = Vec::new();
    let mut start = 0usize;
    let mut first = 0usize;
    for (index, (byte, grapheme)) in text.grapheme_indices(true).enumerate() {
        if let Some(newline) = grapheme.find('\n') {
            output.push((start..byte + newline, first));
            start = byte + grapheme.len();
            first = index + 1;
        }
    }
    output.push((start..text.len(), first));
    output
}

fn shape_paragraph(
    text: &str,
    bytes: Range<usize>,
    first: usize,
    style: TextStyle,
    faces: Faces<'_>,
    wrapping: bool,
) -> Paragraph {
    let source = &text[bytes.clone()];
    let (levels, level) = if source.chars().any(bidi_relevant) {
        let info = BidiInfo::new(source, None);
        let level = info
            .paragraphs
            .first()
            .map_or(Level::ltr(), |paragraph| paragraph.level);
        (Some(info.levels), level)
    } else {
        (None, Level::ltr())
    };
    let han = paragraph_han(source);
    let breaks: Vec<usize> = if wrapping {
        unicode_linebreak::linebreaks(source)
            .map(|(at, _)| bytes.start + at)
            .collect()
    } else {
        Vec::new()
    };
    let mut clusters = Vec::new();
    let mut hint = 0usize;
    let mut previous: Option<FontId> = None;
    for (index, (offset, grapheme)) in source.grapheme_indices(true).enumerate() {
        let byte = bytes.start + offset;
        let character = grapheme.chars().next().unwrap_or(' ');
        let (face, run) = faces.at(byte, &mut hint);
        let font = choose_font(character, face, previous, han);
        previous = Some(font);
        clusters.push(Cluster {
            byte,
            end: byte + grapheme.len(),
            index: first + index,
            character,
            face,
            run,
            font,
            level: levels
                .as_ref()
                .map_or(Level::ltr(), |levels| levels[offset]),
            glyphs: 0..0,
            width: 0.0,
            tab: character == '\t',
            image: faces.image(character, run, style.size()),
            whitespace: character.is_whitespace(),
            break_before: breaks.binary_search(&byte).is_ok(),
        });
    }
    let mut glyphs = Vec::new();
    let mut at = 0usize;
    while at < clusters.len() {
        let mut end = at + 1;
        if let Some(width) = clusters[at].image {
            clusters[at].glyphs = glyphs.len()..glyphs.len();
            clusters[at].width = width;
        } else if !clusters[at].tab {
            while end < clusters.len()
                && !clusters[end].tab
                && clusters[end].image.is_none()
                && clusters[end].font == clusters[at].font
                && clusters[end].level == clusters[at].level
            {
                end += 1;
            }
            shape_run(text, &mut clusters[at..end], &mut glyphs, style);
        } else {
            clusters[at].glyphs = glyphs.len()..glyphs.len();
        }
        at = end;
    }
    Paragraph {
        clusters,
        glyphs,
        level,
    }
}

fn paragraph_han(source: &str) -> FallbackScript {
    let mut kana = false;
    let mut hangul = false;
    for character in source.chars() {
        match Writing::of(character) {
            Some(Writing::Kana) => kana = true,
            Some(Writing::Hangul) => hangul = true,
            _ => {}
        }
    }
    if kana {
        FallbackScript::Japanese
    } else if hangul {
        FallbackScript::Korean
    } else {
        han_region().script()
    }
}

fn choose_font(
    character: char,
    face: GuiFontFace,
    previous: Option<FontId>,
    han: FallbackScript,
) -> FontId {
    let primary = FontId::from(face);
    if let GuiFontFace::System(system) = face
        && !face_data(face).covers(character)
        && face_data(system.bundled()).covers(character)
    {
        return FontId::from(system.bundled());
    }
    if let Some(writing) = Writing::of(character) {
        if face_data(face).covers(character) {
            return primary;
        }
        for script in writing.scripts(han) {
            let font = fallback_font(*script, face);
            if !font.is_here() {
                break;
            }
            if font_data(font).covers(character) {
                return font;
            }
        }
        return primary;
    }
    if !character.is_alphabetic()
        && let Some(previous) = previous
        && previous.face().is_none()
        && font_data(previous).covers(character)
    {
        return previous;
    }
    if is_symbol(character) && !face_data(face).covers(character) {
        for script in [
            FallbackScript::Symbols,
            FallbackScript::Japanese,
            FallbackScript::Korean,
            FallbackScript::SimplifiedChinese,
        ] {
            let font = fallback_font(script, face);
            if !font.is_here() {
                break;
            }
            if font_data(font).covers(character) {
                return font;
            }
        }
    }
    primary
}

thread_local! {
    static PLANS: RefCell<HashMap<(FontId, bool, [u8; 4]), ShapePlan>> =
        RefCell::new(HashMap::new());
}

fn shape_run(text: &str, run: &mut [Cluster], glyphs: &mut Vec<Glyph>, style: TextStyle) {
    let Some(first) = run.first() else {
        return;
    };
    let data = font_data(first.font);
    let rtl = first.level.is_rtl();
    let start = first.byte;
    let end = run.last().map_or(start, |cluster| cluster.end);
    let mut buffer = Buffer::new();
    for (offset, character) in text[start..end].char_indices() {
        buffer.push(u32::from(character), (start + offset) as u32);
    }
    buffer.set_pre_context(context_before(text, start));
    buffer.set_post_context(context_after(text, end));
    buffer.set_direction(if rtl {
        Direction::RightToLeft
    } else {
        Direction::LeftToRight
    });
    buffer.guess_segment_properties();
    let script = buffer.script();
    let font = data.shaper_font();
    let shaper = ShaperFont::new(font);
    let shaped = PLANS.with(|plans| {
        let mut plans = plans.borrow_mut();
        let plan = plans
            .entry((
                first.font,
                rtl,
                script.map_or([0; 4], |script| script.tag().to_be_bytes()),
            ))
            .or_insert_with(|| ShapePlan::new(font, buffer.direction(), script, None, &[]));
        harfrust::shape(&shaper, &mut buffer, ShapeOptions::new().plan(Some(plan)))
    });
    if shaped.is_err() {
        return;
    }
    let shaped = buffer;
    let scale = style.size() / data.units_per_em();
    let mut produced: Vec<(u32, Glyph)> = shaped
        .glyph_infos()
        .iter()
        .zip(shaped.glyph_positions())
        .map(|(info, position)| {
            (
                info.cluster,
                Glyph {
                    id: u16::try_from(info.glyph_id).unwrap_or(0),
                    advance: position.x_advance as f32 * scale,
                    x_offset: position.x_offset as f32 * scale,
                    y_offset: position.y_offset as f32 * scale,
                },
            )
        })
        .collect();
    if rtl {
        produced.reverse();
    }
    let mut at = 0usize;
    for cluster in run.iter_mut() {
        let from = glyphs.len();
        while at < produced.len() && (produced[at].0 as usize) < cluster.end {
            glyphs.push(produced[at].1);
            at += 1;
        }
        cluster.glyphs = from..glyphs.len();
        cluster.width = glyphs[from..].iter().map(|glyph| glyph.advance).sum();
    }
}

fn context_before(text: &str, at: usize) -> &str {
    let head = &text[..at];
    let from = head
        .char_indices()
        .rev()
        .take_while(|(_, character)| *character != '\n')
        .take(5)
        .last()
        .map_or(at, |(byte, _)| byte);
    &head[from..]
}

fn context_after(text: &str, at: usize) -> &str {
    let tail = &text[at..];
    let to = tail
        .char_indices()
        .take_while(|(_, character)| *character != '\n')
        .take(5)
        .last()
        .map_or(0, |(byte, character)| byte + character.len_utf8());
    &tail[..to]
}

fn cluster_width(cluster: &Cluster, pen: f32, style: TextStyle) -> f32 {
    if cluster.tab {
        tab_advance(face_data(cluster.face), style.size(), pen)
    } else {
        cluster.width
    }
}

fn break_paragraph(
    paragraph: &Paragraph,
    style: TextStyle,
    limit: Option<f32>,
) -> Vec<(Range<usize>, bool)> {
    let clusters = &paragraph.clusters;
    let Some(limit) = limit else {
        return vec![(0..clusters.len(), false)];
    };
    let mut lines = Vec::new();
    let mut start = 0usize;
    let mut pen = 0.0f32;
    let mut opportunity: Option<usize> = None;
    let mut index = 0usize;
    while index < clusters.len() {
        let cluster = &clusters[index];
        if index > start && cluster.break_before {
            opportunity = Some(index);
        }
        if index > start {
            pen += style.letter_spacing;
        }
        pen += cluster_width(cluster, pen, style);
        if index > start && pen > limit && !cluster.whitespace {
            let split = opportunity.filter(|at| *at > start).unwrap_or(index);
            lines.push((start..split, true));
            start = split;
            opportunity = None;
            pen = 0.0;
            for (offset, cluster) in clusters[start..=index].iter().enumerate() {
                if offset > 0 {
                    pen += style.letter_spacing;
                }
                pen += cluster_width(cluster, pen, style);
            }
        }
        index += 1;
    }
    lines.push((start..clusters.len(), false));
    lines
}

fn place_line(
    paragraph: &Paragraph,
    mut range: Range<usize>,
    wrapped: bool,
    paragraph_start: usize,
    style: TextStyle,
) -> PlacedLine {
    let clusters = &paragraph.clusters;
    if wrapped {
        while range.end > range.start && clusters[range.end - 1].whitespace {
            range.end -= 1;
        }
    }
    let line = &clusters[range.clone()];
    let bytes = match (line.first(), line.last()) {
        (Some(first), Some(last)) => first.byte..last.end,
        _ => {
            let at = clusters
                .get(range.start)
                .map_or(paragraph_start, |cluster| cluster.byte);
            at..at
        }
    };
    let mut levels: Vec<Level> = line.iter().map(|cluster| cluster.level).collect();
    for (at, cluster) in line.iter().enumerate().rev() {
        if !cluster.whitespace {
            break;
        }
        levels[at] = paragraph.level;
    }
    for (at, cluster) in line.iter().enumerate() {
        if cluster.tab {
            levels[at] = paragraph.level;
            for before in (0..at).rev() {
                if !line[before].whitespace {
                    break;
                }
                levels[before] = paragraph.level;
            }
        }
    }
    let order = visual_order(&levels);
    let size = style.size();
    let mut pen = 0.0f32;
    let mut glyphs = Vec::new();
    let mut placed = Vec::with_capacity(line.len());
    let mut started = false;
    for &at in &order {
        let cluster = &line[at];
        let rtl = levels[at].is_rtl();
        let drawn = cluster.tab || cluster.image.is_some() || !cluster.glyphs.is_empty();
        if started && drawn {
            pen += style.letter_spacing;
        }
        let left = pen;
        if cluster.tab {
            pen += tab_advance(face_data(cluster.face), size, pen);
        } else if let Some(width) = cluster.image {
            glyphs.push(PositionedGlyph {
                character: cluster.character,
                glyph_id: 0,
                font: cluster.font,
                x: pen,
                y: 0.0,
                advance: width,
                cluster: cluster.index,
                byte: cluster.byte,
                face: cluster.face,
                run: cluster.run,
            });
            pen += width;
        } else {
            let mut emit = |glyph: &Glyph| {
                glyphs.push(PositionedGlyph {
                    character: cluster.character,
                    glyph_id: glyph.id,
                    font: cluster.font,
                    x: pen + glyph.x_offset,
                    y: -glyph.y_offset,
                    advance: glyph.advance,
                    cluster: cluster.index,
                    byte: cluster.byte,
                    face: cluster.face,
                    run: cluster.run,
                });
                pen += glyph.advance;
            };
            let own = &paragraph.glyphs[cluster.glyphs.clone()];
            if rtl {
                own.iter().rev().for_each(&mut emit);
            } else {
                own.iter().for_each(&mut emit);
            }
        }
        started |= drawn;
        placed.push(Placed {
            byte: cluster.byte,
            end: cluster.end,
            rtl,
            left,
            right: pen,
        });
    }
    PlacedLine {
        line: TextLine {
            glyphs,
            width: pen.max(0.0),
        },
        placed,
        bytes,
        rtl: paragraph.level.is_rtl(),
    }
}

fn visual_order(levels: &[Level]) -> Vec<usize> {
    let mut order: Vec<usize> = (0..levels.len()).collect();
    let Some(highest) = levels.iter().map(|level| level.number()).max() else {
        return order;
    };
    let lowest_odd = levels
        .iter()
        .map(|level| level.number())
        .filter(|number| number % 2 == 1)
        .min()
        .unwrap_or(highest + 1);
    for level in (lowest_odd..=highest).rev() {
        let mut at = 0usize;
        while at < order.len() {
            if levels[order[at]].number() < level {
                at += 1;
                continue;
            }
            let start = at;
            while at < order.len() && levels[order[at]].number() >= level {
                at += 1;
            }
            order[start..at].reverse();
        }
    }
    order
}

impl PlacedLine {
    pub(super) fn caret(&self, index: usize) -> f32 {
        let before = self
            .placed
            .iter()
            .filter(|placed| placed.end <= index && placed.end > self.bytes.start)
            .max_by_key(|placed| placed.end);
        if let Some(before) = before {
            return if before.rtl {
                before.left
            } else {
                before.right
            };
        }
        let after = self
            .placed
            .iter()
            .filter(|placed| placed.byte >= index)
            .min_by_key(|placed| placed.byte);
        match after {
            Some(after) if after.rtl => after.right,
            Some(after) => after.left,
            None if self.rtl => 0.0,
            None => self.line.width,
        }
    }

    pub(super) fn index_at(&self, x: f32) -> usize {
        let mut best = (f32::INFINITY, self.bytes.start);
        for placed in &self.placed {
            let (left_index, right_index) = if placed.rtl {
                (placed.end, placed.byte)
            } else {
                (placed.byte, placed.end)
            };
            for (edge, index) in [(placed.left, left_index), (placed.right, right_index)] {
                let distance = (edge - x).abs();
                if distance < best.0 {
                    best = (distance, index);
                }
            }
        }
        best.1
    }

    pub(super) fn spans(&self, from: usize, to: usize) -> Vec<[f32; 2]> {
        let mut spans: Vec<[f32; 2]> = Vec::new();
        for placed in &self.placed {
            if placed.byte >= to || placed.end <= from {
                continue;
            }
            match spans.last_mut() {
                Some(span) if (span[1] - placed.left).abs() < 0.01 => span[1] = placed.right,
                _ => spans.push([placed.left, placed.right]),
            }
        }
        spans
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::text_metrics::layout_text;

    fn style() -> TextStyle {
        TextStyle::new(GuiFontFace::Regular, 20)
    }

    fn line(text: &str) -> PlacedLine {
        line_between(
            text,
            0,
            text.len(),
            style(),
            Faces::Uniform(GuiFontFace::Regular),
        )
    }

    #[test]
    fn latin_text_skips_complex_shaping() {
        let faces = Faces::Uniform(GuiFontFace::Regular);
        for text in ["Hello", "Grüße, Ελληνικά, Русский", "emoji 🙂", "tab\there"]
        {
            assert!(!needed(text, 0..text.len(), faces), "{text}");
        }
        for text in ["שלום", "مرحبا", "日本語", "한국어", "a\u{200F}b", "★"] {
            assert!(needed(text, 0..text.len(), faces), "{text}");
        }
    }

    #[test]
    fn fallback_fonts_draw_scripts_plex_sans_lacks() {
        for text in ["שלום", "مرحبا", "日本語", "한국어", "简体中文", "繁體中文"]
        {
            let layout = layout_text(text, style(), None);
            let glyphs = &layout.lines[0].glyphs;
            assert!(!glyphs.is_empty(), "{text}");
            for glyph in glyphs {
                assert!(glyph.font.face().is_none(), "{text}: {glyph:?}");
                assert_ne!(glyph.glyph_id, 0, "{text} draws a missing-glyph box");
            }
        }
    }

    #[test]
    fn arabic_letters_join() {
        let alone: Vec<u16> = "سلام"
            .chars()
            .map(|letter| {
                layout_text(&letter.to_string(), style(), None).lines[0].glyphs[0].glyph_id
            })
            .collect();
        let joined = layout_text("سلام", style(), None);
        let shaped: Vec<u16> = joined.lines[0]
            .glyphs
            .iter()
            .map(|glyph| glyph.glyph_id)
            .collect();
        assert_ne!(shaped, alone);
        assert_ne!(
            shaped.iter().rev().copied().collect::<Vec<_>>(),
            alone,
            "nor are they the isolated letters reversed"
        );
    }

    #[test]
    fn hebrew_runs_right_to_left() {
        let layout = layout_text("אבג", style(), None);
        let glyphs = &layout.lines[0].glyphs;
        let bytes: Vec<usize> = glyphs.iter().map(|glyph| glyph.byte).collect();
        assert_eq!(bytes, vec![4, 2, 0], "the first letter is drawn rightmost");
        assert!(glyphs.windows(2).all(|pair| pair[0].x < pair[1].x));
    }

    #[test]
    fn mixed_direction_keeps_each_run_in_reading_order() {
        let text = "אב Hi גד";
        let layout = layout_text(text, style(), None);
        let order: String = layout.lines[0]
            .glyphs
            .iter()
            .map(|glyph| glyph.character)
            .filter(|character| !character.is_whitespace())
            .collect();
        assert_eq!(order, "דגHiבא");
        let latin = layout_text("Hi there", style(), None);
        assert!(
            latin.lines[0]
                .glyphs
                .windows(2)
                .all(|pair| pair[0].byte < pair[1].byte),
            "left-to-right text keeps its order"
        );
    }

    #[test]
    fn ideographs_wrap_without_spaces() {
        let text = "日本語の文章は空白なしで折り返す";
        let one = layout_text(text, style(), None);
        let width = one.lines[0].width;
        let wrapped = layout_text(text, style(), Some(width * 0.4));
        assert!(wrapped.lines.len() >= 3, "{}", wrapped.lines.len());
        for line in &wrapped.lines {
            assert!(line.width <= width * 0.4 + 0.01);
        }
        let ranges = super::super::line_ranges(
            text,
            style(),
            Faces::Uniform(GuiFontFace::Regular),
            Some(width * 0.4),
        );
        assert_eq!(ranges.len(), wrapped.lines.len());
        assert_eq!(ranges[0].start, 0);
        assert_eq!(ranges.last().unwrap().end, text.len());
    }

    #[test]
    fn closing_punctuation_never_starts_line() {
        let text = "漢字。漢字。漢字。漢字。";
        let one = layout_text(text, style(), None);
        let per = one.lines[0].width / 12.0;
        for columns in 2..8 {
            let wrapped = layout_text(text, style(), Some(per * columns as f32 + 0.5));
            for line in &wrapped.lines[1..] {
                assert_ne!(line.glyphs[0].character, '。', "at {columns} columns");
            }
        }
    }

    #[test]
    fn missing_glyphs_use_fallback_font() {
        let layout = layout_text("a★", style(), None);
        let glyphs = &layout.lines[0].glyphs;
        assert_eq!(glyphs[0].font, FontId::from(GuiFontFace::Regular));
        assert_eq!(
            glyphs[1].font,
            fallback_font(FallbackScript::Japanese, GuiFontFace::Regular)
        );
    }

    #[test]
    fn keyboard_symbols_use_dedicated_font() {
        let keys = fallback_font(FallbackScript::Symbols, GuiFontFace::Regular);
        let layout = layout_text("⌃⌥⇧⌘⌫⎋⇥K", style(), None);
        let glyphs = &layout.lines[0].glyphs;
        for glyph in &glyphs[..7] {
            assert_eq!(glyph.font, keys, "{}", glyph.character);
            assert_ne!(glyph.glyph_id, 0, "{} has no glyph", glyph.character);
        }
        assert_eq!(glyphs[7].font, FontId::from(GuiFontFace::Regular));
    }

    #[test]
    fn kana_pulls_ideographs_to_japanese() {
        let japanese = layout_text("日本語です", style(), None);
        let chinese = layout_text("日本语", style(), None);
        let font = |layout: &super::super::TextLayout| layout.lines[0].glyphs[0].font;
        assert_ne!(font(&japanese), font(&chinese));
        assert_eq!(
            font(&japanese),
            fallback_font(FallbackScript::Japanese, GuiFontFace::Regular)
        );
    }

    #[test]
    fn caret_and_hits_follow_visual_order() {
        let text = "אבג";
        let placed = line(text);
        assert!((placed.caret(0) - placed.line.width).abs() < 0.01);
        assert!(placed.caret(text.len()).abs() < 0.01);
        assert_eq!(placed.index_at(-5.0), text.len());
        assert_eq!(placed.index_at(placed.line.width + 5.0), 0);
        for index in [0, 2, 4, 6] {
            assert_eq!(placed.index_at(placed.caret(index)), index);
        }
        let spans = placed.spans(0, 2);
        assert_eq!(spans.len(), 1);
        assert!((spans[0][1] - placed.line.width).abs() < 0.01, "{spans:?}");
    }

    #[test]
    fn selection_across_directions_splits_into_spans() {
        let text = "ab אב cd";
        let placed = line(text);
        let from = text.find('ב').unwrap();
        let spans = placed.spans(from, text.len());
        assert_eq!(spans.len(), 2, "{spans:?}");
    }

    #[test]
    fn graphemes_number_through_paragraphs() {
        let text = "ab\nאב";
        let layout = layout_text(text, style(), None);
        let clusters: Vec<usize> = layout.lines[1].glyphs.iter().map(|g| g.cluster).collect();
        assert_eq!(clusters, vec![4, 3]);
    }
}
