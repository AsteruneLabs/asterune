use std::collections::HashMap;
use std::sync::OnceLock;

use skrifa::charmap::Charmap;
use skrifa::instance::{Location, Size};
use skrifa::raw::TableProvider;
use skrifa::raw::tables::gpos::{PairPos, PositionSubtables};
use skrifa::{FontRef, GlyphId, MetadataProvider};

use super::GuiFontFace;
use super::fallback::FontId;
use super::system::FontFile;

pub(crate) struct FaceData {
    id: FontId,
    file: FontFile,
    font: FontRef<'static>,
    charmap: Charmap<'static>,
    advances: Vec<u16>,
    kern_lookups: Vec<u16>,
    units_per_em: f32,
    ascent_units: f32,
    descent_units: f32,
    shaper: OnceLock<harfrust::Font>,
}

impl FaceData {
    fn new(id: FontId) -> FaceData {
        let file = id.file();
        let font = FontRef::from_index(file.bytes, file.index).expect("GUI font must be valid");
        let location = font.axes().location(file.axes.iter().copied());
        let charmap = font.charmap();
        let head = font.head().expect("bundled GUI font must have head");
        let hhea = font.hhea().expect("bundled GUI font must have hhea");
        let units_per_em = f32::from(head.units_per_em());
        let metrics = font.glyph_metrics(Size::unscaled(), &location);
        let glyph_count = font.maxp().map(|maxp| maxp.num_glyphs()).unwrap_or(0);
        let advances = (0..glyph_count)
            .map(|glyph| {
                metrics
                    .advance_width(GlyphId::from(glyph))
                    .unwrap_or(0.0)
                    .round()
                    .clamp(0.0, f32::from(u16::MAX)) as u16
            })
            .collect();
        let mut ascent_units = f32::from(hhea.ascender().to_i16());
        let mut descent_units = f32::from(hhea.descender().to_i16());
        if let Some(GuiFontFace::System(face)) = id.face() {
            let bundled = face_data(face.bundled());
            let bundled_capital = capital_height(&bundled.font, &Location::default());
            let to_units = units_per_em / bundled.units_per_em;
            let taller = capital_height(&font, &location) - bundled_capital * to_units;
            let line_box = (bundled.ascent_units - bundled.descent_units) * to_units;
            ascent_units = bundled.ascent_units * to_units + taller * 0.5;
            descent_units = ascent_units - line_box;
        }
        FaceData {
            id,
            file,
            kern_lookups: kern_lookups(&font),
            font,
            charmap,
            advances,
            units_per_em,
            ascent_units,
            descent_units,
            shaper: OnceLock::new(),
        }
    }

    pub(crate) fn shaper_font(&self) -> &harfrust::Font {
        self.shaper.get_or_init(|| {
            harfrust::Font::new(self.file.bytes, self.file.index)
                .expect("GUI font must be valid")
                .instance_builder()
                .variations(self.file.axes)
                .build()
        })
    }

    pub(crate) fn units_per_em(&self) -> f32 {
        self.units_per_em
    }

    pub(crate) fn covers(&self, character: char) -> bool {
        self.glyph_id(character) != 0
    }

    pub(crate) fn glyph_id(&self, character: char) -> u16 {
        self.charmap
            .map(character)
            .map_or(0, |glyph| glyph.to_u32() as u16)
    }

    pub(crate) fn advance(&self, glyph: u16, font_size: f32) -> f32 {
        let units = self.advances.get(usize::from(glyph)).copied().unwrap_or(0);
        f32::from(units) * font_size / self.units_per_em
    }

    pub(crate) fn kerning(
        &self,
        characters: [char; 2],
        [left, right]: [u16; 2],
        font_size: f32,
    ) -> f32 {
        let system = matches!(self.id.face(), Some(GuiFontFace::System(_)));
        if left == 0 || right == 0 || (self.kern_lookups.is_empty() && !system) {
            return 0.0;
        }
        let units = self.kerning_units(left, right, |data| {
            if system {
                data.shaped_kerning_units(characters, [left, right])
            } else {
                data.read_kerning_units(left, right)
            }
        });
        if units == 0 {
            return 0.0;
        }
        f32::from(units) * font_size / self.units_per_em
    }

