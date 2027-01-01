use log::{debug, warn};
use smithay_client_toolkit::reexports::csd_frame::{WindowManagerCapabilities, WindowState};
use tiny_skia::{FillRule, LineCap, LineJoin, Path, PathBuilder, PixmapMut, Stroke, Transform};

use crate::theme::HEADER_SIZE;
use crate::{theme::ColorMap, Location, SkiaResult};

/// The painted control's size in logical points, square.
///
/// `size.sm` from `ui/Tokens.astra`. The interface's default control is 32px and
/// the topbar draws its own at 38; a window control is the quiet end of that
/// range, and 28 in a 38px bar leaves the 5px of air above and below that the
/// design keeps around a control in a row.
pub(crate) const BUTTON_SIZE: f32 = 28.;
/// The control's corner. `radius.soft` — the interface's default corner, on
/// cards and controls alike, which is what makes these read as the topbar's
/// buttons rather than as a desktop's.
pub(crate) const BUTTON_RADIUS: f32 = 8.;
/// Distance from the window's edge to the outermost control. `space.sm`, and it
/// has to be at least this: the window's top corner is a 16px arc, which at the
/// control's top edge has already eaten 4.4px of the bar's width, so a control
/// any closer than this is clipped by the corner it sits under.
pub(crate) const BUTTON_MARGIN: f32 = 8.;
/// Gap between two controls. `space.xs` again: tighter than the topbar's 10px
/// because these are one cluster of three rather than three separate
/// affordances, which is also how the desktop groups them.
const BUTTON_SPACING: f32 = 4.;
/// How far past the paint a click still counts, so a pointer just off a control
/// presses it rather than grabbing the bar.
const BUTTON_HIT_MARGIN: f32 = 2.;
/// The glyph grid inside a control. `size.iconSmall` — the interface's own small
/// cut, drawn on a 16px box with its margin already in it. Every icon coordinate
/// below is in these units, centred in the control.
const ICON_BOX: f32 = 16.;
/// The stroke the interface's icons are cut at, with round caps and joins.
const ICON_STROKE: f32 = 1.75;

#[derive(Debug)]
pub(crate) struct Buttons {
    // Sorted by order vec of buttons for the left and right sides
    buttons_left: Vec<Button>,
    buttons_right: Vec<Button>,
    layout_config: Option<(String, String)>,
}

type ButtonLayout = (Vec<Button>, Vec<Button>);

impl Default for Buttons {
    fn default() -> Self {
        let (buttons_left, buttons_right) = Buttons::get_default_buttons_layout();

        Self {
            buttons_left,
            buttons_right,
            layout_config: None,
        }
    }
}

impl Buttons {
    pub fn new(layout_config: Option<(String, String)>) -> Self {
        match Buttons::parse_button_layout(layout_config.clone()) {
            Some((buttons_left, buttons_right)) => Self {
                buttons_left,
                buttons_right,
                layout_config,
            },
            _ => Self::default(),
        }
    }

    /// Rearrange the buttons with the new width.
    pub fn arrange(&mut self, width: u32, margin_h: f32) {
        let mut left_x = BUTTON_MARGIN + margin_h;
        let mut right_x = width as f32 - BUTTON_MARGIN;

        for button in &mut self.buttons_left {
            button.offset = left_x;

            // Add the button size plus spacing
            left_x += BUTTON_SIZE + BUTTON_SPACING;
        }

        for button in &mut self.buttons_right {
            // Subtract the button size.
            right_x -= BUTTON_SIZE;

            // Update it
            button.offset = right_x;

            // Subtract spacing for the next button.
            right_x -= BUTTON_SPACING;
        }
    }

    /// Find the coordinate of the button.
    pub fn find_button(&self, x: f64, y: f64) -> Location {
        let x = x as f32;
        let y = y as f32;
        let buttons = self.buttons_left.iter().chain(self.buttons_right.iter());

        for button in buttons {
            if button.contains(x, y) {
                return Location::Button(button.kind);
            }
        }

        Location::Head
    }

    pub fn update_wm_capabilities(&mut self, wm_capabilites: WindowManagerCapabilities) {
        let supports_maximize = wm_capabilites.contains(WindowManagerCapabilities::MAXIMIZE);
        let supports_minimize = wm_capabilites.contains(WindowManagerCapabilities::MINIMIZE);

        self.update_buttons(supports_maximize, supports_minimize);
    }

    pub fn update_buttons(&mut self, supports_maximize: bool, supports_minimize: bool) {
        let is_supported = |button: &Button| match button.kind {
            ButtonKind::Close => true,
            ButtonKind::Maximize => supports_maximize,
            ButtonKind::Minimize => supports_minimize,
        };

        let (buttons_left, buttons_right) =
            Buttons::parse_button_layout(self.layout_config.clone())
                .unwrap_or_else(Buttons::get_default_buttons_layout);

        self.buttons_left = buttons_left.into_iter().filter(is_supported).collect();
        self.buttons_right = buttons_right.into_iter().filter(is_supported).collect();
    }

