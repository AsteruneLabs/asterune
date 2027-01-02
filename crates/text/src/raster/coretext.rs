use std::ffi::c_void;
use std::ptr::{NonNull, null, null_mut};

use objc2_core_foundation::{
    CFData, CFDictionary, CFNumber, CFPreferencesGetAppIntegerValue, CFRetained, CFString, CGPoint,
    CGRect, kCFPreferencesCurrentApplication,
};
use objc2_core_graphics::{
    CGBitmapContextCreate, CGColorSpace, CGContext, CGDataProvider, CGFont, CGImageAlphaInfo,
};
use objc2_core_text::{CTFont, CTFontDescriptor, CTFontOrientation, kCTFontVariationAttribute};
use rustc_hash::FxHashMap;

use super::{GlyphMask, GlyphRequest, TextTone};
use crate::FontId;

const INK_LEVELS: u8 = 4;
/// Smoothing thickens glyphs by more than a pixel past their bounds.
const MARGIN: i32 = 3;

pub(super) struct Failed;

pub(super) struct Rasterizer {
    gray: CFRetained<CGColorSpace>,
    smoothing: bool,
    faces: FxHashMap<FontId, Option<CFRetained<CGFont>>>,
    sized: Option<(FontId, u16, CFRetained<CTFont>)>,
}

// Core Graphics and Core Text objects may be used from any one thread at a time.
unsafe impl Send for Rasterizer {}
unsafe impl Sync for Rasterizer {}

impl Rasterizer {
    pub(super) fn new() -> Option<Self> {
        Self::with_smoothing(smoothing_preference())
    }

    pub(super) fn with_smoothing(smoothing: bool) -> Option<Self> {
        Some(Self {
            gray: CGColorSpace::new_device_gray()?,
            smoothing,
            faces: FxHashMap::default(),
            sized: None,
        })
    }

    pub(super) fn tone(&self) -> TextTone {
        TextTone::System {
            gamma_ratios: [0.0; 4],
            contrast: 0.0,
        }
    }

    pub(super) fn ink_level(&self, [red, green, blue]: [f32; 3]) -> u8 {
        if !self.smoothing {
            return 0;
        }
        let luma = 0.2126 * red + 0.7152 * green + 0.0722 * blue;
        (luma.clamp(0.0, 1.0) * f32::from(INK_LEVELS - 1)).round() as u8
    }

    fn font(&mut self, font: FontId, size: u16) -> Option<CFRetained<CTFont>> {
        if let Some((at, sized, ready)) = &self.sized
            && (*at, *sized) == (font, size)
        {
            return Some(ready.clone());
        }
        let face = self
            .faces
            .entry(font)
            .or_insert_with(|| {
                let data = CFData::from_static_bytes(font.file().bytes);
                CGFont::with_data_provider(&*CGDataProvider::with_cf_data(Some(&data))?)
            })
            .as_deref()?;
        let mut ready = unsafe { CTFont::with_graphics_font(face, f64::from(size), null(), None) };
        let axes = font.file().axes;
        if !axes.is_empty() {
            let varied = variation(axes);
            ready = unsafe { ready.copy_with_attributes(f64::from(size), null(), Some(&varied)) };
        }
        self.sized = Some((font, size, ready.clone()));
        Some(ready)
    }

    pub(super) fn rasterize(&mut self, request: GlyphRequest) -> Result<Option<GlyphMask>, Failed> {
        Ok(self.draw(request)?.and_then(crop))
    }

