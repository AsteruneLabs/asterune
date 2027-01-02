use super::{GlyphMask, GlyphRasterizer, GlyphRequest};
use crate::{GuiFontFace, TextStyle, layout_text};

fn request(text: &str, face: GuiFontFace, font_size: u16) -> GlyphRequest {
    let glyph = &layout_text(text, TextStyle::new(face, font_size), None).lines[0].glyphs[0];
    GlyphRequest {
        font: glyph.font,
        glyph_id: glyph.glyph_id,
        font_size,
        offset: 0,
        ink: 0,
    }
}

fn weight(mask: &GlyphMask) -> f32 {
    mask.coverage.iter().map(|&value| f32::from(value)).sum()
}

fn center_x(mask: &GlyphMask) -> f32 {
    let moment: f32 = mask
        .coverage
        .iter()
        .enumerate()
        .map(|(at, &value)| (at as u32 % mask.width) as f32 * f32::from(value))
        .sum();
    mask.left as f32 + 0.5 + moment / weight(mask)
}

/// Left, top, right and bottom of the pixels that are at least a quarter covered.
fn ink_box(mask: &GlyphMask) -> [i32; 4] {
    let mut ink = [i32::MAX, i32::MIN, i32::MIN, i32::MAX];
    for (at, _) in mask.coverage.iter().enumerate().filter(|(_, v)| **v >= 64) {
        let x = mask.left + (at as u32 % mask.width) as i32;
        let y = mask.top - (at as u32 / mask.width) as i32;
        ink = [ink[0].min(x), ink[1].max(y), ink[2].max(x), ink[3].min(y)];
    }
    ink
}

#[test]
fn offset_moves_glyph_right() {
    for system in [false, true] {
        let mut rasterizer = GlyphRasterizer::with_system_text(system).unwrap();
        let at = request("o", GuiFontFace::Regular, 14);
        let still = rasterizer.rasterize(at).unwrap();
        let moved = rasterizer
            .rasterize(GlyphRequest { offset: 8, ..at })
            .unwrap();
        let distance = center_x(&moved) - center_x(&still);
        assert!((distance - 0.5).abs() < 0.1, "moved by {distance}");
    }
}

#[test]
fn blank_glyph_has_no_mask() {
    for system in [false, true] {
        let mut rasterizer = GlyphRasterizer::with_system_text(system).unwrap();
        let blank = request(" ", GuiFontFace::Regular, 14);
        assert_eq!(rasterizer.rasterize(blank), None);
    }
}

#[cfg(any(windows, target_os = "macos"))]
fn system() -> super::system::Rasterizer {
    super::system::Rasterizer::new().expect("the system's text library must open")
}

fn samples() -> impl Iterator<Item = (String, GlyphRequest)> {
    [
        GuiFontFace::Regular,
        GuiFontFace::SemiBold,
        GuiFontFace::Italic,
        GuiFontFace::Mono,
    ]
    .into_iter()
    .flat_map(|face| [11, 13, 26, 64, 220].map(|size| (face, size)))
    .flat_map(|(face, size)| {
        ["H", "g", "j", "W", "É", "語", "م"]
            .map(|text| (format!("{text} {face:?} {size}"), request(text, face, size)))
    })
}

fn assert_follows_outlines(mut rasterize: impl FnMut(GlyphRequest) -> Option<GlyphMask>) {
    use skrifa::MetadataProvider;
    use skrifa::instance::{LocationRef, Size};

    let mut wrong = Vec::new();
    for (name, at) in samples() {
        let outline = skrifa::FontRef::new(at.font.bytes())
            .unwrap()
            .glyph_metrics(Size::new(f32::from(at.font_size)), LocationRef::default())
            .bounds(skrifa::GlyphId::from(at.glyph_id))
            .unwrap();
        let Some(mask) = rasterize(at) else {
            wrong.push(format!("{name} drew nothing"));
            continue;
        };
        let [left, top, right, bottom] = ink_box(&mask).map(|edge| edge as f32);
        let edges = [
            left - outline.x_min,
            top - outline.y_max,
            right + 1.0 - outline.x_max,
            bottom - 1.0 - outline.y_min,
        ];
        if edges.iter().any(|edge| edge.abs() > 1.25) {
            wrong.push(format!("{name} is off by {edges:?}"));
        }
    }
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
}

#[test]
fn bundled_glyphs_follow_font_outlines() {
    let mut bundled = GlyphRasterizer::with_system_text(false).unwrap();
    assert_follows_outlines(|at| bundled.rasterize(at));
}

#[cfg(windows)]
#[test]
fn system_glyphs_follow_font_outlines() {
    let mut system = system();
    assert_follows_outlines(|at| system.rasterize(at).ok().flatten());
}

#[cfg(target_os = "macos")]
#[test]
fn system_glyphs_follow_font_outlines() {
    let mut system = super::system::Rasterizer::with_smoothing(false).unwrap();
    assert_follows_outlines(|at| system.rasterize(at).ok().flatten());
}

#[cfg(target_os = "macos")]
#[test]
fn smoothed_glyphs_fit_their_masks() {
    let mut system = super::system::Rasterizer::with_smoothing(true).unwrap();
    let mut clipped = Vec::new();
    for (name, at) in samples() {
        for offset in [0, 12] {
            let ink = system.ink_level([1.0; 3]);
            let mask = system
                .rasterize(GlyphRequest { offset, ink, ..at })
                .ok()
                .flatten()
                .unwrap();
            let width = mask.width as usize;
            let rim = mask.coverage.iter().enumerate().filter(|(at, _)| {
                let (x, y) = (at % width, at / width);
                x == 0 || y == 0 || x + 1 == width || y + 1 == mask.height as usize
            });
            let most = rim.map(|(_, value)| *value).max().unwrap();
            if most > 0 {
                clipped.push(format!("{name} +{offset}: {most} at the rim"));
            }
        }
    }
    assert!(clipped.is_empty(), "{}", clipped.join("\n"));
}

#[cfg(any(windows, target_os = "macos"))]
#[test]
fn system_rejects_unknown_font() {
    let missing = crate::FontId::from(GuiFontFace::Custom(crate::CustomFont::from_slot(0)));
    let at = GlyphRequest {
        font: missing,
        ..request("H", GuiFontFace::Regular, 14)
    };
    assert!(system().rasterize(at).is_err());
}

#[cfg(target_os = "macos")]
#[test]
fn font_smoothing_thickens_light_ink_most() {
    use super::system::Rasterizer;
    let mut plain = Rasterizer::with_smoothing(false).unwrap();
    let mut smooth = Rasterizer::with_smoothing(true).unwrap();
    let ink = |rasterizer: &mut Rasterizer, color| {
        let at = GlyphRequest {
            ink: rasterizer.ink_level(color),
            ..request("n", GuiFontFace::Regular, 26)
        };
        weight(&rasterizer.rasterize(at).ok().flatten().unwrap())
    };
    let plain = [ink(&mut plain, [0.0; 3]), ink(&mut plain, [1.0; 3])];
    let smooth = [ink(&mut smooth, [0.0; 3]), ink(&mut smooth, [1.0; 3])];
    assert_eq!(plain[0], plain[1]);
    assert!(
        plain[0] < smooth[0] && smooth[0] < smooth[1],
        "{plain:?} {smooth:?}"
    );
}
