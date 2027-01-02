//! Writes a picture of interface text: the engine's own look on the left, the system's on the right.

use asterune_text::raster::{GlyphRasterizer, GlyphRequest, TextTone};
use asterune_text::{GuiFontFace, TextStyle, layout_text, set_system_fonts};
use image::{Rgb, RgbImage};

const COLUMN: u32 = 380;
const ROW: u32 = 24;
const ROWS: [(GuiFontFace, u16, &str); 7] = [
    (
        GuiFontFace::Regular,
        11,
        "Explorer  Inspector  Assets  Output  0123456789",
    ),
    (
        GuiFontFace::Regular,
        12,
        "The quick brown fox jumps over the lazy dog",
    ),
    (
        GuiFontFace::Regular,
        13,
        "The quick brown fox jumps over the lazy dog",
    ),
    (
        GuiFontFace::Medium,
        13,
        "Collision group  Cast shadows  Roughness",
    ),
    (GuiFontFace::SemiBold, 14, "Lighting and materials"),
    (GuiFontFace::Mono, 13, "local part = Instance.new(\"Part\")"),
    (GuiFontFace::Regular, 13, "日本語 한국어 العربية עברית"),
];
const COLORS: [([f32; 3], [f32; 3]); 2] = [([0.11; 3], [0.88; 3]), ([0.97; 3], [0.13; 3])];

fn corrected(tone: TextTone, coverage: f32, size: f32, ink: [f32; 3]) -> f32 {
    let dot = |weights: [f32; 3]| ink.iter().zip(weights).map(|(a, b)| a * b).sum::<f32>();
    let smoothstep = |from: f32, to: f32, at: f32| {
        let t = ((at - from) / (to - from)).clamp(0.0, 1.0);
        t * t * (3.0 - 2.0 * t)
    };
    match tone {
        TextTone::Engine => {
            let light = smoothstep(0.35, 0.75, dot([0.2126, 0.7152, 0.0722]));
            coverage.powf(1.0 - 0.1 * light * (1.0 - smoothstep(14.0, 32.0, size)))
        }
        TextTone::System {
            gamma_ratios: g,
            contrast,
        } => {
            let contrast = contrast * (4.0 * (0.75 - dot([0.30, 0.59, 0.11]))).clamp(0.0, 1.0);
            let a = coverage * (contrast + 1.0) / (coverage * contrast + 1.0);
            let f = dot([0.25, 0.5, 0.25]);
            a + a * (1.0 - a) * ((g[0] * f + g[1]) * a + (g[2] * f + g[3]))
        }
    }
}

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let path = std::env::args()
        .nth(1)
        .ok_or("usage: text_specimen <file.png>")?;
    set_system_fonts(true);
    let block = ROW * ROWS.len() as u32 + 16;
    let blocks = COLORS.len() as u32;
    let mut picture = RgbImage::new(COLUMN * 2 * 2, block * blocks * 3);
    for (column, system) in [false, true].into_iter().enumerate() {
        let mut rasterizer = GlyphRasterizer::with_system_text(system)?;
        let tone = rasterizer.tone();
        println!("{}: {tone:?}", if system { "right" } else { "left" });
        let mut down = 0;
        for scale in [1, 2] {
            for (paper, ink) in COLORS {
                let (left, width) = (column as u32 * COLUMN * 2, COLUMN * 2);
                for y in down..down + block * scale {
                    for x in left..left + width {
                        picture.put_pixel(x, y, Rgb(paper.map(|v| (v * 255.0) as u8)));
                    }
                }
                for (row, (face, size, text)) in ROWS.into_iter().enumerate() {
                    let face = if system { face.on_system() } else { face };
                    let mut style = TextStyle::from_face(face, f32::from(size));
                    let size = size * scale as u16;
                    style.font_size = size;
                    style.letter_spacing *= scale as f32;
                    let baseline = down + (8 + ROW * row as u32 + 17) * scale;
                    let layout = layout_text(text, style, None);
                    for glyph in &layout.lines[0].glyphs {
                        let quarters = ((12 * scale) as f32 + glyph.x) * 4.0;
                        let quarters = quarters.round() as i32;
                        let Some(mask) = rasterizer.rasterize(GlyphRequest {
                            font: glyph.font,
                            glyph_id: glyph.glyph_id,
                            font_size: size,
                            offset: (quarters % 4 * 4) as u8,
                            ink: rasterizer.ink_level(ink),
                        }) else {
                            continue;
                        };
                        for (at, coverage) in mask.coverage.iter().enumerate() {
                            let x = quarters / 4 + mask.left + (at as u32 % mask.width) as i32;
                            let y = baseline as i32 + glyph.y.round() as i32 - mask.top
                                + (at as u32 / mask.width) as i32;
                            if *coverage == 0 || !(0..width as i32).contains(&x) {
                                continue;
                            }
                            let alpha =
                                corrected(tone, f32::from(*coverage) / 255.0, f32::from(size), ink);
                            let pixel = picture.get_pixel_mut(left + x as u32, y as u32);
                            for (value, ink) in pixel.0.iter_mut().zip(ink) {
                                let under = f32::from(*value) / 255.0;
                                *value = ((under + (ink - under) * alpha) * 255.0).round() as u8;
                            }
                        }
                    }
                }
                down += block * scale;
            }
        }
    }
    picture.save(path)?;
    Ok(())
}
