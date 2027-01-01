//! What the frame paints, checked against `assets/scripts/ui/Tokens.astra`.
//!
//! The header is rendered exactly as `redraw_inner` renders it for a floating
//! window, so these assertions are about the pixels a GNOME session actually
//! shows. Set `SCTK_ADWAITA_FRAME_DUMP=<dir>` to also write each rendered
//! header out as a PNG and look at it.
//!
//! The token values are written out here rather than imported, because that is
//! the point of the test: the frame is Rust and the interface below it is Astra,
//! nothing links the two, and a hex that drifts in one and not the other is
//! exactly the failure these catch.

use tiny_skia::{ColorU8, Pixmap, PixmapMut};

use crate::buttons::{Buttons, BUTTON_MARGIN, BUTTON_RADIUS, BUTTON_SIZE};
use crate::pointer::Location;
use crate::theme::{ColorTheme, HEADER_SIZE, VISIBLE_BORDER_SIZE};
use crate::title::TitleText;
use crate::{draw_headerbar, WindowState};

/// One rendered header, plus the scale it was rendered at.
struct Header {
    pixmap: Pixmap,
    scale: u32,
}

impl Header {
    /// `layout` is a GNOME `button-layout` pair, e.g. `("appmenu", "close")` for
    /// a stock GNOME session.
    fn render(
        width: u32,
        scale: u32,
        theme: &ColorTheme,
        state: WindowState,
        layout: (&str, &str),
        title: Option<&str>,
        mouse: Location,
    ) -> Self {
        let colors = if state.contains(WindowState::ACTIVATED) {
            &theme.active
        } else {
            &theme.inactive
        };
        let mut buttons = Buttons::new(Some((layout.0.to_owned(), layout.1.to_owned())));
        let margin_h = if state.intersects(WindowState::MAXIMIZED | WindowState::TILED) {
            0.0
        } else {
            VISIBLE_BORDER_SIZE as f32
        };
        buttons.arrange(width, margin_h);

        // The header surface is the window's width plus the two visible side
        // borders, which it paints itself so the rounded corners meet them
        // cleanly.
        let canvas_w = (width + 2 * VISIBLE_BORDER_SIZE) * scale;
        let canvas_h = HEADER_SIZE * scale;
        let mut pixmap = Pixmap::new(canvas_w, canvas_h).expect("header pixmap");

        let room = crate::title_room(canvas_w as f32, scale as f32, &state, &buttons);
        let mut text = title.and_then(|title| {
            let mut text = TitleText::new(colors.font_color)?;
            text.update_scale(scale);
            text.update_title(title);
            text.update_max_width(Some(room));
            Some(text)
        });
        let text = text.as_mut().and_then(|text| text.pixmap());

        let mut canvas =
            PixmapMut::from_bytes(pixmap.data_mut(), canvas_w, canvas_h).expect("header canvas");
        draw_headerbar(
            &mut canvas,
            text,
            scale as f32,
            true,
            &state,
            theme,
            &buttons,
            mouse,
        );
        Self { pixmap, scale }
    }

    fn at(&self, x: u32, y: u32) -> ColorU8 {
        self.pixmap
            .pixel(x, y)
            .expect("sample inside the header")
            .demultiply()
    }

    /// Writes the header out when `SCTK_ADWAITA_FRAME_DUMP` names a directory.
    fn dump(&self, name: &str) -> &Self {
        if let Some(dir) = std::env::var_os("SCTK_ADWAITA_FRAME_DUMP") {
            let dir = std::path::PathBuf::from(dir);
            std::fs::create_dir_all(&dir).expect("dump directory");
            let path = dir.join(format!("{name}@{}x.png", self.scale));
            self.pixmap.save_png(&path).expect("write header png");
        }
        self
    }
}

fn rgb(color: ColorU8) -> (u8, u8, u8) {
    (color.red(), color.green(), color.blue())
}

/// WCAG contrast ratio, for the two things on the bar that are words rather than
/// furniture.
fn contrast(a: (u8, u8, u8), b: (u8, u8, u8)) -> f32 {
    fn luminance((r, g, b): (u8, u8, u8)) -> f32 {
        fn channel(value: u8) -> f32 {
            let value = value as f32 / 255.;
            if value <= 0.040_45 {
                value / 12.92
            } else {
                ((value + 0.055) / 1.055).powf(2.4)
            }
        }
        0.2126 * channel(r) + 0.7152 * channel(g) + 0.0722 * channel(b)
    }
    let (a, b) = (luminance(a), luminance(b));
    (a.max(b) + 0.05) / (a.min(b) + 0.05)
}

const GNOME_LAYOUT: (&str, &str) = ("appmenu", "close");
const ALL_BUTTONS: (&str, &str) = ("", "minimize,maximize,close");
const TITLE: &str = "Asterune — Work at a Pizza Place";

/// The bar: `neutral(30, 26)`, the brand's own hue at a surface's darkness.
const BAR: (u8, u8, u8) = (0x16, 0x14, 0x30);
/// What a backdrop bar drops to: `neutral(16, 20)`.
const BACKDROP: (u8, u8, u8) = (0x0a, 0x08, 0x1e);
/// A column clear of the title and of every button, for sampling the flat bar.
const FLAT_X: u32 = 120;