    pub fn right_buttons_start_x(&self) -> Option<f32> {
        self.buttons_right.last().map(|button| button.x())
    }

    pub fn left_buttons_end_x(&self) -> Option<f32> {
        self.buttons_left.last().map(|button| button.end_x())
    }

    #[allow(clippy::too_many_arguments)]
    pub fn draw(
        &self,
        start_x: f32,
        end_x: f32,
        scale: f32,
        colors: &ColorMap,
        mouse_location: Location,
        pixmap: &mut PixmapMut,
        resizable: bool,
        state: &WindowState,
    ) {
        let left_buttons_right_limit =
            self.right_buttons_start_x().unwrap_or(end_x).min(end_x) - BUTTON_SPACING;
        let buttons_left = self.buttons_left.iter().map(|x| (x, Side::Left));
        let buttons_right = self.buttons_right.iter().map(|x| (x, Side::Right));

        for (button, side) in buttons_left.chain(buttons_right) {
            let is_visible = button.x() > start_x && button.end_x() < end_x
                // If we have buttons from both sides and they overlap, prefer the right side
                && (side == Side::Right || button.end_x() < left_buttons_right_limit);

            if is_visible {
                button.draw(scale, colors, mouse_location, pixmap, resizable, state);
            }
        }
    }

    fn parse_button_layout(sides: Option<(String, String)>) -> Option<ButtonLayout> {
        let Some((left_side, right_side)) = sides else {
            return None;
        };

        let buttons_left = Buttons::parse_button_layout_side(left_side, Side::Left);
        let buttons_right = Buttons::parse_button_layout_side(right_side, Side::Right);

        if buttons_left.is_empty() && buttons_right.is_empty() {
            warn!("No valid buttons found in configuration");
            return None;
        }

        Some((buttons_left, buttons_right))
    }

    fn parse_button_layout_side(config: String, side: Side) -> Vec<Button> {
        let mut buttons: Vec<Button> = vec![];

        for button in config.split(',').take(3) {
            let button_kind = match button {
                "close" => ButtonKind::Close,
                "maximize" => ButtonKind::Maximize,
                "minimize" => ButtonKind::Minimize,
                "appmenu" => {
                    debug!("Ignoring \"appmenu\" button");
                    continue;
                }
                _ => {
                    warn!("Ignoring unknown button type: {button}");
                    continue;
                }
            };

            buttons.push(Button::new(button_kind));
        }

        // For the right side, we need to revert the order
        if side == Side::Right {
            buttons.into_iter().rev().collect()
        } else {
            buttons
        }
    }

    fn get_default_buttons_layout() -> ButtonLayout {
        (
            vec![],
            vec![
                Button::new(ButtonKind::Close),
                Button::new(ButtonKind::Maximize),
                Button::new(ButtonKind::Minimize),
            ],
        )
    }
}

#[derive(Debug, Clone)]
pub(crate) struct Button {
    /// The button offset into the header bar canvas.
    offset: f32,
    /// The kind of the button.
    kind: ButtonKind,
}

impl Button {
    pub fn new(kind: ButtonKind) -> Self {
        Self { offset: 0., kind }
    }

    /// Half the control's extent, for centring it on a point.
    pub fn half(&self) -> f32 {
        BUTTON_SIZE / 2.0
    }

    pub fn x(&self) -> f32 {
        self.offset
    }

    pub fn center_x(&self) -> f32 {
        self.offset + self.half()
    }

    /// Centred in the bar, rather than measured down from its top edge, so the
    /// circle stays centred if the bar's height changes.
    pub fn center_y(&self) -> f32 {
        HEADER_SIZE as f32 / 2.0
    }

    pub fn end_x(&self) -> f32 {
        self.offset + BUTTON_SIZE
    }

    fn contains(&self, x: f32, y: f32) -> bool {
        let half = self.half() + BUTTON_HIT_MARGIN;
        x > self.offset - BUTTON_HIT_MARGIN
            && x < self.end_x() + BUTTON_HIT_MARGIN
            && y > self.center_y() - half
            && y < self.center_y() + half
    }

