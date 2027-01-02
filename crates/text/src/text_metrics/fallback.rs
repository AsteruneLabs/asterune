#[cfg(not(target_family = "wasm"))]
use std::sync::OnceLock;
use std::sync::atomic::{AtomicU8, AtomicU64, Ordering};

use super::system::{self, FontFile};
use super::{GuiFontFace, custom, font_bytes};

#[derive(Clone, Copy, Debug, Eq, Hash, Ord, PartialEq, PartialOrd)]
pub struct FontId(u8);

impl FontId {
    pub(super) const SYSTEM_START: usize = GuiFontFace::ALL.len() + FALLBACK_COUNT;
    pub const COUNT: usize = Self::SYSTEM_START + GuiFontFace::ALL.len();

    pub fn index(self) -> usize {
        usize::from(self.0)
    }

    pub(super) fn custom(font: crate::CustomFont) -> FontId {
        FontId((Self::COUNT + font.index()) as u8)
    }

    pub fn custom_font(self) -> Option<crate::CustomFont> {
        self.index()
            .checked_sub(Self::COUNT)
            .and_then(custom::from_index)
    }

    pub fn face(self) -> Option<GuiFontFace> {
        if let Some(font) = self.custom_font() {
            return Some(GuiFontFace::Custom(font));
        }
        if let Some(at) = self.index().checked_sub(Self::SYSTEM_START) {
            return GuiFontFace::ALL.get(at).map(|face| face.on_system());
        }
        GuiFontFace::ALL.get(self.index()).copied()
    }

    pub fn file(self) -> FontFile {
        if let Some(GuiFontFace::System(face)) = self.face()
            && let Some(file) = system::file(face)
        {
            return file;
        }
        FontFile {
            bytes: self.bytes(),
            index: 0,
            axes: &[],
        }
    }

    fn bytes(self) -> &'static [u8] {
        match self.face() {
            Some(face) => font_bytes(face),
            None if self.index() >= Self::COUNT => &[],
            #[cfg(target_family = "wasm")]
            None => page::bytes(self).unwrap_or_default(),
            #[cfg(not(target_family = "wasm"))]
            None => {
                let at = self.index() - GuiFontFace::ALL.len();
                static UNPACKED: [OnceLock<&'static [u8]>; FALLBACK_COUNT] =
                    [const { OnceLock::new() }; FALLBACK_COUNT];
                UNPACKED[at].get_or_init(|| {
                    let bytes = zstd::stream::decode_all(FALLBACKS[at].packed)
                        .expect("bundled fallback font must unpack");
                    Box::leak(bytes.into_boxed_slice())
                })
            }
        }
    }

    pub(super) fn is_here(self) -> bool {
        #[cfg(target_family = "wasm")]
        if self.face().is_none() {
            return page::bytes(self).is_some();
        }
        true
    }

    #[cfg(test)]
    pub(super) fn all() -> impl Iterator<Item = FontId> {
        (0..Self::COUNT).map(|index| FontId(index as u8))
    }
}

impl From<GuiFontFace> for FontId {
    fn from(face: GuiFontFace) -> FontId {
        match face {
            GuiFontFace::Custom(font) => FontId::custom(font),
            GuiFontFace::System(face) if !system::is_used(face) => face.bundled().into(),
            face => FontId(face.index() as u8),
        }
    }
}

#[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
pub enum FallbackScript {
    Arabic,
    Hebrew,
    Japanese,
    Korean,
    SimplifiedChinese,
    TraditionalChinese,
    Symbols,
}

struct Fallback {
    script: FallbackScript,
    weight: u32,
    #[cfg(target_family = "wasm")]
    file: &'static str,
    #[cfg(not(target_family = "wasm"))]
    packed: &'static [u8],
}

