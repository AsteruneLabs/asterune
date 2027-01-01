//! Asterune: the frame of a window that draws its own title bar.
//!
//! Such a window asks winit for no decorations, and winit still makes this
//! crate's frame for it, hidden. With a [`BareStyle`] set, that frame is not
//! hidden but bare: no title bar, only the desktop's shadow and the handles to
//! resize the window by, outside its edges, the way the desktop's own windows
//! have them. The window itself draws its rounded corners (transparent pixels
//! outside the arc); the frame tells the compositor which part of it is opaque
//! and says through [`rounded`] when the corners should be drawn square instead
//! (maximized, fullscreen or tiled).
//!
//! The shadow is the Gaussian blur of the window's box (exact for a rectangle,
//! and close enough round corners as small as a desktop's), laid in four
//! subsurfaces placed *below* the window, so it shows through the transparent
//! corners as it would under a desktop-framed window.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Mutex;
use std::time::Duration;

use smithay_client_toolkit::compositor::{CompositorState, Region, SurfaceData};
use smithay_client_toolkit::reexports::client::backend::ObjectId;
use smithay_client_toolkit::reexports::client::protocol::wl_shm;
use smithay_client_toolkit::reexports::client::protocol::wl_subsurface::WlSubsurface;
use smithay_client_toolkit::reexports::client::protocol::wl_surface::WlSurface;
use smithay_client_toolkit::reexports::client::{Dispatch, Proxy, QueueHandle};
use smithay_client_toolkit::reexports::csd_frame::{
    CursorIcon, FrameAction, FrameClick, WindowManagerCapabilities, WindowState,
};
use smithay_client_toolkit::shm::slot::SlotPool;
use smithay_client_toolkit::subcompositor::{SubcompositorState, SubsurfaceData};

use crate::parts::{Part, Rect};
use crate::pointer::{Location, MouseState};
use crate::theme::{RESIZE_HANDLE_CORNER_SIZE, RESIZE_HANDLE_SIZE};
use crate::wl_typed::WlTyped;

/// One blurred copy of the window's box: `alpha` at full cover, blurred by a
/// Gaussian of `sigma` logical pixels.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Layer {
    pub alpha: f32,
    pub sigma: f32,
}

/// A desktop's window shadow: its layers while the window is active and while
/// it is not, all moved down by `offset_y`.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ShadowLook {
    pub offset_y: f32,
    pub active: &'static [Layer],
    pub inactive: &'static [Layer],
}

impl ShadowLook {
    /// KDE Plasma's Breeze at its default size and strength: one wide shadow,
    /// the same whether or not the window has focus. Fitted to a screenshot of
    /// a Breeze-framed window on Plasma 6.7 (under one level of alpha off).
    pub const BREEZE: ShadowLook = ShadowLook {
        offset_y: 10.5,
        active: &[Layer {
            alpha: 0.78,
            sigma: 21.0,
        }],
        inactive: &[Layer {
            alpha: 0.78,
            sigma: 21.0,
        }],
    };

    /// GNOME's libadwaita: a tight shadow that loosens and fades when the
    /// window loses focus. Fitted to upstream's own fit of a libadwaita
    /// screenshot (`shadow.rs`).
    pub const ADWAITA: ShadowLook = ShadowLook {
        offset_y: 0.0,
        active: &[
            Layer {
                alpha: 0.2295,
                sigma: 16.5,
            },
            Layer {
                alpha: 0.1741,
                sigma: 6.0,
            },
        ],
        inactive: &[
            Layer {
                alpha: 0.2039,
                sigma: 4.0,
            },
            Layer {
                alpha: 0.1235,
                sigma: 11.0,
            },
        ],
    };

    /// How far past the window's edge the shadow reaches, in logical pixels.
    fn reach(&self) -> u32 {
        let widest = self
            .active
            .iter()
            .chain(self.inactive)
            .map(|layer| layer.sigma)
            .fold(0.0_f32, f32::max);
        (3.0 * widest + self.offset_y.abs()).ceil() as u32
    }
}

