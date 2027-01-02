use super::faces::face_data;
use super::fallback::FontId;
use super::{GuiFontFace, shape};
use crate::{FaceSpec, rich_text::RichText};
use asterune_core_types::assets;

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct TextStyle {
    pub face: GuiFontFace,
    pub font_size: u16,
    pub letter_spacing: f32,
    pub line_height: f32,
}

impl TextStyle {
    pub fn new(face: GuiFontFace, font_size: u16) -> Self {
        Self {
            face,
            font_size,
            letter_spacing: 0.0,
            line_height: 1.0,
        }
    }

    /// Spaced as the font asks for at this size, so `font_size` must be before display scaling.
    pub fn from_face(face: GuiFontFace, font_size: f32) -> Self {
        let mut style = Self::new(face, round_font_size(font_size));
        style.letter_spacing = face_data(face).tracking(style.size());
        style
    }

    pub fn with_tracking(mut self, letter_spacing: f32, line_height: f32) -> Self {
        self.letter_spacing += letter_spacing;
        self.line_height = line_height;
        self
    }

    pub fn size(self) -> f32 {
        f32::from(self.font_size)
    }
}

impl std::hash::Hash for TextStyle {
    fn hash<H: std::hash::Hasher>(&self, state: &mut H) {
        self.face.hash(state);
        self.font_size.hash(state);
        self.letter_spacing.to_bits().hash(state);
        self.line_height.to_bits().hash(state);
    }
}

impl Eq for TextStyle {}

pub fn round_font_size(font_size: f32) -> u16 {
    font_size.round().clamp(1.0, 512.0) as u16
}

#[derive(Clone, Copy, Debug)]
pub enum Faces<'a> {
    Uniform(GuiFontFace),
    Rich { spec: FaceSpec, rich: &'a RichText },
}

