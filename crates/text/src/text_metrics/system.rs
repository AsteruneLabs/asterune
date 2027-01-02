use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::OnceLock;
use std::sync::atomic::{AtomicBool, Ordering};

use skrifa::{FontRef, MetadataProvider, Tag};

use super::GuiFontFace;
use crate::SystemFace;

const WEIGHT: Tag = Tag::new(b"wght");
const OPTICAL_SIZE: Tag = Tag::new(b"opsz");
const FACES: usize = GuiFontFace::ALL.len();

#[derive(Clone, Copy, Debug)]
pub struct FontFile {
    pub bytes: &'static [u8],
    /// The font's place in a collection file.
    pub index: u32,
    /// Where a variable font's axes are set.
    pub axes: &'static [(Tag, f32)],
}

type Fonts = [Option<FontFile>; FACES];

#[derive(Clone, Debug, PartialEq)]
struct Source {
    path: PathBuf,
    index: u32,
    weight: u32,
}

type Sources = [Option<Source>; FACES];

static WANTED: AtomicBool = AtomicBool::new(false);
static FONTS: OnceLock<Fonts> = OnceLock::new();

/// Draws interface text in the operating system's fonts, or the bundled ones. The system's are
/// read in the background, and the first text to need one waits for them.
pub fn set_system_fonts(on: bool) {
    if WANTED.swap(on, Ordering::Relaxed) == on {
        return;
    }
    super::fallback::fonts_changed();
    if on {
        let _ = std::thread::Builder::new()
            .name("system-fonts".to_owned())
            .spawn(|| fonts().iter().flatten().count());
    }
}

pub(super) fn is_used(face: SystemFace) -> bool {
    WANTED.load(Ordering::Relaxed) && fonts()[face.index()].is_some()
}

/// Also answers after a switch back to the bundled fonts, for text laid out before it.
pub(super) fn file(face: SystemFace) -> Option<FontFile> {
    FONTS.get()?[face.index()]
}

fn fonts() -> &'static Fonts {
    FONTS.get_or_init(|| load(find()))
}

fn load(sources: Sources) -> Fonts {
    let mut files: HashMap<PathBuf, Option<&'static [u8]>> = HashMap::new();
    let mut fonts = sources.map(|source| {
        let source = source?;
        let bytes = (*files.entry(source.path.clone()).or_insert_with(|| {
            let bytes = asterune_platform::fs::read(&source.path).ok()?;
            Some(Box::leak(bytes.into_boxed_slice()))
        }))?;
        open(bytes, source.index, source.weight)
    });
    let same_width = fonts[GuiFontFace::Mono.index()].and_then(|font| cell(&font));
    for face in GuiFontFace::ALL
        .into_iter()
        .filter(|face| face.monospaced())
    {
        let slot = &mut fonts[face.index()];
        if same_width.is_none() || slot.and_then(|font| cell(&font)) != same_width {
            *slot = None;
        }
    }
    for face in GuiFontFace::ALL {
        let regular = GuiFontFace::resolve(400, false, face.monospaced());
        fonts[face.index()] =
            fonts[regular.index()].and(fonts[face.index()].or(fonts[regular.index()]));
    }
    fonts
}

fn open(bytes: &'static [u8], index: u32, weight: u32) -> Option<FontFile> {
    super::custom::check_at(bytes, index).ok()?;
    let font = FontRef::from_index(bytes, index).ok()?;
    let outlines = font.outline_glyphs();
    let charmap = font.charmap();
    let draws = |character: char| {
        charmap
            .map(character)
            .is_some_and(|glyph| outlines.get(glyph).is_some())
    };
    if !(' '..='~').all(draws) {
        return None;
    }
    let axes: Vec<(Tag, f32)> = font
        .axes()
        .iter()
        .filter_map(|axis| {
            let value = match axis.tag() {
                WEIGHT => weight as f32,
                OPTICAL_SIZE => TEXT_OPTICAL_SIZE?,
                _ => return None,
            };
            Some((axis.tag(), value.clamp(axis.min_value(), axis.max_value())))
        })
        .collect();
    Some(FontFile {
        bytes,
        index,
        axes: Box::leak(axes.into_boxed_slice()),
    })
}