    /// Extra space between letters, from Apple's `trak` table.
    pub(crate) fn tracking(&self, font_size: f32) -> f32 {
        self.tracking_units(font_size).unwrap_or(0.0) * font_size / self.units_per_em
    }

    fn tracking_units(&self, font_size: f32) -> Option<f32> {
        if !matches!(self.id.face(), Some(GuiFontFace::System(_))) {
            return None;
        }
        let trak = self.font.trak().ok()?;
        let data = trak.offset_data();
        let horizontal = trak.horiz()?.ok()?;
        let track = horizontal
            .track_table()
            .iter()
            .find(|entry| entry.track().to_f32() == 0.0)?;
        let sizes = horizontal.size_table(data)?;
        let values = track.per_size_values(data, horizontal.n_sizes())?;
        let points: Vec<(f32, f32)> = sizes
            .iter()
            .zip(values)
            .map(|(size, value)| (size.get().to_f32(), f32::from(value.get())))
            .collect();
        let after = points.partition_point(|(size, _)| *size < font_size);
        let (low, from) = *points.get(after.saturating_sub(1))?;
        let (high, to) = *points.get(after).unwrap_or(&(low, from));
        if high <= low {
            return Some(from);
        }
        Some(from + (to - from) * ((font_size - low) / (high - low)).clamp(0.0, 1.0))
    }

    pub(crate) fn ascent(&self, font_size: f32) -> f32 {
        self.ascent_units * font_size / self.units_per_em
    }

    pub(crate) fn line_box(&self, font_size: f32) -> f32 {
        (self.ascent_units - self.descent_units) * font_size / self.units_per_em
    }

    fn kerning_units(&self, left: u16, right: u16, read: impl FnOnce(&Self) -> i16) -> i16 {
        thread_local! {
            static KERN_CACHE: std::cell::RefCell<HashMap<(usize, u16, u16), i16>> =
                std::cell::RefCell::new(HashMap::new());
        }
        let key = (self.id.index(), left, right);
        if let Some(cached) = KERN_CACHE.with(|cache| cache.borrow().get(&key).copied()) {
            return cached;
        }
        let value = read(self);
        KERN_CACHE.with(|cache| {
            let mut cache = cache.borrow_mut();
            if cache.len() >= KERN_CACHE_LIMIT {
                cache.clear();
            }
            cache.insert(key, value);
        });
        value
    }

    /// The shaper also knows Apple's kerning tables and how kerning varies with weight.
    fn shaped_kerning_units(&self, characters: [char; 2], glyphs: [u16; 2]) -> i16 {
        let mut buffer = harfrust::Buffer::new();
        for (at, character) in characters.into_iter().enumerate() {
            buffer.push(u32::from(character), at as u32);
        }
        buffer.set_direction(harfrust::Direction::LeftToRight);
        buffer.guess_segment_properties();
        let font = harfrust::ShaperFont::new(self.shaper_font());
        if harfrust::shape(&font, &mut buffer, harfrust::ShapeOptions::new()).is_err() {
            return 0;
        }
        let kept = buffer
            .glyph_infos()
            .iter()
            .map(|info| info.glyph_id)
            .eq(glyphs.map(u32::from));
        if !kept {
            return 0;
        }
        let plain: i32 = glyphs
            .iter()
            .filter_map(|glyph| self.advances.get(usize::from(*glyph)))
            .map(|advance| i32::from(*advance))
            .sum();
        let shaped: i32 = buffer
            .glyph_positions()
            .iter()
            .map(|position| position.x_advance)
            .sum();
        (shaped - plain).clamp(i32::from(i16::MIN), i32::from(i16::MAX)) as i16
    }