    pub fn draw(
        &self,
        scale: f32,
        colors: &ColorMap,
        mouse_location: Location,
        pixmap: &mut PixmapMut,
        resizable: bool,
        state: &WindowState,
    ) -> SkiaResult {
        let button_bg = if mouse_location == Location::Button(self.kind)
            && (resizable || self.kind != ButtonKind::Maximize)
        {
            colors.button_hover_paint()
        } else {
            colors.button_idle_paint()
        };

        // Convert to pixels.
        let x = self.center_x() * scale;
        let y = self.center_y() * scale;
        let extent = BUTTON_SIZE * scale;
        // One icon-box unit in canvas pixels. The icons are drawn at the 16pt
        // size they were designed at, inside the control, so a unit is the
        // scale factor and nothing else.
        let unit = scale;

        // The control's own fill: a rounded square in the interface's default
        // corner, not a circle. The circle was Adwaita's; every control in this
        // interface — the topbar's toggles included — is a `radius.soft` square,
        // and that is the single most visible thing telling a viewer whose bar
        // this is.
        let control = rounded_square(
            x - extent / 2.,
            y - extent / 2.,
            extent,
            BUTTON_RADIUS * scale,
        )?;
        pixmap.fill_path(
            &control,
            &button_bg,
            FillRule::Winding,
            Transform::identity(),
            None,
        );

        let icon_paint = colors.button_icon_paint();
        let stroke = Stroke {
            width: ICON_STROKE * unit,
            line_cap: LineCap::Round,
            line_join: LineJoin::Round,
            ..Default::default()
        };
        // Icon-box coordinates to canvas pixels, centred on the control.
        let at = |ix: f32, iy: f32| {
            (
                x + (ix - ICON_BOX / 2.0) * unit,
                y + (iy - ICON_BOX / 2.0) * unit,
            )
        };

        let icon = match self.kind {
            // An X, on the same 16-unit box the interface's own `close` glyph is
            // cut on.
            ButtonKind::Close => {
                let mut pb = PathBuilder::new();
                for (from, to) in [((5., 11.), (11., 5.)), ((5., 5.), (11., 11.))] {
                    let (sx, sy) = at(from.0, from.1);
                    let (ex, ey) = at(to.0, to.1);
                    pb.move_to(sx, sy);
                    pb.line_to(ex, ey);
                }
                pb.finish()?
            }
            // A rounded square, 9.5 units for maximize and 7 for the restore
            // glyph a maximized window shows instead. Its corner is the
            // interface's `radius.tight` scaled into the icon box, so the glyph
            // is a small copy of the control around it rather than a rounder or
            // sharper shape.
            ButtonKind::Maximize => {
                let inset = if state.contains(WindowState::MAXIMIZED) {
                    4.5
                } else {
                    3.25
                };
                let (left, top) = at(inset, inset);
                rounded_square(left, top, (ICON_BOX - inset * 2.) * unit, 2.25 * unit)?
            }
            // A bar along where the window's bottom edge is.
            ButtonKind::Minimize => {
                let mut pb = PathBuilder::new();
                let (sx, sy) = at(4.5, 11.5);
                let (ex, ey) = at(11.5, 11.5);
                pb.move_to(sx, sy);
                pb.line_to(ex, ey);
                pb.finish()?
            }
        };
        pixmap.stroke_path(&icon, &icon_paint, &stroke, Transform::identity(), None);

        Some(())
    }
}

#[derive(Debug, Copy, Clone, PartialEq, Eq)]
pub enum ButtonKind {
    Close,
    Maximize,
    Minimize,
}

#[derive(Debug, Copy, Clone, PartialEq, Eq)]
pub enum Side {
    Left,
    Right,
}

/// A square with rounded corners, as a closed path — filled for a control, and
/// stroked for the maximize glyph.
///
/// tiny-skia has circles and rectangles but nothing between them, and a
/// `radius.soft` control is the shape this whole bar is made of.
fn rounded_square(left: f32, top: f32, size: f32, radius: f32) -> Option<Path> {
    // The distance along each tangent that turns a cubic into a quarter circle.
    let kappa = 0.552_284_8 * radius;
    let right = left + size;
    let bottom = top + size;

    let mut pb = PathBuilder::new();
    pb.move_to(left + radius, top);
    pb.line_to(right - radius, top);
    pb.cubic_to(
        right - radius + kappa,
        top,
        right,
        top + radius - kappa,
        right,
        top + radius,
    );
    pb.line_to(right, bottom - radius);
    pb.cubic_to(
        right,
        bottom - radius + kappa,
        right - radius + kappa,
        bottom,
        right - radius,
        bottom,
    );
    pb.line_to(left + radius, bottom);
    pb.cubic_to(
        left + radius - kappa,
        bottom,
        left,
        bottom - radius + kappa,
        left,
        bottom - radius,
    );
    pb.line_to(left, top + radius);
    pb.cubic_to(
        left,
        top + radius - kappa,
        left + radius - kappa,
        top,
        left + radius,
        top,
    );
    pb.close();
    pb.finish()
}
