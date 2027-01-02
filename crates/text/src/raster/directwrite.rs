use std::mem::ManuallyDrop;

use rustc_hash::FxHashMap;
use windows::Win32::Foundation::E_FAIL;
use windows::Win32::Graphics::DirectWrite::*;
use windows::core::{Error, Interface, Result};

use super::{GlyphMask, GlyphRequest, TextTone};
use crate::{FontFile, FontId};

const DPI: f32 = 96.0;

pub(super) struct Rasterizer {
    factory: IDWriteFactory5,
    loader: IDWriteInMemoryFontFileLoader,
    params: IDWriteRenderingParams,
    tone: TextTone,
    faces: FxHashMap<FontId, Result<IDWriteFontFace3>>,
}

impl Rasterizer {
    pub(super) fn new() -> Option<Self> {
        Self::open().ok()
    }

    fn open() -> Result<Self> {
        unsafe {
            let factory: IDWriteFactory5 = DWriteCreateFactory(DWRITE_FACTORY_TYPE_SHARED)?;
            let params = factory.CreateRenderingParams()?;
            let tone = TextTone::System {
                gamma_ratios: gamma_ratios(params.GetGamma()),
                contrast: params
                    .cast::<IDWriteRenderingParams1>()?
                    .GetGrayscaleEnhancedContrast(),
            };
            let loader = factory.CreateInMemoryFontFileLoader()?;
            factory.RegisterFontFileLoader(&loader)?;
            Ok(Self {
                factory,
                loader,
                params,
                tone,
                faces: FxHashMap::default(),
            })
        }
    }

    pub(super) fn tone(&self) -> TextTone {
        self.tone
    }

    fn face(&mut self, font: FontId) -> Result<IDWriteFontFace3> {
        let (factory, loader) = (&self.factory, &self.loader);
        self.faces
            .entry(font)
            .or_insert_with(|| open_face(factory, loader, font.file()))
            .clone()
    }

    pub(super) fn rasterize(&mut self, request: GlyphRequest) -> Result<Option<GlyphMask>> {
        let face = self.face(request.font)?;
        let size = f32::from(request.font_size);
        let mut mode = DWRITE_RENDERING_MODE1_DEFAULT;
        let mut grid_fit = DWRITE_GRID_FIT_MODE_DEFAULT;
        unsafe {
            face.GetRecommendedRenderingMode(
                size,
                DPI,
                DPI,
                None,
                false,
                DWRITE_OUTLINE_THRESHOLD_ANTIALIASED,
                DWRITE_MEASURING_MODE_NATURAL,
                &self.params,
                &mut mode,
                &mut grid_fit,
            )?;
        }
        // DirectWrite leaves glyphs this large to the caller's own path renderer.
        if mode == DWRITE_RENDERING_MODE1_OUTLINE {
            mode = DWRITE_RENDERING_MODE1_NATURAL_SYMMETRIC;
        }
        let (glyph, advance, offset) = (request.glyph_id, 0.0, DWRITE_GLYPH_OFFSET::default());
        let run = DWRITE_GLYPH_RUN {
            fontFace: ManuallyDrop::new(Some(face.cast()?)),
            fontEmSize: size,
            glyphCount: 1,
            glyphIndices: &glyph,
            glyphAdvances: &advance,
            glyphOffsets: &offset,
            isSideways: false.into(),
            bidiLevel: 0,
        };
        let analysis = unsafe {
            self.factory.CreateGlyphRunAnalysis(
                &run,
                None,
                mode,
                DWRITE_MEASURING_MODE_NATURAL,
                grid_fit,
                DWRITE_TEXT_ANTIALIAS_MODE_GRAYSCALE,
                request.offset_px(),
                0.0,
            )
        };
        drop(ManuallyDrop::into_inner(run.fontFace));
        let analysis = analysis?;
        // Despite its name, this is also the texture of grayscale text.
        let texture = DWRITE_TEXTURE_ALIASED_1x1;
        let bounds = unsafe { analysis.GetAlphaTextureBounds(texture)? };
        let width = (bounds.right - bounds.left).max(0) as u32;
        let height = (bounds.bottom - bounds.top).max(0) as u32;
        if width == 0 || height == 0 {
            return Ok(None);
        }
        let mut coverage = vec![0; width as usize * height as usize];
        unsafe { analysis.CreateAlphaTexture(texture, &bounds, &mut coverage)? };
        Ok(Some(GlyphMask {
            left: bounds.left,
            top: -bounds.top,
            width,
            height,
            coverage,
        }))
    }
}

