use std::collections::HashMap;
use std::sync::{Mutex, OnceLock};

use skrifa::raw::TableProvider;

use asterune_core_types::assets;

use crate::CustomFont;

pub const MAX_CUSTOM_FONTS: usize = 200;

pub(super) fn from_index(index: usize) -> Option<CustomFont> {
    (index < registry().lock().map_or(0, |fonts| fonts.files.len()))
        .then_some(CustomFont::from_slot(index as u8))
}

pub(super) fn bytes(font: CustomFont) -> &'static [u8] {
    registry()
        .lock()
        .ok()
        .and_then(|fonts| fonts.files.get(font.index()).map(|file| file.bytes))
        .unwrap_or(&[])
}

pub(super) fn source(font: CustomFont) -> String {
    registry()
        .lock()
        .ok()
        .and_then(|fonts| {
            fonts
                .files
                .get(font.index())
                .map(|file| file.source.clone())
        })
        .unwrap_or_default()
}

pub(super) fn weight(font: CustomFont) -> u32 {
    registry()
        .lock()
        .ok()
        .and_then(|fonts| fonts.files.get(font.index()).map(|file| file.weight))
        .unwrap_or(400)
}

struct File {
    source: String,
    bytes: &'static [u8],
    weight: u32,
}

#[derive(Default)]
struct Registry {
    files: Vec<File>,
    named: HashMap<String, (u64, Result<CustomFont, String>)>,
}

fn registry() -> &'static Mutex<Registry> {
    static REGISTRY: OnceLock<Mutex<Registry>> = OnceLock::new();
    REGISTRY.get_or_init(Default::default)
}

pub fn custom_font(source: &str) -> Option<CustomFont> {
    let source = source.trim();
    if source.is_empty() {
        return None;
    }
    thread_local! {
        static SEEN: std::cell::RefCell<HashMap<String, (u64, Option<CustomFont>)>> =
            std::cell::RefCell::new(HashMap::new());
    }
    let generation = assets::library_generation();
    if let Some(found) = SEEN.with(|seen| {
        seen.borrow()
            .get(source)
            .filter(|(at, _)| *at == generation)
            .map(|(_, font)| *font)
    }) {
        return found;
    }
    let font = lookup(source, generation).ok();
    SEEN.with(|seen| {
        let mut seen = seen.borrow_mut();
        if seen.len() > 256 {
            seen.clear();
        }
        seen.insert(source.to_owned(), (generation, font));
    });
    font
}

pub fn custom_font_error(source: &str) -> Option<String> {
    let source = source.trim();
    if source.is_empty() {
        return None;
    }
    lookup(source, assets::library_generation()).err()
}

fn lookup(source: &str, generation: u64) -> Result<CustomFont, String> {
    let mut fonts = registry()
        .lock()
        .map_err(|_| "the font registry is unavailable".to_owned())?;
    if let Some((at, found)) = fonts.named.get(source)
        && (*at == generation || found.is_ok())
    {
        return found.clone();
    }
    let found = read(source).and_then(|bytes| {
        if let Some(index) = fonts
            .files
            .iter()
            .position(|file| file.bytes == bytes.as_slice())
        {
            return Ok(CustomFont::from_slot(index as u8));
        }
        if fonts.files.len() >= MAX_CUSTOM_FONTS {
            return Err(format!("more than {MAX_CUSTOM_FONTS} fonts are in use"));
        }
        let weight = check(&bytes)?;
        let bytes: &'static [u8] = Box::leak(bytes.into_boxed_slice());
        fonts.files.push(File {
            source: source.to_owned(),
            bytes,
            weight,
        });
        Ok(CustomFont::from_slot((fonts.files.len() - 1) as u8))
    });
    fonts
        .named
        .insert(source.to_owned(), (generation, found.clone()));
    found
}

pub const BUILTIN_SCHEME: &str = "builtin://fonts/";

const BUILTIN_FONTS: &[(&str, &[u8])] = &[
    (
        "BricolageGrotesque-SemiBold.ttf",
        include_bytes!("../../assets/fonts/BricolageGrotesque-SemiBold.ttf"),
    ),
    (
        "BricolageGrotesque-Bold.ttf",
        include_bytes!("../../assets/fonts/BricolageGrotesque-Bold.ttf"),
    ),
    (
        "FunnelDisplay-SemiBold.ttf",
        include_bytes!("../../assets/fonts/FunnelDisplay-SemiBold.ttf"),
    ),
];

pub fn builtin_fonts() -> impl Iterator<Item = String> {
    BUILTIN_FONTS
        .iter()
        .map(|(file, _)| format!("{BUILTIN_SCHEME}{file}"))
}

fn read(source: &str) -> Result<Vec<u8>, String> {
    use asterune_core_types::assets::{AssetError, AssetKind};
    if let Some(file) = source.strip_prefix(BUILTIN_SCHEME) {
        return BUILTIN_FONTS
            .iter()
            .find(|(name, _)| *name == file)
            .map(|(_, bytes)| bytes.to_vec())
            .ok_or_else(|| {
                let known: Vec<&str> = BUILTIN_FONTS.iter().map(|(name, _)| *name).collect();
                format!("{source:?} is not a built-in font ({})", known.join(", "))
            });
    }
    match assets::read_content(source, AssetKind::Font) {
        Err(AssetError::NotAnAsset) => {}
        result => return result.map_err(|error| error.to_string()),
    }
    let path = asterune_fs::path::from_file_url(source).unwrap_or(source);
    if !asterune_platform::fs::is_absolute(path) {
        return Err(format!(
            "{source:?} is not a font: name an asset (asset://fonts/Name.ttf)"
        ));
    }
    assets::read_limited(std::path::Path::new(path), AssetKind::Font.max_bytes())
        .map_err(|error| error.to_string())
}

pub fn check(bytes: &[u8]) -> Result<u32, String> {
    let font = skrifa::FontRef::new(bytes)
        .map_err(|error| format!("not a TrueType or OpenType font ({error})"))?;
    font.head()
        .map_err(|_| "the font has no head table".to_owned())?;
    font.hhea()
        .map_err(|_| "the font has no hhea table".to_owned())?;
    font.maxp()
        .map_err(|_| "the font has no maxp table".to_owned())?;
    if font.cmap().is_err() {
        return Err("the font maps no characters (no cmap table)".to_owned());
    }
    let weight = font
        .os2()
        .map(|os2| u32::from(os2.us_weight_class()))
        .unwrap_or(400);
    Ok(weight.clamp(100, 900))
}