    pub(super) fn draw(&mut self, request: GlyphRequest) -> Result<Option<GlyphMask>, Failed> {
        let font = self.font(request.font, request.font_size).ok_or(Failed)?;
        let mut glyph = request.glyph_id;
        let glyph = NonNull::from(&mut glyph);
        let bounds: CGRect = unsafe {
            font.bounding_rects_for_glyphs(CTFontOrientation::Horizontal, glyph, null_mut(), 1)
        };
        // An empty outline has null bounds, whose origin is infinite.
        if bounds.size.width <= 0.0 || bounds.size.height <= 0.0 {
            return Ok(None);
        }
        let offset = f64::from(request.offset_px());
        let left = (bounds.origin.x + offset).floor() as i32 - MARGIN;
        let right = (bounds.origin.x + bounds.size.width + offset).ceil() as i32 + MARGIN;
        let bottom = bounds.origin.y.floor() as i32 - MARGIN;
        let top = (bounds.origin.y + bounds.size.height).ceil() as i32 + MARGIN;
        let (width, height) = ((right - left) as usize, (top - bottom) as usize);

        let mut coverage = vec![0u8; width * height];
        let context = unsafe {
            CGBitmapContextCreate(
                coverage.as_mut_ptr().cast::<c_void>(),
                width,
                height,
                8,
                width,
                Some(&self.gray),
                CGImageAlphaInfo::Only.0,
            )
        }
        .ok_or(Failed)?;
        let target = Some(&*context);
        CGContext::set_should_antialias(target, true);
        CGContext::set_allows_font_smoothing(target, true);
        CGContext::set_should_smooth_fonts(target, self.smoothing);
        CGContext::set_allows_font_subpixel_positioning(target, true);
        CGContext::set_should_subpixel_position_fonts(target, true);
        CGContext::set_allows_font_subpixel_quantization(target, false);
        CGContext::set_should_subpixel_quantize_fonts(target, false);
        let ink = f64::from(request.ink) / f64::from(INK_LEVELS - 1);
        CGContext::set_gray_fill_color(target, ink, 1.0);
        let mut pen = CGPoint {
            x: offset - f64::from(left),
            y: -f64::from(bottom),
        };
        unsafe { font.draw_glyphs(glyph, NonNull::from(&mut pen), 1, &context) };
        drop(context);

        Ok(Some(GlyphMask {
            left,
            top,
            width: width as u32,
            height: height as u32,
            coverage,
        }))
    }
}

fn variation(axes: &[(skrifa::Tag, f32)]) -> CFRetained<CTFontDescriptor> {
    let tags: Vec<_> = axes
        .iter()
        .map(|(tag, _)| CFNumber::new_i64(i64::from(u32::from_be_bytes(tag.to_be_bytes()))))
        .collect();
    let values: Vec<_> = axes
        .iter()
        .map(|(_, value)| CFNumber::new_f64(f64::from(*value)))
        .collect();
    let tags: Vec<&CFNumber> = tags.iter().map(|tag| &**tag).collect();
    let values: Vec<&CFNumber> = values.iter().map(|value| &**value).collect();
    let axes = CFDictionary::from_slices(&tags, &values);
    unsafe {
        let attributes = CFDictionary::from_slices(&[kCTFontVariationAttribute], &[&*axes]);
        CTFontDescriptor::with_attributes(attributes.as_opaque())
    }
}

fn crop(mask: GlyphMask) -> Option<GlyphMask> {
    let width = mask.width as usize;
    let inked = |row: &[u8]| row.iter().any(|&value| value > 0);
    let rows: Vec<&[u8]> = mask.coverage.chunks_exact(width).collect();
    let first = rows.iter().position(|row| inked(row))?;
    let last = rows.iter().rposition(|row| inked(row))?;
    let rows = &rows[first..=last];
    let left = (0..width).find(|&x| rows.iter().any(|row| row[x] > 0))?;
    let right = (0..width).rfind(|&x| rows.iter().any(|row| row[x] > 0))?;
    Some(GlyphMask {
        left: mask.left + left as i32,
        top: mask.top - first as i32,
        width: (right - left + 1) as u32,
        height: rows.len() as u32,
        coverage: rows
            .iter()
            .flat_map(|row| &row[left..=right])
            .copied()
            .collect(),
    })
}

/// On when unset, as in macOS.
fn smoothing_preference() -> bool {
    let mut set = 0;
    let strength = unsafe {
        CFPreferencesGetAppIntegerValue(
            &CFString::from_static_str("AppleFontSmoothing"),
            kCFPreferencesCurrentApplication,
            &mut set,
        )
    };
    set == 0 || strength != 0
}
