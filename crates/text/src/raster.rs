mod bundled;
#[cfg(target_os = "macos")]
#[path = "raster/coretext.rs"]
mod system;
#[cfg(windows)]
#[path = "raster/directwrite.rs"]
mod system;
#[cfg(test)]
mod tests;

use std::sync::atomic::{AtomicBool, Ordering};

use crate::FontId;

static SYSTEM_TEXT: AtomicBool = AtomicBool::new(false);

/// Draws text the way the operating system does, in every rasterizer made from now on.
pub fn use_system_text() {
    SYSTEM_TEXT.store(true, Ordering::Relaxed);
}

#[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
pub struct GlyphRequest {
    pub font: FontId,
    pub glyph_id: u16,
    pub font_size: u16,
    /// Sixteenths of a pixel to the right.
    pub offset: u8,
    /// From [`GlyphRasterizer::ink_level`].
    pub ink: u8,
}

impl GlyphRequest {
    fn offset_px(self) -> f32 {
        f32::from(self.offset) / 16.0
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct GlyphMask {
    pub left: i32,
    /// From the baseline up to the first row.
    pub top: i32,
    pub width: u32,
    pub height: u32,
    pub coverage: Vec<u8>,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum TextTone {
    /// The engine's own look, the same on every platform.
    Engine,
    /// Coverage corrected as DirectWrite does it. Zeros leave coverage alone.
    System {
        gamma_ratios: [f32; 4],
        contrast: f32,
    },
}

pub struct GlyphRasterizer {
    bundled: bundled::Rasterizer,
    #[cfg(any(windows, target_os = "macos"))]
    system: Option<system::Rasterizer>,
}

impl GlyphRasterizer {
    pub fn new() -> Result<Self, String> {
        Self::with_system_text(SYSTEM_TEXT.load(Ordering::Relaxed))
    }

    #[cfg_attr(not(any(windows, target_os = "macos")), allow(unused_variables))]
    pub fn with_system_text(system: bool) -> Result<Self, String> {
        Ok(Self {
            bundled: bundled::Rasterizer::new()?,
            #[cfg(any(windows, target_os = "macos"))]
            system: system.then(system::Rasterizer::new).flatten(),
        })
    }

    pub fn tone(&self) -> TextTone {
        #[cfg(any(windows, target_os = "macos"))]
        if let Some(system) = &self.system {
            return system.tone();
        }
        TextTone::Engine
    }

    /// Core Text thickens light text more than dark text, so each level is its own glyph.
    #[cfg_attr(not(target_os = "macos"), allow(unused_variables))]
    pub fn ink_level(&self, color: [f32; 3]) -> u8 {
        #[cfg(target_os = "macos")]
        if let Some(system) = &self.system {
            return system.ink_level(color);
        }
        0
    }

    pub fn rasterize(&mut self, request: GlyphRequest) -> Option<GlyphMask> {
        #[cfg(any(windows, target_os = "macos"))]
        if let Some(system) = &mut self.system
            && let Ok(mask) = system.rasterize(request)
        {
            return mask;
        }
        self.bundled.rasterize(request)
    }
}