/// Every state worth looking at, written out for review.
#[test]
fn render_all_frame_states() {
    let active = WindowState::ACTIVATED;
    for scale in [1, 2] {
        Header::render(
            900,
            scale,
            &ColorTheme::light(),
            active,
            GNOME_LAYOUT,
            Some(TITLE),
            Location::None,
        )
        .dump("light-active");
        Header::render(
            900,
            scale,
            &ColorTheme::light(),
            WindowState::empty(),
            GNOME_LAYOUT,
            Some(TITLE),
            Location::None,
        )
        .dump("light-backdrop");
        Header::render(
            900,
            scale,
            &ColorTheme::dark(),
            active,
            GNOME_LAYOUT,
            Some(TITLE),
            Location::None,
        )
        .dump("dark-active");
        Header::render(
            900,
            scale,
            &ColorTheme::dark(),
            WindowState::empty(),
            GNOME_LAYOUT,
            Some(TITLE),
            Location::None,
        )
        .dump("dark-backdrop");
        Header::render(
            900,
            scale,
            &ColorTheme::dark(),
            active,
            ALL_BUTTONS,
            Some(TITLE),
            Location::None,
        )
        .dump("dark-all-buttons");
        Header::render(
            900,
            scale,
            &ColorTheme::light(),
            active,
            ALL_BUTTONS,
            Some(TITLE),
            Location::None,
        )
        .dump("light-all-buttons");
        Header::render(
            900,
            scale,
            &ColorTheme::dark(),
            active | WindowState::MAXIMIZED,
            GNOME_LAYOUT,
            Some(TITLE),
            Location::None,
        )
        .dump("dark-maximized");
        // A title with nowhere to go, and a pointer on the close button.
        Header::render(
            260,
            scale,
            &ColorTheme::dark(),
            active,
            ALL_BUTTONS,
            Some(TITLE),
            Location::Button(crate::buttons::ButtonKind::Close),
        )
        .dump("dark-narrow-hover");
    }
}

/// A floating window's top corners are rounded, and the desktop behind shows
/// through outside the arc. A maximized one has no corners to round.
#[test]
fn top_corners_rounded_when_floating() {
    let floating = Header::render(
        600,
        1,
        &ColorTheme::dark(),
        WindowState::ACTIVATED,
        GNOME_LAYOUT,
        None,
        Location::None,
    );
    assert_eq!(floating.at(0, 0).alpha(), 0, "top-left corner is cut away");
    assert_eq!(
        floating.at(floating.pixmap.width() - 1, 0).alpha(),
        0,
        "top-right corner is cut away"
    );
    assert_eq!(
        floating.at(0, floating.pixmap.height() - 1).alpha(),
        255,
        "the header meets the window square at the bottom"
    );

    let maximized = Header::render(
        600,
        1,
        &ColorTheme::dark(),
        WindowState::ACTIVATED | WindowState::MAXIMIZED,
        GNOME_LAYOUT,
        None,
        Location::None,
    );
    assert_eq!(
        maximized.at(0, 0).alpha(),
        255,
        "a maximized header fills its corners"
    );
}

/// The bar is whichever colour its map says, and the last row is the seam that
/// separates it from the window. The light map as well as the dark, which the
/// token-value tests below do not cover.
///
/// Sampled at `FLAT_X` rather than mid-width: the title is centred, and a
/// glyph landing on the sample point is what makes this kind of test pass for
/// the wrong reason.
#[test]
fn header_bar_colour_and_seam() {
    for theme in [ColorTheme::light(), ColorTheme::dark()] {
        let header = Header::render(
            600,
            1,
            &theme,
            WindowState::ACTIVATED,
            GNOME_LAYOUT,
            None,
            Location::None,
        );
        let flat = header.at(FLAT_X, HEADER_SIZE / 2);
        let expected = theme.active.headerbar.to_color_u8();
        assert_eq!(rgb(flat), rgb(expected), "the bar is its own colour");
        assert_eq!(flat.alpha(), 255, "the bar is opaque");

        let seam = header.at(FLAT_X, HEADER_SIZE - 1);
        assert_ne!(
            rgb(seam),
            rgb(flat),
            "the bottom row is darker than the bar"
        );
    }
}

/// The bar is the brand-tinted neutral the token ramp puts it at, and its
/// backdrop the step below.
///
/// This is the assertion that keeps the frame and the interface the same colour.
/// Nothing links the Rust to the Astra, so if the ramp moves in `Tokens.astra` and
/// not here, the title bar and the topbar 18px below it stop matching — and this
/// fails rather than someone noticing in a screenshot.
#[test]
fn header_bar_matches_token_ramp() {
    let theme = ColorTheme::dark();
    let active = Header::render(
        600,
        1,
        &theme,
        WindowState::ACTIVATED,
        GNOME_LAYOUT,
        None,
        Location::None,
    );
    assert_eq!(
        rgb(active.at(FLAT_X, HEADER_SIZE / 2)),
        BAR,
        "the active bar is neutral(30, 26)"
    );

    let backdrop = Header::render(
        600,
        1,
        &theme,
        WindowState::empty(),
        GNOME_LAYOUT,
        None,
        Location::None,
    );
    assert_eq!(
        rgb(backdrop.at(FLAT_X, HEADER_SIZE / 2)),
        BACKDROP,
        "a backdrop bar is neutral(16, 20)"
    );
}