impl Faces<'_> {
    pub(super) fn at(&self, index: usize, hint: &mut usize) -> (GuiFontFace, u32) {
        match self {
            Faces::Uniform(face) => (*face, 0),
            Faces::Rich { spec, rich } => {
                let runs = &rich.runs;
                if runs.is_empty() {
                    return (spec.face(), 0);
                }
                let mut at = (*hint).min(runs.len() - 1);
                if !runs[at].range.contains(&index) {
                    if runs
                        .get(at + 1)
                        .is_some_and(|run| run.range.contains(&index))
                    {
                        at += 1;
                    } else {
                        at = runs
                            .partition_point(|run| run.range.end <= index)
                            .min(runs.len() - 1);
                    }
                }
                *hint = at;
                (spec.with(&runs[at].style), at as u32)
            }
        }
    }

    pub(super) fn image(&self, character: char, run: u32, size: f32) -> Option<f32> {
        let Faces::Rich { rich, .. } = self else {
            return None;
        };
        if character != crate::rich_text::IMAGE {
            return None;
        }
        let image = rich.runs.get(run as usize)?.style.image?;
        rich.images
            .get(usize::from(image) - 1)
            .map(|image| image.size(size)[0])
    }

    fn base(&self) -> GuiFontFace {
        match self {
            Faces::Uniform(face) => *face,
            Faces::Rich { spec, .. } => spec.face(),
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct PositionedGlyph {
    pub character: char,
    pub glyph_id: u16,
    pub font: FontId,
    pub x: f32,
    pub y: f32,
    pub advance: f32,
    pub cluster: usize,
    pub byte: usize,
    pub face: GuiFontFace,
    pub run: u32,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct TextLine {
    pub glyphs: Vec<PositionedGlyph>,
    pub width: f32,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct TextLayout {
    pub lines: Vec<TextLine>,
    pub bounds: [f32; 2],
    pub line_step: f32,
    pub ascent: f32,
    pub aligned_height: f32,
}

pub const TAB_COLUMNS: usize = 4;

pub(super) fn tab_advance(face: &super::faces::FaceData, size: f32, pen: f32) -> f32 {
    let stop = face.advance(face.glyph_id(' '), size) * TAB_COLUMNS as f32;
    if stop <= 0.0 {
        return 0.0;
    }
    ((pen / stop).floor() + 1.0) * stop - pen
}

pub fn layout_text(text: &str, style: TextStyle, max_width: Option<f32>) -> TextLayout {
    layout_with_faces(text, style, Faces::Uniform(style.face), max_width)
}

pub fn layout_rich_text(
    rich: &RichText,
    spec: FaceSpec,
    style: TextStyle,
    max_width: Option<f32>,
) -> TextLayout {
    layout_with_faces(&rich.content, style, Faces::Rich { spec, rich }, max_width)
}

pub fn layout_with_faces(
    text: &str,
    style: TextStyle,
    faces: Faces<'_>,
    max_width: Option<f32>,
) -> TextLayout {
    if shape::needed(text, 0..text.len(), faces) {
        let lines = shape::lines(text, style, faces, max_width)
            .into_iter()
            .map(|placed| placed.line)
            .collect();
        return finish_layout(lines, style, faces);
    }
    let broken = break_lines(text, style, faces, max_width);
    let mut lines = Vec::with_capacity(broken.len());
    for line in &broken {
        let mut glyphs = Vec::with_capacity(line.characters.len());
        let mut pen = Pen::default();
        for laid in &line.characters {
            let Some((glyph, x, advance)) = pen.place(laid.character, laid.face, laid.image, style)
            else {
                continue;
            };
            glyphs.push(PositionedGlyph {
                character: laid.character,
                glyph_id: glyph,
                font: FontId::from(laid.face),
                x,
                y: 0.0,
                advance,
                cluster: laid.cluster,
                byte: laid.byte,
                face: laid.face,
                run: laid.run,
            });
        }
        let width = pen.width();
        lines.push(TextLine { glyphs, width });
    }
    finish_layout(lines, style, faces)
}

fn finish_layout(lines: Vec<TextLine>, style: TextStyle, faces: Faces<'_>) -> TextLayout {
    let size = style.size();
    let widest = lines.iter().map(|line| line.width).fold(0.0f32, f32::max);
    let base = face_data(faces.base());
    let line_step = gui_line_step(size, style.line_height);
    let height = block_height(lines.len(), size, line_step);
    TextLayout {
        bounds: [widest, height],
        line_step,
        ascent: base.ascent(size),
        aligned_height: height - size + base.line_box(size),
        lines,
    }
}

pub fn gui_line_step(font_size: f32, line_height: f32) -> f32 {
    (font_size * super::GUI_LINE_SPACING * line_height.max(0.0))
        .round()
        .max(1.0)
}

fn block_height(count: usize, font_size: f32, line_step: f32) -> f32 {
    if count <= 1 {
        font_size
    } else {
        (count as f32 - 1.0) * line_step + font_size
    }
}

#[derive(Clone, Copy)]
struct Laid {
    character: char,
    byte: usize,
    cluster: usize,
    face: GuiFontFace,
    run: u32,
    image: Option<f32>,
}

#[derive(Clone, Copy, Default)]
struct Pen {
    width: f32,
    previous: Option<(GuiFontFace, char, u16)>,
    after_picture: bool,
}

impl Pen {
    fn step(
        &mut self,
        character: char,
        face: GuiFontFace,
        style: TextStyle,
    ) -> Option<(u16, f32, f32)> {
        let size = style.size();
        let data = face_data(face);
        if character == '\t' {
            self.width += tab_advance(data, size, self.width);
            self.previous = None;
            self.after_picture = false;
            return None;
        }
        let glyph = data.glyph_id(character);
        if let Some((left_face, left_character, left)) = self.previous {
            if left_face == face {
                self.width += data.kerning([left_character, character], [left, glyph], size);
            }
            self.width += style.letter_spacing;
        } else if self.after_picture {
            self.width += style.letter_spacing;
        }
        let x = self.width;
        let advance = data.advance(glyph, size);
        self.width += advance;
        self.previous = Some((face, character, glyph));
        self.after_picture = false;
        Some((glyph, x, advance))
    }

    fn place(
        &mut self,
        character: char,
        face: GuiFontFace,
        image: Option<f32>,
        style: TextStyle,
    ) -> Option<(u16, f32, f32)> {
        let Some(advance) = image else {
            return self.step(character, face, style);
        };
        if self.previous.is_some() || self.width > 0.0 {
            self.width += style.letter_spacing;
        }
        let x = self.width;
        self.width += advance;
        self.previous = None;
        self.after_picture = true;
        Some((0, x, advance))
    }

    fn width(self) -> f32 {
        self.width.max(0.0)
    }
}

struct BrokenLine {
    characters: Vec<Laid>,
    start: usize,
}

impl BrokenLine {
    fn new(characters: Vec<Laid>, start: usize) -> Self {
        Self { characters, start }
    }

    fn bytes(&self) -> std::ops::Range<usize> {
        let start = self.characters.first().map_or(self.start, |laid| laid.byte);
        let end = self
            .characters
            .last()
            .map_or(start, |laid| laid.byte + laid.character.len_utf8());
        start..end
    }
}

fn break_lines(
    text: &str,
    style: TextStyle,
    faces: Faces<'_>,
    max_width: Option<f32>,
) -> Vec<BrokenLine> {
    use unicode_segmentation::UnicodeSegmentation;

    let limit = max_width.filter(|width| width.is_finite() && *width > 0.0);
    let mut output: Vec<BrokenLine> = Vec::new();
    let mut current: Vec<Laid> = Vec::new();
    let mut line_start = 0usize;
    let mut pen = Pen::default();
    let mut discard_leading_whitespace = false;
    let mut hint = 0usize;

    let characters =
        text.grapheme_indices(true)
            .enumerate()
            .flat_map(|(cluster, (start, grapheme))| {
                grapheme
                    .char_indices()
                    .map(move |(offset, character)| (cluster, start + offset, character))
            });
    for (cluster, byte, character) in characters {
        if character == '\n' {
            output.push(BrokenLine::new(std::mem::take(&mut current), line_start));
            line_start = byte + 1;
            pen = Pen::default();
            discard_leading_whitespace = false;
            continue;
        }
        if discard_leading_whitespace && current.is_empty() && character.is_whitespace() {
            line_start = byte + character.len_utf8();
            continue;
        }
        if !character.is_whitespace() {
            discard_leading_whitespace = false;
        }
        let (face, run) = faces.at(byte, &mut hint);
        let image = faces.image(character, run, style.size());
        let laid = Laid {
            character,
            byte,
            cluster,
            face,
            run,
            image,
        };
        current.push(laid);
        let Some(limit) = limit else {
            continue;
        };
        pen.place(character, face, image, style);

        if current.len() > 1 && pen.width() > limit {
            match current
                .iter()
                .rposition(|laid| laid.character.is_whitespace())
            {
                Some(split) => {
                    let mut line: Vec<Laid> = current[..split].to_vec();
                    while line
                        .last()
                        .is_some_and(|laid| laid.character.is_whitespace())
                    {
                        line.pop();
                    }
                    let remainder: Vec<Laid> = current[split + 1..].to_vec();
                    let split_at = current[split];
                    output.push(BrokenLine::new(line, line_start));
                    pen = measure_laid(&remainder, style);
                    discard_leading_whitespace = remainder.is_empty();
                    current = remainder;
                    line_start = split_at.byte + split_at.character.len_utf8();
                }
                None => {
                    let overflow = current.pop().expect("non-empty wrapped line");
                    output.push(BrokenLine::new(std::mem::take(&mut current), line_start));
                    current.push(overflow);
                    pen = measure_laid(&current, style);
                    line_start = overflow.byte;
                }
            }
        }
    }
    output.push(BrokenLine::new(current, line_start));
    output
}

fn measure_laid(characters: &[Laid], style: TextStyle) -> Pen {
    let mut pen = Pen::default();
    for laid in characters {
        pen.place(laid.character, laid.face, laid.image, style);
    }
    pen
}

pub fn line_ranges(
    text: &str,
    style: TextStyle,
    faces: Faces<'_>,
    max_width: Option<f32>,
) -> Vec<std::ops::Range<usize>> {
    use std::hash::{Hash, Hasher};
    let mut hasher = rustc_hash::FxHasher::default();
    text.hash(&mut hasher);
    match faces {
        Faces::Uniform(face) => face.hash(&mut hasher),
        Faces::Rich { spec, rich } => {
            spec.hash(&mut hasher);
            for run in &rich.runs {
                run.range.start.hash(&mut hasher);
                run.range.end.hash(&mut hasher);
                run.style.weight.hash(&mut hasher);
                run.style.italic.hash(&mut hasher);
                run.style.mono.hash(&mut hasher);
            }
            for image in &rich.images {
                image.size(style.size())[0].to_bits().hash(&mut hasher);
            }
        }
    }
    style.font_size.hash(&mut hasher);
    style.letter_spacing.to_bits().hash(&mut hasher);
    style.line_height.to_bits().hash(&mut hasher);
    max_width.map(f32::to_bits).hash(&mut hasher);
    let key = hasher.finish();
    let generation = (
        assets::library_generation(),
        super::fallback::fallback_generation(),
    );
    thread_local! {
        static LINES: std::cell::RefCell<(
            (u64, u64),
            rustc_hash::FxHashMap<u64, (Box<str>, Vec<std::ops::Range<usize>>)>,
        )> = std::cell::RefCell::new(((0, 0), Default::default()));
    }
    LINES.with(|cell| {
        let mut cache = cell.borrow_mut();
        if cache.0 != generation || cache.1.len() > 4096 {
            cache.0 = generation;
            cache.1.clear();
        }
        if let Some((known, lines)) = cache.1.get(&key)
            && **known == *text
        {
            return lines.clone();
        }
        let lines = line_ranges_uncached(text, style, faces, max_width);
        cache.1.insert(key, (text.into(), lines.clone()));
        lines
    })
}

fn line_ranges_uncached(
    text: &str,
    style: TextStyle,
    faces: Faces<'_>,
    max_width: Option<f32>,
) -> Vec<std::ops::Range<usize>> {
    if shape::needed(text, 0..text.len(), faces) {
        return shape::lines(text, style, faces, max_width)
            .into_iter()
            .map(|placed| placed.bytes)
            .collect();
    }
    break_lines(text, style, faces, max_width)
        .iter()
        .map(BrokenLine::bytes)
        .collect()
}

pub fn grapheme_prefix(text: &str, count: usize) -> usize {
    use unicode_segmentation::UnicodeSegmentation;
    text.grapheme_indices(true)
        .nth(count)
        .map_or(text.len(), |(byte, _)| byte)
}

pub(crate) fn measure_characters(characters: &[char], style: TextStyle) -> f32 {
    if characters.iter().any(|character| !character.is_ascii()) {
        let text: String = characters.iter().collect();
        let faces = Faces::Uniform(style.face);
        if shape::needed(&text, 0..text.len(), faces) {
            return layout_with_faces(&text, style, faces, None).bounds[0];
        }
    }
    let mut pen = Pen::default();
    for character in characters {
        pen.step(*character, style.face, style);
    }
    pen.width()
}

pub fn index_at_advance_between(
    text: &str,
    start: usize,
    end: usize,
    x: f32,
    style: TextStyle,
    faces: Faces<'_>,
) -> usize {
    use unicode_segmentation::UnicodeSegmentation;

    let end = end.min(text.len());
    let Some(slice) = text.get(start..end) else {
        return start.min(text.len());
    };
    if shape::needed(text, start..end, faces) {
        return shape::line_between(text, start, end, style, faces).index_at(x);
    }
    if x <= 0.0 || slice.is_empty() {
        return start;
    }
    let mut best = start;
    let mut best_distance = x.abs();
    let mut pen = Pen::default();
    let mut hint = 0usize;
    for (offset, grapheme) in slice.grapheme_indices(true) {
        for (inner, character) in grapheme.char_indices() {
            let (face, run) = faces.at(start + offset + inner, &mut hint);
            pen.place(
                character,
                face,
                faces.image(character, run, style.size()),
                style,
            );
        }
        let width = pen.width();
        let boundary = start + offset + grapheme.len();
        let distance = (width - x).abs();
        if distance < best_distance {
            best_distance = distance;
            best = boundary;
        }
        if width > x {
            break;
        }
    }
    best
}

pub fn advance_between(
    text: &str,
    start: usize,
    end: usize,
    style: TextStyle,
    faces: Faces<'_>,
) -> f32 {
    let mut pen = Pen::default();
    let mut hint = 0usize;
    let end = end.min(text.len());
    let Some(slice) = text.get(start..end) else {
        return 0.0;
    };
    if shape::needed(text, start..end, faces) {
        return shape::line_between(text, start, end, style, faces)
            .line
            .width;
    }
    for (offset, character) in slice.char_indices() {
        let (face, run) = faces.at(start + offset, &mut hint);
        pen.place(
            character,
            face,
            faces.image(character, run, style.size()),
            style,
        );
    }
    pen.width()
}

pub fn caret_advance_between(
    text: &str,
    start: usize,
    end: usize,
    index: usize,
    style: TextStyle,
    faces: Faces<'_>,
) -> f32 {
    let end = end.min(text.len());
    if shape::needed(text, start..end, faces) {
        return shape::line_between(text, start, end, style, faces).caret(index);
    }
    advance_between(text, start, index.clamp(start, end), style, faces)
}

pub fn selection_between(
    text: &str,
    start: usize,
    end: usize,
    from: usize,
    to: usize,
    style: TextStyle,
    faces: Faces<'_>,
) -> Vec<[f32; 2]> {
    let end = end.min(text.len());
    if shape::needed(text, start..end, faces) {
        return shape::line_between(text, start, end, style, faces).spans(from, to);
    }
    let from = from.clamp(start, end);
    let to = to.clamp(from, end);
    vec![[
        advance_between(text, start, from, style, faces),
        advance_between(text, start, to, style, faces),
    ]]
}