macro_rules! fallbacks {
    ($(($script:ident, $weight:literal, $file:literal)),+ $(,)?) => {
        [$(Fallback {
            script: FallbackScript::$script,
            weight: $weight,
            #[cfg(target_family = "wasm")]
            file: concat!($file, ".ttf.zst"),
            #[cfg(not(target_family = "wasm"))]
            packed: include_bytes!(concat!("../../assets/fonts/fallback/", $file, ".ttf.zst")),
        }),+]
    };
}

const FALLBACK_COUNT: usize = 20;

static FALLBACKS: [Fallback; FALLBACK_COUNT] = fallbacks![
    (Arabic, 300, "IBMPlexSansArabic-Light"),
    (Arabic, 400, "IBMPlexSansArabic-Regular"),
    (Arabic, 500, "IBMPlexSansArabic-Medium"),
    (Arabic, 600, "IBMPlexSansArabic-SemiBold"),
    (Arabic, 700, "IBMPlexSansArabic-Bold"),
    (Hebrew, 300, "IBMPlexSansHebrew-Light"),
    (Hebrew, 400, "IBMPlexSansHebrew-Regular"),
    (Hebrew, 500, "IBMPlexSansHebrew-Medium"),
    (Hebrew, 600, "IBMPlexSansHebrew-SemiBold"),
    (Hebrew, 700, "IBMPlexSansHebrew-Bold"),
    (Japanese, 400, "IBMPlexSansJP-Regular"),
    (Japanese, 600, "IBMPlexSansJP-SemiBold"),
    (Korean, 400, "IBMPlexSansKR-Regular"),
    (Korean, 600, "IBMPlexSansKR-SemiBold"),
    (SimplifiedChinese, 400, "IBMPlexSansSC-Regular"),
    (SimplifiedChinese, 600, "IBMPlexSansSC-SemiBold"),
    (TraditionalChinese, 400, "IBMPlexSansTC-Regular"),
    (TraditionalChinese, 600, "IBMPlexSansTC-SemiBold"),
    (Symbols, 400, "InterKeys-Regular"),
    (Symbols, 600, "InterKeys-SemiBold"),
];

#[cfg(target_family = "wasm")]
pub mod page {
    use std::sync::OnceLock;
    use std::sync::atomic::{AtomicU32, Ordering};

    use super::{FALLBACK_COUNT, FALLBACKS, FontId, GENERATION};
    use crate::GuiFontFace;

    static HERE: [OnceLock<&'static [u8]>; FALLBACK_COUNT] =
        [const { OnceLock::new() }; FALLBACK_COUNT];
    static WANTED: AtomicU32 = AtomicU32::new(0);
    static TAKEN: AtomicU32 = AtomicU32::new(0);

    fn place(font: FontId) -> usize {
        font.index() - GuiFontFace::ALL.len()
    }

    pub(super) fn bytes(font: FontId) -> Option<&'static [u8]> {
        let at = place(font);
        let here = HERE[at].get().copied();
        if here.is_none() {
            WANTED.fetch_or(1 << at, Ordering::Relaxed);
        }
        here
    }

    pub fn wanted() -> impl Iterator<Item = (FontId, &'static str)> {
        let wanted = WANTED.swap(0, Ordering::Relaxed);
        let new = wanted & !TAKEN.fetch_or(wanted, Ordering::Relaxed);
        (0..FALLBACK_COUNT)
            .filter(move |at| new & (1 << at) != 0)
            .map(|at| {
                let font = FontId((GuiFontFace::ALL.len() + at) as u8);
                (font, FALLBACKS[at].file)
            })
    }

    pub fn arrived(font: FontId, packed: &[u8]) -> Result<(), String> {
        let bytes = zstd::stream::decode_all(packed).map_err(|error| error.to_string())?;
        skrifa::FontRef::new(&bytes).map_err(|error| error.to_string())?;
        let _ = HERE[place(font)].set(Box::leak(bytes.into_boxed_slice()));
        GENERATION.fetch_add(1, Ordering::Relaxed);
        Ok(())
    }
}

