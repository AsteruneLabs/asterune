pub use tiny_skia::Color;
use tiny_skia::{Paint, Shader};

// https://gitlab.gnome.org/GNOME/gtk/-/blob/1bf88f1d81043fd99740e2f91e56ade7ede7303b/gtk/gtkwindow.c#L165
pub(crate) const RESIZE_HANDLE_SIZE: u32 = 12;
// https://gitlab.gnome.org/GNOME/gtk/-/blob/1bf88f1d81043fd99740e2f91e56ade7ede7303b/gtk/gtkwindow.c#L166
pub(crate) const RESIZE_HANDLE_CORNER_SIZE: u32 = 24;
pub(crate) const BORDER_SIZE: u32 = crate::shadow::SHADOW_SIZE + VISIBLE_BORDER_SIZE;
// The topbar's own row height (`TopbarLayout.HEIGHT`) plus the margin the design
// keeps above it, so the title bar reads as the row above the row rather than as
// a foreign strip of a different height bolted on top.
pub(crate) const HEADER_SIZE: u32 = 38;
// `radius.sheet` from `ui/Tokens.astra`: the corner a surface that owns a region
// of the screen gets, and the window is the largest of those. The shadow reads
// this too, so its corner arc follows.
pub(crate) const CORNER_RADIUS: u32 = 16;
pub(crate) const VISIBLE_BORDER_SIZE: u32 = 1;

/// An opaque colour.
fn rgb(r: u8, g: u8, b: u8) -> Color {
    Color::from_rgba8(r, g, b, 0xff)
}

/// A translucent colour, the way the token table writes a wash.
fn rgba(r: u8, g: u8, b: u8, a: u8) -> Color {
    Color::from_rgba8(r, g, b, a)
}

/// Half the opacity, for what sits on a backdrop bar. An unfocused window dims
/// its chrome rather than recolouring it, so a backdrop bar is still recognisably
/// the same bar.
fn half(color: Color) -> Color {
    let mut halved = color;
    halved.set_alpha(color.alpha() / 2.0);
    halved
}

/// `color` flattened onto an opaque `bar`.
///
/// Only the title needs this. Its glyphs are rasterized into a pixmap of one
/// colour and copied over the bar, and the rasterizer takes coverage as the
/// alpha — so a translucent title colour would arrive fully opaque. Everything
/// else is painted straight onto the bar and can stay translucent.
fn over(color: Color, bar: Color) -> Color {
    let alpha = color.alpha();
    let mix = |top: f32, bottom: f32| top * alpha + bottom * (1.0 - alpha);
    Color::from_rgba(
        mix(color.red(), bar.red()),
        mix(color.green(), bar.green()),
        mix(color.blue(), bar.blue()),
        1.0,
    )
    .unwrap_or(bar)
}

/// The color theme to use with the decorations frame.
#[derive(Debug, Clone)]
pub struct ColorTheme {
    pub active: ColorMap,
    pub inactive: ColorMap,
}

impl ColorTheme {
    /// Automatically choose between light & dark themes based on:
    /// * dbus org.freedesktop.portal.Settings
    ///   <https://flatpak.github.io/xdg-desktop-portal/#gdbus-interface-org-freedesktop-portal-Settings>
    pub fn auto() -> Self {
        match crate::config::prefer_dark() {
            true => Self::dark(),
            false => Self::light(),
        }
    }

    /// The client's own title bar, on a light desktop.
    ///
    /// The dark bar below is the one this window actually wears — the interface
    /// is drawn on a near-black page and the client is dark whatever the session
    /// is. This map exists because a light *desktop* still has to see a bar that
    /// belongs on it: the same brand hue, read from the top of the ramp instead
    /// of the bottom.
    ///
    /// The tint is lighter here than in dark mode, and deliberately. `Tokens`'
    /// own rule: the same chroma that reads as depth on a near-black surface
    /// reads as lavender on a pale one, so the ramp eases chroma off toward its
    /// light end rather than holding it flat.
    pub fn light() -> Self {
        // `neutral(34, 16)` — the ink, carrying enough of the hue that it is not
        // a black word on a coloured bar.
        let fg = rgb(0x1d, 0x1c, 0x2d);
        // `state.rest` and `state.hover` as a wash of the brand rather than of
        // black: a control on a light ground darkens *toward the hue*, which is
        // the same move the dark map makes in the other direction.
        let idle = rgba(0x1d, 0x1c, 0x2d, 20);
        let hover = rgba(0x1d, 0x1c, 0x2d, 33);
        // The seam under the bar, and the hairline round the window's own edge
        // (`neutral(196, 20)`).
        let shade = rgba(0x1d, 0x1c, 0x2d, 33);
        let border = rgb(0xbe, 0xbc, 0xd2);
        // `neutral(246, 10)` and `neutral(236, 14)`.
        let bar = rgb(0xf3, 0xf2, 0xfd);
        let backdrop_bar = rgb(0xe8, 0xe6, 0xf6);
        Self {
            active: ColorMap {
                headerbar: bar,
                button_idle: idle,
                button_hover: hover,
                button_icon: fg,
                shade_color: shade,
                border_color: border,
                font_color: over(fg, bar),
            },
            inactive: ColorMap {
                headerbar: backdrop_bar,
                button_idle: half(idle),
                button_hover: half(hover),
                button_icon: half(fg),
                shade_color: shade,
                border_color: border,
                font_color: over(half(fg), backdrop_bar),
            },
        }
    }

