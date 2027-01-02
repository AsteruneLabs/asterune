use swash::FontRef;
use swash::scale::{Render, ScaleContext, Source};
use swash::zeno::{Format, Vector};

use super::{GlyphMask, GlyphRequest};
use crate::{FontId, GuiFontFace};

pub(super) struct Rasterizer {
    fonts: Vec<Option<FontRef<'static>>>,
    scale: ScaleContext,
}

impl Rasterizer {
    pub(super) fn new() -> Result<Self, String> {
        let mut rasterizer = Self {
            fonts: Vec::new(),
            scale: ScaleContext::new(),
        };
        for face in GuiFontFace::ALL {
            rasterizer
                .font(face.into())
                .ok_or_else(|| format!("failed to parse bundled GUI font {face:?}"))?;
        }
        Ok(rasterizer)
    }

    fn font(&mut self, font: FontId) -> Option<FontRef<'static>> {
        let wanted = FontId::COUNT.max(font.index() + 1);
        if self.fonts.len() < wanted {
            self.fonts.resize(wanted, None);
        }
        let slot = self.fonts.get_mut(font.index())?;
        if slot.is_none() {
            let file = font.file();
            *slot = FontRef::from_index(file.bytes, file.index as usize);
        }
        *slot
    }

    pub(super) fn rasterize(&mut self, request: GlyphRequest) -> Option<GlyphMask> {
        let font = self.font(request.font)?;
        let axes = request.font.file().axes;
        let mut scaler = self
            .scale
            .builder(font)
            .variations(
                axes.iter()
                    .map(|(tag, value)| (u32::from_be_bytes(tag.to_be_bytes()), *value)),
            )
            .size(f32::from(request.font_size))
            .hint(true)
            .build();
        let image = Render::new(&[Source::Outline])
            .format(Format::Alpha)
            .offset(Vector::new(request.offset_px(), 0.0))
            .render(&mut scaler, request.glyph_id)?;
        let placement = image.placement;
        (placement.width > 0 && placement.height > 0).then_some(GlyphMask {
            left: placement.left,
            top: placement.top,
            width: placement.width,
            height: placement.height,
            coverage: image.data,
        })
    }
}