/// The one width every letter has, if they share one.
fn cell(font: &FontFile) -> Option<u32> {
    let face = FontRef::from_index(font.bytes, font.index).ok()?;
    let location = face.axes().location(font.axes.iter().copied());
    let metrics = face.glyph_metrics(skrifa::instance::Size::new(1000.0), &location);
    let mut widths = (' '..='~').map(|character| {
        let width = metrics.advance_width(face.charmap().map(character)?)?;
        Some(width.round() as u32)
    });
    let first = widths.next()??;
    widths.all(|width| width == Some(first)).then_some(first)
}

#[cfg(any(windows, target_os = "macos"))]
fn sources(name: impl Fn(GuiFontFace) -> Option<(PathBuf, u32)>) -> Sources {
    GuiFontFace::ALL.map(|face| {
        let (path, weight) = name(face)?;
        Some(Source {
            path,
            index: 0,
            weight,
        })
    })
}

/// San Francisco's cut for text, which macOS uses up to 17 points.
#[cfg(target_os = "macos")]
const TEXT_OPTICAL_SIZE: Option<f32> = Some(17.0);

#[cfg(target_os = "macos")]
fn find() -> Sources {
    sources(|face| {
        let file = match face {
            GuiFontFace::Italic => "SFNSItalic.ttf",
            GuiFontFace::Mono | GuiFontFace::MonoSemiBold => "SFNSMono.ttf",
            GuiFontFace::MonoItalic => "SFNSMonoItalic.ttf",
            _ => "SFNS.ttf",
        };
        Some((
            PathBuf::from("/System/Library/Fonts").join(file),
            face.weight(),
        ))
    })
}

/// "Segoe UI Variable Text".
#[cfg(windows)]
const TEXT_OPTICAL_SIZE: Option<f32> = Some(10.5);

#[cfg(windows)]
fn find() -> Sources {
    let Some(windows) = std::env::var_os("SystemRoot") else {
        return Default::default();
    };
    let fonts = PathBuf::from(windows).join("Fonts");
    let variable = fonts.join("SegUIVar.ttf");
    let modern = variable.is_file();
    sources(|face| {
        let file = match face {
            GuiFontFace::Italic => "segoeuii.ttf",
            GuiFontFace::Mono => "consola.ttf",
            GuiFontFace::MonoSemiBold => "consolab.ttf",
            GuiFontFace::MonoItalic => "consolai.ttf",
            _ if modern => return Some((variable.clone(), face.weight())),
            GuiFontFace::Light => "segoeuil.ttf",
            GuiFontFace::SemiBold => "seguisb.ttf",
            GuiFontFace::Bold => "segoeuib.ttf",
            _ => "segoeui.ttf",
        };
        Some((fonts.join(file), face.weight()))
    })
}

#[cfg(not(any(windows, target_os = "macos")))]
const TEXT_OPTICAL_SIZE: Option<f32> = None;

#[cfg(all(target_os = "linux", not(test)))]
fn find() -> Sources {
    desktop::find()
}

#[cfg(not(any(windows, target_os = "macos", target_os = "linux", test)))]
fn find() -> Sources {
    Default::default()
}

/// A font unlike the bundled one, so tests here do not depend on the computer's settings.
#[cfg(all(test, not(any(windows, target_os = "macos"))))]
fn find() -> Sources {
    GuiFontFace::ALL.map(|face| {
        let style = match face {
            GuiFontFace::SemiBold => "SemiBold",
            GuiFontFace::Regular | GuiFontFace::Bold => "Bold",
            _ => return None,
        };
        Some(Source {
            path: PathBuf::from(env!("CARGO_MANIFEST_DIR"))
                .join(format!("assets/fonts/BricolageGrotesque-{style}.ttf")),
            index: 0,
            weight: face.weight(),
        })
    })
}

#[cfg(target_os = "linux")]
mod desktop;

#[cfg(test)]
mod tests;