/// How a bare frame looks: the corner the window rounds itself to, in logical
/// pixels, and the shadow under it.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct BareStyle {
    pub radius: u32,
    pub shadow: ShadowLook,
}

static STYLE: Mutex<Option<BareStyle>> = Mutex::new(None);
static ROUNDED: AtomicBool = AtomicBool::new(false);

/// Every undecorated window made from now on gets a bare frame of this style
/// (`None`: hidden, upstream's behaviour). Set before the window is made.
pub fn set_style(style: Option<BareStyle>) {
    *STYLE
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner()) = style;
}

pub(crate) fn style() -> Option<BareStyle> {
    *STYLE
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
}

/// Whether the bare-framed window floats (not maximized, fullscreen or tiled),
/// so it should draw its corners round. One process has one such window.
pub fn rounded() -> bool {
    ROUNDED.load(Ordering::Relaxed)
}

const TOP: usize = 0;
const LEFT: usize = 1;
const RIGHT: usize = 2;
const BOTTOM: usize = 3;

#[derive(Debug)]
pub(crate) struct Bare {
    style: BareStyle,
    reach: u32,
    parts: [Part; 4],
    width: u32,
    height: u32,
    state: WindowState,
    resizable: bool,
    scale: u32,
    dirty: bool,
    should_sync: bool,
    rounded: bool,
    mouse: MouseState,
}

impl Bare {
    pub(crate) fn new<State>(
        style: BareStyle,
        base_surface: &WlTyped<WlSurface, SurfaceData>,
        subcompositor: &SubcompositorState,
        queue_handle: &QueueHandle<State>,
    ) -> Self
    where
        State: Dispatch<WlSurface, SurfaceData> + Dispatch<WlSubsurface, SubsurfaceData> + 'static,
    {
        let empty = Rect {
            x: 0,
            y: 0,
            width: 0,
            height: 0,
        };
        let parts = [(); 4].map(|()| {
            let part = Part::new(base_surface, subcompositor, queue_handle, empty, None);
            part.subsurface.place_below(base_surface.inner());
            part
        });
        Self {
            style,
            reach: style.shadow.reach(),
            parts,
            width: 1,
            height: 1,
            state: WindowState::empty(),
            resizable: true,
            scale: 1,
            dirty: true,
            should_sync: true,
            rounded: false,
            mouse: MouseState::default(),
        }
    }

    pub(crate) fn update_state(&mut self, state: WindowState) {
        let difference = self.state.symmetric_difference(state);
        self.state = state;
        self.dirty |= difference.intersects(
            WindowState::ACTIVATED
                | WindowState::FULLSCREEN
                | WindowState::MAXIMIZED
                | WindowState::TILED,
        );
    }

    pub(crate) fn set_resizable(&mut self, resizable: bool) {
        self.dirty |= self.resizable != resizable;
        self.resizable = resizable;
    }

    pub(crate) fn resize(&mut self, width: u32, height: u32) {
        self.width = width.max(1);
        self.height = height.max(1);
        self.dirty = true;
        self.should_sync = true;
    }

    pub(crate) fn set_scaling_factor(&mut self, scale: u32) {
        self.scale = scale;
        self.dirty = true;
        self.should_sync = true;
    }

    pub(crate) fn is_dirty(&self) -> bool {
        self.dirty
    }

    /// Where each part sits, relative to the window's top-left corner. The
    /// sides run the full height, shadow included, and reach under the window
    /// by the corner radius, so the shadow fills in behind the round corners;
    /// the top and bottom span what lies between them.
    fn rect(&self, index: usize) -> Rect {
        let reach = self.reach as i32;
        let radius = self.radius() as i32;
        let (width, height) = (self.width as i32, self.height as i32);
        let between = (width - 2 * radius).max(1) as u32;
        let side = Rect {
            x: -reach,
            y: -reach,
            width: (reach + radius) as u32,
            height: (height + 2 * reach) as u32,
        };
        match index {
            TOP => Rect {
                x: radius,
                y: -reach,
                width: between,
                height: self.reach,
            },
            BOTTOM => Rect {
                x: radius,
                y: height,
                width: between,
                height: self.reach,
            },
            LEFT => side,
            RIGHT => Rect {
                x: width - radius,
                ..side
            },
            _ => unreachable!(),
        }
    }