impl Drop for Rasterizer {
    fn drop(&mut self) {
        self.faces.clear();
        let _ = unsafe { self.factory.UnregisterFontFileLoader(&self.loader) };
    }
}

fn open_face(
    factory: &IDWriteFactory5,
    loader: &IDWriteInMemoryFontFileLoader,
    font: FontFile,
) -> Result<IDWriteFontFace3> {
    unsafe {
        // Without an owner DirectWrite copies the font.
        let file = loader.CreateInMemoryFontFileReference(
            factory,
            font.bytes.as_ptr().cast(),
            font.bytes.len() as u32,
            factory,
        )?;
        let mut supported = false.into();
        let mut file_type = DWRITE_FONT_FILE_TYPE_UNKNOWN;
        let mut face_type = DWRITE_FONT_FACE_TYPE_UNKNOWN;
        let mut faces = 0;
        file.Analyze(
            &mut supported,
            &mut file_type,
            Some(&mut face_type),
            &mut faces,
        )?;
        if !supported.as_bool() {
            return Err(Error::from_hresult(E_FAIL));
        }
        if !font.axes.is_empty() {
            let axes: Vec<DWRITE_FONT_AXIS_VALUE> = font
                .axes
                .iter()
                .map(|(tag, value)| DWRITE_FONT_AXIS_VALUE {
                    axisTag: DWRITE_FONT_AXIS_TAG(u32::from_le_bytes(tag.to_be_bytes())),
                    value: *value,
                })
                .collect();
            return factory
                .cast::<IDWriteFactory6>()?
                .CreateFontResource(&file, font.index)?
                .CreateFontFace(DWRITE_FONT_SIMULATIONS_NONE, &axes)?
                .cast();
        }
        factory
            .CreateFontFace(
                face_type,
                &[Some(file)],
                font.index,
                DWRITE_FONT_SIMULATIONS_NONE,
            )?
            .cast()
    }
}

// From dwrite_helpers.cpp in Windows Terminal (MIT, Copyright (c) Microsoft Corporation).
fn gamma_ratios(gamma: f32) -> [f32; 4] {
    const RATIOS: [[f32; 4]; 13] = [
        [0.0, 0.0, 0.0, 0.0],
        [0.0166, -0.0807, 0.2227, -0.0751],
        [0.0350, -0.1760, 0.4325, -0.1370],
        [0.0543, -0.2821, 0.6302, -0.1876],
        [0.0739, -0.3963, 0.8167, -0.2287],
        [0.0933, -0.5161, 0.9926, -0.2616],
        [0.1121, -0.6395, 1.1588, -0.2877],
        [0.1300, -0.7649, 1.3159, -0.3080],
        [0.1469, -0.8911, 1.4644, -0.3234],
        [0.1627, -1.0170, 1.6051, -0.3347],
        [0.1773, -1.1420, 1.7385, -0.3426],
        [0.1908, -1.2652, 1.8650, -0.3476],
        [0.2031, -1.3864, 1.9851, -0.3501],
    ];
    const ODD: f32 = 65536.0 / (255.0 * 255.0);
    const EVEN: f32 = 256.0 / 255.0;
    let row = ((gamma * 10.0).round() as i32).clamp(10, 22) - 10;
    let [a, b, c, d] = RATIOS[row as usize];
    [a * ODD, b * EVEN, c * ODD, d * EVEN]
}

#[cfg(test)]
mod tests {
    #[test]
    fn gamma_ratios_match_documented_default() {
        let documented = [0.148_054_42, -0.894_594_55, 1.475_908, -0.324_668_26];
        for (ratio, expected) in super::gamma_ratios(1.8).into_iter().zip(documented) {
            assert!((ratio - expected).abs() < 1e-5, "{ratio} is not {expected}");
        }
    }
}