    /// The client's own title bar.
    ///
    /// Every value is a token from `assets/scripts/ui/Tokens.astra`, so the bar is
    /// made of the same colours as the topbar 18px below it, and — the point of
    /// this map — of the same *hue* as the brand mark sitting in that row.
    ///
    /// The tint is the whole design. `Tokens`' neutrals are the brand's own hue
    /// at a given grey, and the bar takes a deep step of it: enough that a viewer
    /// reads indigo rather than grey, not so much that the chrome competes with
    /// what it frames.
    ///
    /// Two things hold that line, and both are checked in `paint_tests.rs`
    /// because both were arrived at by looking rather than by taste:
    ///
    /// The bar stays **below the mark**. `color.accentSoft` — the tile the brand
    /// mark sits on, `brand(0.16)` — is the most saturated dark surface the
    /// interface has, and it has to stay that way: a bar that out-saturates the
    /// mark makes the identity read as part of the furniture. The bar is a step
    /// under it on both saturation and lightness.
    ///
    /// And chroma is held roughly **flat down the ramp** rather than scaled with
    /// lightness. A constant saturation looks subtle at the bottom and lavender
    /// by the middle, because the same saturation is far more chroma at 40%
    /// lightness than at 13%.
    ///
    /// This deliberately does not imitate Adwaita. A bar that is nearly the
    /// desktop's reads as a window that got it wrong; a bar that is plainly the
    /// game's reads as the game.
    pub fn dark() -> Self {
        // `color.icon` — a step below white, so a glyph does not out-shout the
        // title beside it.
        let fg = rgb(0xd2, 0xd1, 0xd6);
        // `state.rest` and `state.hover` as a wash of white: the `subtle`
        // variant, which is what every quiet control in the interface is. White
        // rather than brand, because a brand wash on a brand bar is invisible —
        // what makes a control read as a control here is that it is *lighter*
        // than the bar, and the bar supplies the hue.
        let idle = rgba(0xff, 0xff, 0xff, 13);
        let hover = rgba(0xff, 0xff, 0xff, 23);
        // The seam under the bar. A shadow rather than a line, so it reads as
        // the bar sitting on the window instead of as a rule drawn between them.
        let shade = rgba(0, 0, 6, 92);
        // `neutral(46, 30)` — the window's outer edge against the desktop
        // behind it, at the border step's own chroma. Opaque, because it is the
        // interface's own hairline rather than a wash of whatever is underneath.
        let border = rgb(0x25, 0x22, 0x43);
        // `neutral(30, 26)`, and `neutral(16, 20)` for a backdrop bar. Both are
        // a deeper step of the brand's hue than `color.surface`/`color.canvas`
        // are: a title bar is a larger, flatter area than any panel in the
        // interface, so it can carry more of the hue at the same lightness
        // without the tint reading as a colour cast.
        let bar = rgb(0x16, 0x14, 0x30);
        let backdrop_bar = rgb(0x0a, 0x08, 0x1e);
        Self {
            active: ColorMap {
                headerbar: bar,
                button_idle: idle,
                button_hover: hover,
                button_icon: fg,
                shade_color: shade,
                border_color: border,
                // `color.text`. The title is the one thing in the bar that is
                // information rather than furniture, so it is the only thing
                // drawn at full white.
                font_color: rgb(0xff, 0xff, 0xff),
            },
            inactive: ColorMap {
                headerbar: backdrop_bar,
                button_idle: half(idle),
                button_hover: half(hover),
                button_icon: half(fg),
                shade_color: shade,
                border_color: border,
                // `color.textMuted` on the backdrop bar, reached the same way
                // everything else on it is: the active colour at half strength.
                font_color: over(rgba(0xff, 0xff, 0xff, 145), backdrop_bar),
            },
        }
    }

    pub(crate) fn for_state(&self, active: bool) -> &ColorMap {
        if active {
            &self.active
        } else {
            &self.inactive
        }
    }
}

impl Default for ColorTheme {
    fn default() -> Self {
        Self::auto()
    }
}

/// The color map for various decorcation parts.
#[derive(Debug, Clone)]
pub struct ColorMap {
    pub headerbar: Color,
    pub button_idle: Color,
    pub button_hover: Color,
    pub button_icon: Color,
    /// The seam under the bar, separating it from the window. A shadow in both
    /// light and dark, and so not the same colour as the window's outline.
    pub shade_color: Color,
    /// The hairline down the window's own edges, over the desktop behind it.
    pub border_color: Color,
    pub font_color: Color,
}

impl ColorMap {
    pub(crate) fn headerbar_paint(&self) -> Paint<'_> {
        Paint {
            shader: Shader::SolidColor(self.headerbar),
            anti_alias: true,
            ..Default::default()
        }
    }

    pub(crate) fn button_idle_paint(&self) -> Paint<'_> {
        Paint {
            shader: Shader::SolidColor(self.button_idle),
            anti_alias: true,
            ..Default::default()
        }
    }

    pub(crate) fn button_hover_paint(&self) -> Paint<'_> {
        Paint {
            shader: Shader::SolidColor(self.button_hover),
            anti_alias: true,
            ..Default::default()
        }
    }

    pub(crate) fn button_icon_paint(&self) -> Paint<'_> {
        Paint {
            shader: Shader::SolidColor(self.button_icon),
            ..Default::default()
        }
    }

    pub(crate) fn shade_paint(&self) -> Paint<'_> {
        Paint {
            shader: Shader::SolidColor(self.shade_color),
            anti_alias: true,
            ..Default::default()
        }
    }

    pub(crate) fn border_paint(&self) -> Paint<'_> {
        Paint {
            shader: Shader::SolidColor(self.border_color),
            ..Default::default()
        }
    }
}