/// Lower is the closer stand-in, as CSS picks weights.
pub(super) fn weight_rank(wanted: u32, weight: u32) -> (bool, u32) {
    let wrong_side = if wanted > 500 {
        weight < wanted
    } else {
        weight > wanted
    };
    (wrong_side, weight.abs_diff(wanted))
}

pub fn fallback_font(script: FallbackScript, face: GuiFontFace) -> FontId {
    let (at, _) = FALLBACKS
        .iter()
        .enumerate()
        .filter(|(_, fallback)| fallback.script == script)
        .min_by_key(|(_, fallback)| weight_rank(face.weight(), fallback.weight))
        .expect("every fallback script has a font");
    FontId((GuiFontFace::ALL.len() + at) as u8)
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(super) enum Writing {
    Arabic,
    Hebrew,
    Kana,
    Hangul,
    Han,
}

impl Writing {
    pub(super) fn of(character: char) -> Option<Writing> {
        let code = u32::from(character);
        Some(match code {
            0x0590..=0x05FF | 0xFB1D..=0xFB4F => Writing::Hebrew,
            0x0600..=0x06FF
            | 0x0750..=0x077F
            | 0x0870..=0x08FF
            | 0xFB50..=0xFDFF
            | 0xFE70..=0xFEFF
            | 0x10EC0..=0x10EFF => Writing::Arabic,
            0x1100..=0x11FF
            | 0x3130..=0x318F
            | 0xA960..=0xA97F
            | 0xAC00..=0xD7FF
            | 0xFFA0..=0xFFDC => Writing::Hangul,
            0x3040..=0x30FF | 0x31F0..=0x31FF | 0xFF66..=0xFF9F | 0x1B000..=0x1B16F => {
                Writing::Kana
            }
            0x2E80..=0x2FDF
            | 0x2FF0..=0x303F
            | 0x3100..=0x312F
            | 0x3190..=0x31EF
            | 0x3200..=0x33FF
            | 0x3400..=0x4DBF
            | 0x4E00..=0x9FFF
            | 0xF900..=0xFAFF
            | 0xFE10..=0xFE1F
            | 0xFE30..=0xFE4F
            | 0xFF00..=0xFF65
            | 0xFFE0..=0xFFEE
            | 0x20000..=0x3FFFF => Writing::Han,
            _ => return None,
        })
    }

    pub(super) fn scripts(self, han: FallbackScript) -> &'static [FallbackScript] {
        use FallbackScript::*;
        match self {
            Writing::Arabic => &[Arabic],
            Writing::Hebrew => &[Hebrew],
            Writing::Hangul => &[Korean],
            Writing::Kana => &[Japanese, TraditionalChinese, SimplifiedChinese],
            Writing::Han => match han {
                Japanese => &[Japanese, TraditionalChinese, SimplifiedChinese, Korean],
                Korean => &[Korean, TraditionalChinese, Japanese, SimplifiedChinese],
                TraditionalChinese => &[TraditionalChinese, SimplifiedChinese, Japanese, Korean],
                _ => &[SimplifiedChinese, TraditionalChinese, Japanese, Korean],
            },
        }
    }
}

#[derive(Clone, Copy, Debug, Default, Eq, Hash, PartialEq)]
pub enum HanRegion {
    #[default]
    SimplifiedChinese,
    TraditionalChinese,
    Japanese,
    Korean,
}

impl HanRegion {
    pub(super) fn script(self) -> FallbackScript {
        match self {
            HanRegion::SimplifiedChinese => FallbackScript::SimplifiedChinese,
            HanRegion::TraditionalChinese => FallbackScript::TraditionalChinese,
            HanRegion::Japanese => FallbackScript::Japanese,
            HanRegion::Korean => FallbackScript::Korean,
        }
    }