    fn radius(&self) -> u32 {
        self.style.radius.min(self.width / 2).min(self.height / 2)
    }

    /// The strips just outside the window's edges that resize it, in the
    /// part's own coordinates.
    fn handles(&self, index: usize) -> Vec<Rect> {
        let reach = self.reach as i32;
        let handle = RESIZE_HANDLE_SIZE.min(self.reach);
        let grip = handle as i32;
        let radius = self.radius() as i32;
        let rect = self.rect(index);
        let strip = |x: i32, y: i32, width: u32, height: u32| Rect {
            x,
            y,
            width,
            height,
        };
        match index {
            TOP => vec![strip(0, reach - grip, rect.width, handle)],
            BOTTOM => vec![strip(0, 0, rect.width, handle)],
            LEFT => vec![
                strip(reach - grip, reach - grip, handle, self.height + 2 * handle),
                strip(reach, reach - grip, radius as u32, handle),
                strip(reach, reach + self.height as i32, radius as u32, handle),
            ],
            RIGHT => vec![
                strip(radius, reach - grip, handle, self.height + 2 * handle),
                strip(0, reach - grip, radius as u32, handle),
                strip(0, reach + self.height as i32, radius as u32, handle),
            ],
            _ => unreachable!(),
        }
    }

    pub(crate) fn on_click(
        &mut self,
        timestamp: Duration,
        click: FrameClick,
        pressed: bool,
        wm_capabilities: &WindowManagerCapabilities,
    ) -> Option<FrameAction> {
        match click {
            FrameClick::Normal => self.mouse.click(
                timestamp,
                pressed,
                self.resizable,
                &self.state,
                wm_capabilities,
            ),
            _ => None,
        }
    }

    pub(crate) fn click_point_moved(
        &mut self,
        surface: &ObjectId,
        x: f64,
        y: f64,
    ) -> Option<CursorIcon> {
        let index = self
            .parts
            .iter()
            .position(|part| &part.surface.id() == surface)?;
        let rect = self.rect(index);
        let location = self.locate(f64::from(rect.x) + x, f64::from(rect.y) + y);
        Some(self.mouse.moved(location, x, y, self.resizable))
    }

    pub(crate) fn click_point_left(&mut self) {
        self.mouse.left();
    }

    /// Which edge or corner a point outside the window (in the window's
    /// coordinates) resizes. Near a corner, either edge's strip takes the
    /// corner, as GTK's do.
    fn locate(&self, x: f64, y: f64) -> Location {
        let corner = f64::from(RESIZE_HANDLE_CORNER_SIZE);
        let (width, height) = (f64::from(self.width), f64::from(self.height));
        let mut left = x < 0.0;
        let mut right = x >= width;
        let mut top = y < 0.0;
        let mut bottom = y >= height;
        if left || right {
            top |= y < corner;
            bottom |= y >= height - corner;
        }
        if top || bottom {
            left |= x < corner;
            right |= x >= width - corner;
        }
        match (top, bottom, left, right) {
            (true, _, true, _) => Location::TopLeft,
            (true, _, _, true) => Location::TopRight,
            (_, true, true, _) => Location::BottomLeft,
            (_, true, _, true) => Location::BottomRight,
            (true, ..) => Location::Top,
            (_, true, ..) => Location::Bottom,
            (_, _, true, _) => Location::Left,
            (_, _, _, true) => Location::Right,
            _ => Location::None,
        }
    }