/// The title and the window controls still read on the tinted bar.
///
/// A deeper bar is a darker bar, so this only ever gets easier — but it is the
/// check that makes the tint safe to move. AA wants 4.5:1 for text this size;
/// a 15px semibold title on a near-black bar clears that several times over, and
/// the number is asserted so a *lighter* bar cannot be introduced without the
/// contrast being looked at.
#[test]
fn header_title_and_glyph_contrast() {
    let theme = ColorTheme::dark();
    let title = theme.active.font_color.to_color_u8();
    let glyph = theme.active.button_icon.to_color_u8();
    let bar = theme.active.headerbar.to_color_u8();

    assert!(
        contrast(rgb(title), rgb(bar)) >= 7.0,
        "the title clears AAA on the bar, got {}",
        contrast(rgb(title), rgb(bar))
    );
    assert!(
        contrast(rgb(glyph), rgb(bar)) >= 4.5,
        "a window-control glyph clears AA, got {}",
        contrast(rgb(glyph), rgb(bar))
    );
}

/// GNOME puts a single close button at the right end, and it is painted whole.
///
/// The width is asserted, not just "something is painted": the control is a
/// 28px square 8px in from the edge, and the window's top corner is a 16px arc
/// that reaches into the bar. A control too close to the edge gets its corner
/// eaten by that arc, which is a clipped button rather than a missing one — and
/// counting non-background pixels cannot tell the two apart.
#[test]
fn close_button_at_right_end() {
    let header = Header::render(
        600,
        1,
        &ColorTheme::dark(),
        WindowState::ACTIVATED,
        GNOME_LAYOUT,
        None,
        Location::None,
    );
    let flat = rgb(header.at(FLAT_X, HEADER_SIZE / 2));
    let right = header.pixmap.width() - 1;

    // Across the control's middle, where it is at its full width.
    let painted: Vec<u32> = (0..80)
        .filter(|offset| rgb(header.at(right - offset, HEADER_SIZE / 2)) != flat)
        .collect();
    let (nearest, furthest) = (
        *painted.first().expect("a control is painted"),
        *painted.last().expect("a control is painted"),
    );
    assert_eq!(
        furthest - nearest + 1,
        BUTTON_SIZE as u32,
        "the control is size.sm across"
    );
    // The gap is measured from the canvas edge, and the header canvas is the
    // window's width plus both visible side borders — which it paints itself so
    // the rounded corners meet them cleanly. The buttons are arranged against
    // the window's width instead, so their offset lands inside that by up to
    // both borders' worth. Bounding it rather than fixing the discrepancy: the
    // 1px slop is upstream's own, and a test is the wrong place to quietly
    // change where the buttons go.
    assert!(
        (BUTTON_MARGIN as u32..=BUTTON_MARGIN as u32 + 2 * VISIBLE_BORDER_SIZE).contains(&nearest),
        "its outer edge is space.sm in from the window's, got {nearest}px"
    );

    // And near its own top-outer corner, which is where the window's 16px arc
    // would reach it: below the control's own rounding, so what is sampled is
    // its fill rather than its corner, but high enough that a window corner
    // biting into the bar would have taken this pixel.
    let top = (HEADER_SIZE - BUTTON_SIZE as u32) / 2;
    let outer = header.at(right - nearest, top + BUTTON_RADIUS as u32);
    assert_ne!(
        rgb(outer),
        flat,
        "the control's outer edge is not clipped by the window's corner"
    );
    assert_eq!(
        outer.alpha(),
        255,
        "and the corner has not cut a hole in it"
    );
}

/// A window control is a rounded square in the interface's default corner, not
/// Adwaita's circle.
///
/// Checked at the corners: a 28px circle inscribed in the same box leaves its
/// four corners on the bar, an 8px-radius square fills them. This is the one
/// difference a viewer reads first, and it is worth a test that fails if someone
/// restores `PathBuilder::from_circle`.
#[test]
fn window_control_is_rounded_square() {
    let header = Header::render(
        600,
        1,
        &ColorTheme::dark(),
        WindowState::ACTIVATED,
        GNOME_LAYOUT,
        None,
        Location::None,
    );
    let flat = rgb(header.at(FLAT_X, HEADER_SIZE / 2));
    let right = header.pixmap.width() - 1;
    // Just inside the control's own corner arc, which is well inside where a
    // circle of the same extent would already have curved away: at this point a
    // 28px circle is ~4px of empty bar from its own edge.
    let inset = BUTTON_RADIUS as u32 - 2;
    let x = right - BUTTON_MARGIN as u32 - inset;
    let y = (HEADER_SIZE - BUTTON_SIZE as u32) / 2 + inset;
    assert_ne!(
        rgb(header.at(x, y)),
        flat,
        "the control's corner is filled, so it is a square and not a circle"
    );
}