    pub fn for_language(tag: &str) -> Option<HanRegion> {
        let parts: Vec<String> = tag
            .split(['-', '_', '.'])
            .map(str::to_ascii_lowercase)
            .collect();
        let has = |part: &str| parts.iter().skip(1).any(|candidate| candidate == part);
        match parts.first().map(String::as_str) {
            Some("ja") => Some(HanRegion::Japanese),
            Some("ko") => Some(HanRegion::Korean),
            Some("zh" | "yue") => {
                if has("hans") {
                    Some(HanRegion::SimplifiedChinese)
                } else if has("hant") || has("tw") || has("hk") || has("mo") || parts[0] == "yue" {
                    Some(HanRegion::TraditionalChinese)
                } else {
                    Some(HanRegion::SimplifiedChinese)
                }
            }
            _ => None,
        }
    }
}

static HAN_REGION: AtomicU8 = AtomicU8::new(0);
static GENERATION: AtomicU64 = AtomicU64::new(0);

pub fn set_han_region(region: HanRegion) {
    let value = region as u8;
    if HAN_REGION.swap(value, Ordering::Relaxed) != value {
        fonts_changed();
    }
}

pub(super) fn fonts_changed() {
    GENERATION.fetch_add(1, Ordering::Relaxed);
}

pub fn han_region() -> HanRegion {
    match HAN_REGION.load(Ordering::Relaxed) {
        1 => HanRegion::TraditionalChinese,
        2 => HanRegion::Japanese,
        3 => HanRegion::Korean,
        _ => HanRegion::SimplifiedChinese,
    }
}

pub fn fallback_generation() -> u64 {
    GENERATION.load(Ordering::Relaxed)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn weight_resolution_matches_css() {
        let weight = |script, face| {
            let font = fallback_font(script, face);
            FALLBACKS[font.index() - GuiFontFace::ALL.len()].weight
        };
        use FallbackScript::*;
        assert_eq!(weight(Arabic, GuiFontFace::Medium), 500);
        assert_eq!(weight(Arabic, GuiFontFace::Italic), 400);
        assert_eq!(weight(Japanese, GuiFontFace::Light), 400);
        assert_eq!(weight(Japanese, GuiFontFace::Medium), 400);
        assert_eq!(weight(Japanese, GuiFontFace::SemiBold), 600);
        assert_eq!(weight(Japanese, GuiFontFace::Bold), 600);
        assert_eq!(weight(Korean, GuiFontFace::MonoSemiBold), 600);
    }

    #[test]
    fn every_fallback_unpacks_into_font() {
        for font in FontId::all().filter(|font| font.face().is_none()) {
            assert!(
                skrifa::FontRef::new(font.file().bytes).is_ok(),
                "{font:?} is not a font"
            );
        }
    }

    #[test]
    fn language_tags_name_han_region() {
        assert_eq!(HanRegion::for_language("ja"), Some(HanRegion::Japanese));
        assert_eq!(
            HanRegion::for_language("zh-Hant"),
            Some(HanRegion::TraditionalChinese)
        );
        assert_eq!(
            HanRegion::for_language("zh_TW.UTF-8"),
            Some(HanRegion::TraditionalChinese)
        );
        assert_eq!(
            HanRegion::for_language("zh-Hans-HK"),
            Some(HanRegion::SimplifiedChinese),
            "the script outranks the region"
        );
        assert_eq!(
            HanRegion::for_language("zh-CN"),
            Some(HanRegion::SimplifiedChinese)
        );
        assert_eq!(HanRegion::for_language("ko-KR"), Some(HanRegion::Korean));
        assert_eq!(HanRegion::for_language("en-US"), None);
    }

    #[test]
    fn fallback_fonts_are_embedded_once() {
        let program = asterune_platform::fs::read(std::env::current_exe().unwrap()).unwrap();
        for fallback in &FALLBACKS {
            let sample = &fallback.packed[fallback.packed.len() / 2..][..64];
            let copies = program.windows(64).filter(|bytes| *bytes == sample).count();
            assert_eq!(copies, 1, "{:?} {}", fallback.script, fallback.weight);
        }
    }
}