    fn read_kerning_units(&self, left: u16, right: u16) -> i16 {
        let Ok(gpos) = self.font.gpos() else {
            return 0;
        };
        let Ok(lookups) = gpos.lookup_list() else {
            return 0;
        };
        let mut total = 0i32;
        for index in &self.kern_lookups {
            let Ok(lookup) = lookups.lookups().get(usize::from(*index)) else {
                continue;
            };
            let Ok(PositionSubtables::Pair(subtables)) = lookup.subtables() else {
                continue;
            };
            for subtable in subtables.iter().flatten() {
                if let Some(value) = pair_adjustment(&subtable, left, right) {
                    total += i32::from(value);
                    break;
                }
            }
        }
        total.clamp(i32::from(i16::MIN), i32::from(i16::MAX)) as i16
    }
}

fn capital_height(font: &FontRef<'_>, location: &Location) -> f32 {
    font.charmap()
        .map('H')
        .and_then(|glyph| font.glyph_metrics(Size::unscaled(), location).bounds(glyph))
        .map_or(0.0, |bounds| bounds.y_max)
}

const KERN_CACHE_LIMIT: usize = 8192;

fn pair_adjustment(subtable: &PairPos, left: u16, right: u16) -> Option<i16> {
    match subtable {
        PairPos::Format1(table) => {
            let index = table.coverage().ok()?.get(GlyphId::from(left))?;
            let set = table.pair_sets().get(usize::try_from(index).ok()?).ok()?;
            set.pair_value_records()
                .iter()
                .flatten()
                .find(|record| record.second_glyph().to_u32() as u16 == right)
                .map(|record| record.value_record1().x_advance().unwrap_or(0))
        }
        PairPos::Format2(table) => {
            table.coverage().ok()?.get(GlyphId::from(left))?;
            let first = table.class_def1().ok()?.get(GlyphId::from(left));
            let second = table.class_def2().ok()?.get(GlyphId::from(right));
            let record = table
                .class1_records()
                .get(usize::try_from(first).ok()?)
                .ok()?;
            let record = record
                .class2_records()
                .get(usize::try_from(second).ok()?)
                .ok()?;
            Some(record.value_record1().x_advance().unwrap_or(0))
        }
        PairPos::Format3(_) | PairPos::Format4(_) => None,
    }
}

fn kern_lookups(font: &FontRef<'static>) -> Vec<u16> {
    let mut indices: Vec<u16> = Vec::new();
    let Ok(gpos) = font.gpos() else {
        return indices;
    };
    let Ok(features) = gpos.feature_list() else {
        return indices;
    };
    for record in features.feature_records() {
        if record.feature_tag() != skrifa::Tag::new(b"kern") {
            continue;
        }
        let Ok(feature) = record.feature(features.offset_data()) else {
            continue;
        };
        for index in feature.lookup_list_indices() {
            let index = index.get();
            if !indices.contains(&index) {
                indices.push(index);
            }
        }
    }
    indices.sort_unstable();
    indices
}

pub(crate) fn face_data(face: GuiFontFace) -> &'static FaceData {
    font_data(FontId::from(face))
}

pub(crate) fn font_data(id: FontId) -> &'static FaceData {
    static FONTS: [OnceLock<FaceData>; FontId::COUNT] = [const { OnceLock::new() }; FontId::COUNT];
    if let Some(bundled) = FONTS.get(id.index()) {
        return bundled.get_or_init(|| FaceData::new(id));
    }
    static CUSTOM: OnceLock<std::sync::Mutex<HashMap<FontId, &'static FaceData>>> = OnceLock::new();
    let mut custom = CUSTOM
        .get_or_init(Default::default)
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    custom.entry(id).or_insert_with(|| match id.custom_font() {
        Some(_) => Box::leak(Box::new(FaceData::new(id))),
        None => font_data(FontId::from(GuiFontFace::DEFAULT)),
    })
}