    /// Paints and places the parts, and marks the window opaque but for its
    /// corners. Returns whether the window should be redrawn to show it.
    pub(crate) fn draw(
        &mut self,
        pool: &mut SlotPool,
        compositor: &CompositorState,
        base_surface: &WlTyped<WlSurface, SurfaceData>,
    ) -> bool {
        self.dirty = false;
        let should_sync = std::mem::take(&mut self.should_sync);
        let framed = !self
            .state
            .intersects(WindowState::FULLSCREEN | WindowState::MAXIMIZED);
        let tiled = self.state.intersects(WindowState::TILED);
        let rounded = framed && !tiled;
        let redraw = should_sync || self.rounded != rounded;
        self.rounded = rounded;
        ROUNDED.store(rounded, Ordering::Relaxed);
        self.mark_opaque(compositor, base_surface, rounded);

        if !framed {
            for part in &self.parts {
                part.surface.attach(None, 0, 0);
                part.surface.commit();
            }
            return redraw;
        }
        // Tiled: the handles stay, the shadow goes (it would fall on the
        // window beside this one).
        let layers: &[Layer] = if tiled {
            &[]
        } else if self.state.contains(WindowState::ACTIVATED) {
            self.style.shadow.active
        } else {
            self.style.shadow.inactive
        };
        for index in 0..self.parts.len() {
            self.draw_part(index, layers, pool, compositor, should_sync);
        }
        redraw
    }

    fn draw_part(
        &self,
        index: usize,
        layers: &[Layer],
        pool: &mut SlotPool,
        compositor: &CompositorState,
        should_sync: bool,
    ) -> Option<()> {
        let part = &self.parts[index];
        let rect = self.rect(index);
        let scale = self.scale;
        let (pixel_width, pixel_height) = (rect.width * scale, rect.height * scale);
        let (buffer, canvas) = pool
            .create_buffer(
                pixel_width as i32,
                pixel_height as i32,
                pixel_width as i32 * 4,
                wl_shm::Format::Argb8888,
            )
            .ok()?;
        paint_shadow(
            canvas,
            [pixel_width, pixel_height],
            [rect.x, rect.y],
            scale,
            [self.width, self.height],
            self.style.shadow.offset_y,
            layers,
        );

        if should_sync {
            part.subsurface.set_sync();
        } else {
            part.subsurface.set_desync();
        }
        part.surface.set_buffer_scale(scale as i32);
        part.subsurface.set_position(rect.x, rect.y);
        buffer.attach_to(&part.surface).ok()?;
        if part.surface.version() >= 4 {
            part.surface.damage_buffer(0, 0, i32::MAX, i32::MAX);
        } else {
            part.surface.damage(0, 0, i32::MAX, i32::MAX);
        }
        let input = Region::new(compositor).ok()?;
        if self.resizable {
            for handle in self.handles(index) {
                input.add(
                    handle.x,
                    handle.y,
                    handle.width as i32,
                    handle.height as i32,
                );
            }
        }
        part.surface.set_input_region(Some(input.wl_region()));
        part.surface.commit();
        Some(())
    }

    /// Tells the compositor all of the window but its round corners is opaque,
    /// so it need not blend what lies under it. Square, all of it is.
    fn mark_opaque(
        &self,
        compositor: &CompositorState,
        base_surface: &WlTyped<WlSurface, SurfaceData>,
        rounded: bool,
    ) {
        let Ok(region) = Region::new(compositor) else {
            return;
        };
        let (width, height) = (self.width as i32, self.height as i32);
        let radius = if rounded { self.radius() as i32 } else { 0 };
        region.add(radius, 0, width - 2 * radius, height);
        region.add(0, radius, width, height - 2 * radius);
        base_surface.set_opaque_region(Some(region.wl_region()));
    }
}

/// Fills an ARGB8888 (premultiplied, little-endian) canvas with the shadow of
/// the window's box as seen from a part at `origin` (logical pixels from the
/// window's corner). Each layer is separable — the blur of a box is the blur
/// of its width times the blur of its height — so a pixel costs a multiply
/// per layer.
fn paint_shadow(
    canvas: &mut [u8],
    [pixel_width, pixel_height]: [u32; 2],
    [origin_x, origin_y]: [i32; 2],
    scale: u32,
    [width, height]: [u32; 2],
    offset_y: f32,
    layers: &[Layer],
) {
    let scale = scale as f32;
    let axis = |count: u32, origin: i32, from: f32, to: f32, sigma: f32| -> Vec<f32> {
        let spread = sigma * std::f32::consts::SQRT_2;
        (0..count)
            .map(|pixel| {
                let at = origin as f32 + (pixel as f32 + 0.5) / scale;
                0.5 * (erf((at - from) / spread) - erf((at - to) / spread))
            })
            .collect()
    };
    let profiles: Vec<(f32, Vec<f32>, Vec<f32>)> = layers
        .iter()
        .map(|layer| {
            (
                layer.alpha,
                axis(pixel_width, origin_x, 0.0, width as f32, layer.sigma),
                axis(
                    pixel_height,
                    origin_y,
                    offset_y,
                    height as f32 + offset_y,
                    layer.sigma,
                ),
            )
        })
        .collect();
    for (row, pixels) in canvas
        .chunks_exact_mut(pixel_width as usize * 4)
        .enumerate()
    {
        for (column, pixel) in pixels.as_chunks_mut::<4>().0.iter_mut().enumerate() {
            let alpha = profiles
                .iter()
                .map(|(alpha, across, down)| alpha * across[column] * down[row])
                .sum::<f32>()
                .min(1.0);
            // Black, premultiplied: only the alpha byte (B, G, R, A in memory).
            pixel.copy_from_slice(&[0, 0, 0, (alpha * 255.0).round() as u8]);
        }
    }
}

/// The error function (Abramowitz & Stegun 7.1.26, within 1.5e-7).
fn erf(x: f32) -> f32 {
    let sign = x.signum();
    let x = x.abs();
    let t = 1.0 / (1.0 + 0.327_591_1 * x);
    let poly = t
        * (0.254_829_6
            + t * (-0.284_496_74 + t * (1.421_413_7 + t * (-1.453_152_1 + t * 1.061_405_4))));
    sign * (1.0 - poly * (-x * x).exp())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn shadow_at(look: &ShadowLook, layers: &[Layer], x: i32, y: i32) -> u8 {
        let mut canvas = [0_u8; 4];
        paint_shadow(
            &mut canvas,
            [1, 1],
            [x, y],
            1,
            [400, 300],
            look.offset_y,
            layers,
        );
        canvas[3]
    }

    #[test]
    fn breeze_matches_the_measured_window() {
        // Alpha a Breeze window's shadow has at the middle of each side, on
        // the first pixel out and the twentieth (Plasma 6.7 screenshot,
        // scale 1).
        let look = ShadowLook::BREEZE;
        let at = |x, y| i32::from(shadow_at(&look, look.active, x, y));
        assert!((at(-1, 150) - 101).abs() <= 3, "left edge {}", at(-1, 150));
        assert!((at(-20, 150) - 36).abs() <= 3, "left 20px {}", at(-20, 150));
        assert!((at(200, -1) - 61).abs() <= 3, "top edge {}", at(200, -1));
        assert!(
            (at(200, 300) - 138).abs() <= 3,
            "bottom edge {}",
            at(200, 300)
        );
    }

    #[test]
    fn the_shadow_fades_out_within_its_reach() {
        for look in [ShadowLook::BREEZE, ShadowLook::ADWAITA] {
            let reach = look.reach() as i32;
            for layers in [look.active, look.inactive] {
                assert!(shadow_at(&look, layers, -reach, 150) <= 1);
                assert!(shadow_at(&look, layers, 200, 300 + reach - 1) <= 1);
            }
        }
    }

    #[test]
    fn an_inactive_adwaita_window_casts_less_shadow() {
        let look = ShadowLook::ADWAITA;
        assert!(
            shadow_at(&look, look.inactive, -10, 150) < shadow_at(&look, look.active, -10, 150)
        );
    }

    #[test]
    fn erf_is_close() {
        for (x, expected) in [
            (0.0, 0.0),
            (0.5, 0.520_499_9),
            (1.0, 0.842_700_8),
            (-2.0, -0.995_322_3),
        ] {
            assert!((erf(x) - expected).abs() < 1e-5, "erf({x})");
        }
    }
}
