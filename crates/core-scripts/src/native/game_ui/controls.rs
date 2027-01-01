use asterune_game_core::astrux::{
    Callback, Cx, El, Event, KeyChord, TextXAlignment, UDim2, Vec2, component, frame,
    scrolling_frame, text_button,
};
use asterune_game_core::enums::{USER_INPUT_TYPE_MOUSE_BUTTONS, USER_INPUT_TYPE_MOUSE_MOVEMENT};
use asterune_game_core::gui::access::{AccessibleRole, Checked};
use asterune_game_core::input::InputRecord;
use asterune_game_core::native::Result;
use asterune_game_core::world_api::{
    Color, GuiObject, ScrollingFrameMut, ScrollingFrameRef, WorldEdit,
};

use super::motion::glide;
use super::parts::{
    Align, Fit, Flow, Justify, Weight, flow, glass, icon, inset, line, pane, paragraph, shadow,
    text,
};
use super::tokens::{clear, color, control as size, motion, radius, text as type_size};

const LEFT: u32 = 276;
const RIGHT: u32 = 275;

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Fill {
    pub color: Color,
    pub clear: f32,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Look {
    pub rest: Fill,
    pub hover: Fill,
    pub press: Fill,
    pub ink: Color,
}

pub mod looks {
    use super::{Color, Fill, Look, clear, color};

    const fn look(rest: Color, hover: Color, press: Color, ink: Color) -> Look {
        const fn solid(color: Color) -> Fill {
            Fill { color, clear: 0.0 }
        }
        Look {
            rest: solid(rest),
            hover: solid(hover),
            press: solid(press),
            ink,
        }
    }

    const fn wash(color: Color, [rest, hover, press]: [f32; 3], ink: Color) -> Look {
        const fn thin(color: Color, clear: f32) -> Fill {
            Fill { color, clear }
        }
        Look {
            rest: thin(color, rest),
            hover: thin(color, hover),
            press: thin(color, press),
            ink,
        }
    }

    const fn veil(rest: f32, hover: f32, press: f32, ink: Color) -> Look {
        wash(color::LIGHT, [rest, hover, press], ink)
    }

    pub const PRIMARY: Look = look(
        color::ACCENT,
        color::ACCENT_HOVER,
        color::ACCENT_PRESSED,
        color::TEXT,
    );
    pub const DANGER: Look = look(
        color::DANGER_PLATE,
        color::DANGER_PLATE_HOVER,
        color::DANGER_PLATE_PRESSED,
        color::TEXT,
    );
    pub const QUIET: Look = veil(
        clear::CONTROL,
        clear::CONTROL_HOVER,
        clear::CONTROL_PRESSED,
        color::TEXT,
    );
    pub const GHOST: Look = veil(1.0, clear::FILL_HOVER, clear::FILL_PRESSED, color::MUTED);
    pub const PLAIN: Look = veil(1.0, clear::FILL_HOVER, clear::FILL_PRESSED, color::TEXT);
    pub const GHOST_DANGER: Look = veil(1.0, clear::FILL_HOVER, clear::FILL_PRESSED, color::DANGER);
    pub const LIT: Look = wash(
        color::ACCENT,
        [clear::LIT, clear::LIT_HOVER, clear::LIT_PRESSED],
        color::TEXT,
    );
    pub const HELD: Look = veil(
        clear::CONTROL_HOVER,
        clear::CONTROL_PRESSED,
        clear::SWITCH_OFF,
        color::TEXT,
    );
    pub const OFF: Look = veil(
        clear::SWITCH_OFF,
        clear::SWITCH_OFF - 0.06,
        clear::SWITCH_OFF - 0.12,
        color::TEXT,
    );
}

struct Pressable {
    look: Look,
    button: El,
}

pub fn pressable(key: impl std::fmt::Display, look: Look, dress: impl FnOnce(El) -> El) -> El {
    let button = dress(text_button("").auto_button_color(false).border_size(0));
    component(pressed_or_not, Pressable { look, button }).key(key)
}

fn pressed_or_not(cx: &mut Cx, props: &Pressable) -> El {
    let (hovered, set_hovered) = cx.use_transient_state(|| false);
    let (pressed, set_pressed) = cx.use_transient_state(|| false);
    let fill = if pressed {
        props.look.press
    } else if hovered {
        props.look.hover
    } else {
        props.look.rest
    };
    props
        .button
        .clone()
        .background(fill.color)
        .background_transparency(fill.clear)
        .on_pointer_entered(move |event| event.set(set_hovered, true))
        .on_pointer_exited(move |event| {
            event.set(set_hovered, false);
            event.set(set_pressed, false);
        })
        .on_pressed(move |event| event.set(set_pressed, true))
        .on_released(move |event| event.set(set_pressed, false))
}

pub fn button(
    key: impl std::fmt::Display,
    look: Look,
    label: &str,
    mark: Option<&str>,
    dress: impl FnOnce(El) -> El,
) -> El {
    pressable(key, look, |plate| {
        dress(plate.accessible_name(label).corner_radius(radius::CONTROL))
            .child(flow(Flow::Row, 8, Align::Center, Justify::Center))
            .children(mark.map(|mark| icon(mark, size::ICON, look.ink).key("icon").name("Icon")))
            .child(
                text(label, type_size::LABEL, Weight::Medium)
                    .key("label")
                    .name("Label")
                    .automatic_size(Fit::X)
                    .size(UDim2::new(0.0, 0, 1.0, 0))
                    .text_color(look.ink),
            )
    })
}

pub fn icon_button(
    key: impl std::fmt::Display,
    look: Look,
    mark: &str,
    mark_size: i32,
    label: &str,
    dress: impl FnOnce(El) -> El,
) -> El {
    pressable(key, look, |plate| {
        dress(plate.accessible_name(label).corner_radius(radius::CONTROL)).child(
            icon(mark, mark_size, look.ink)
                .key("icon")
                .name("Icon")
                .anchor_point(Vec2::splat(0.5))
                .position(UDim2::from_scale(0.5, 0.5)),
        )
    })
}

pub fn watched(el: El, watch: &Callback<()>) -> El {
    let (entered, focused) = (watch.clone(), watch.clone());
    el.on_pointer_entered(move |event| entered.call(event, ()))
        .on_focused(move |event| focused.call(event, ()))
}

struct Switch {
    label: String,
    on: bool,
    change: Callback<bool>,
    watch: Callback<()>,
}

pub fn switch(label: &str, on: bool, change: Callback<bool>, watch: Callback<()>) -> El {
    component(
        switch_view,
        Switch {
            label: label.to_owned(),
            on,
            change,
            watch,
        },
    )
    .key("control")
}

fn switch_view(cx: &mut Cx, props: &Switch) -> El {
    let on = props.on;
    let edge = (size::SWITCH_HEIGHT - size::KNOB) / 2;
    let rest = if on {
        size::SWITCH_WIDTH - size::KNOB - edge
    } else {
        edge
    };
    let x = glide(cx, rest as f32, motion::QUICK).round() as i32;
    let change = props.change.clone();
    pressable(
        "switch",
        if on { looks::PRIMARY } else { looks::OFF },
        |plate| {
            watched(plate, &props.watch)
                .name("Switch")
                .accessible_name(&*props.label)
                .accessible_role(AccessibleRole::Switch)
                .accessible_checked(if on { Checked::On } else { Checked::Off })
                .corner_radius(radius::PILL)
                .size(UDim2::from_offset(size::SWITCH_WIDTH, size::SWITCH_HEIGHT))
                .on_activated(move |event| change.call(event, !on))
                .child(
                    frame()
                        .key("knob")
                        .name("Knob")
                        .background(color::PLATE)
                        .background_transparency(0.0)
                        .border_size(0)
                        .catches_pointer(false)
                        .corner_radius(radius::PILL)
                        .position(UDim2::from_offset(x, edge))
                        .size(UDim2::from_offset(size::KNOB, size::KNOB)),
                )
        },
    )
}

pub fn segments(
    label: &str,
    options: &[(String, &str)],
    at: usize,
    choose: Callback<usize>,
    watch: Callback<usize>,
) -> El {
    let share = 1.0 / options.len().max(1) as f32;
    let inset = size::INSET;
    pane()
        .key("control")
        .name("Segments")
        .background(color::LIGHT)
        .background_transparency(clear::CONTROL)
        .corner_radius(radius::CONTROL)
        .size(UDim2::from_offset(size::WIDTH, size::ROW))
        .children(options.iter().enumerate().map(|(index, (id, name))| {
            let chosen = index == at;
            let look = if chosen { looks::LIT } else { looks::GHOST };
            let choose = choose.clone();
            let watch = watch.clone();
            let watch =
                Callback::new(move |event: &mut Event<'_, '_>, ()| watch.call(event, index));
            pressable(id, look, |plate| {
                watched(plate, &watch)
                    .name(format!("Option_{id}"))
                    .accessible_name(format!("{label}: {name}"))
                    .accessible_selected(chosen)
                    .corner_radius(radius::INNER)
                    .position(UDim2::new(index as f32 * share, inset, 0.0, inset))
                    .size(UDim2::new(share, -2 * inset, 1.0, -2 * inset))
                    .on_activated(move |event| choose.call(event, index))
                    .child(
                        line(*name, type_size::CAPTION, Weight::Medium)
                            .key("label")
                            .name("Label")
                            .size(UDim2::from_scale(1.0, 1.0))
                            .text_color(look.ink)
                            .text_x_alignment(TextXAlignment::Center),
                    )
            })
        }))
}

pub fn dropdown(label: &str, value: &str, open: Callback<Vec2>, watch: Callback<()>) -> El {
    let look = looks::QUIET;
    pressable("control", look, |plate| {
        watched(plate, &watch)
            .name("Dropdown")
            .accessible_name(format!("{label}: {value}"))
            .corner_radius(radius::CONTROL)
            .size(UDim2::from_offset(size::WIDTH, size::ROW))
            .on_activated(move |event| -> Result {
                let Some(button) = event.target() else {
                    return Ok(());
                };
                let at = event.scene().gui_rect(button)?.position;
                open.call(event, at)
            })
            .child(
                line(value, type_size::CAPTION, Weight::Medium)
                    .key("value")
                    .name("Value")
                    .position(UDim2::from_offset(size::LIST_INSET + 8, 0))
                    .size(UDim2::new(1.0, -(size::LIST_INSET + 8 + 32), 1.0, 0)),
            )
            .child(
                icon("chevron-down", 14, color::MUTED)
                    .key("icon")
                    .name("Icon")
                    .anchor_point(Vec2::new(1.0, 0.5))
                    .position(UDim2::new(1.0, -10, 0.5, 0)),
            )
    })
}

pub fn options_height(count: usize) -> i32 {
    count as i32 * size::ROW + 2 * size::LIST_INSET
}

pub fn options(
    label: &str,
    options: &[(String, &str)],
    at: usize,
    choose: Callback<usize>,
    watch: Callback<usize>,
) -> El {
    use asterune_game_core::astrux::FocusScope;
    glass(clear::SHEET, radius::HUD)
        .name("OptionList")
        .accessible_name(label)
        .active(true)
        .focus_scope(FocusScope::Trap)
        .size(UDim2::from_offset(
            size::WIDTH,
            options_height(options.len()),
        ))
        .child(shadow())
        .child(flow(Flow::Column, 0, Align::Stretch, Justify::Start))
        .child(inset(size::LIST_INSET, size::LIST_INSET))
        .children(options.iter().enumerate().map(|(index, (id, name))| {
            let chosen = index == at;
            let look = if chosen { looks::LIT } else { looks::PLAIN };
            let choose = choose.clone();
            let watch = watch.clone();
            let watch =
                Callback::new(move |event: &mut Event<'_, '_>, ()| watch.call(event, index));
            pressable(id, look, |plate| {
                watched(plate, &watch)
                    .name(format!("Option_{id}"))
                    .accessible_name(*name)
                    .accessible_selected(chosen)
                    .corner_radius(radius::CONTROL)
                    .layout_order(index as i32 + 1)
                    .size(UDim2::new(1.0, 0, 0.0, size::ROW))
                    .on_activated(move |event| choose.call(event, index))
                    .child(
                        line(*name, type_size::CAPTION, Weight::Medium)
                            .key("label")
                            .name("Label")
                            .position(UDim2::from_offset(8, 0))
                            .size(UDim2::new(1.0, -(8 + 28), 1.0, 0))
                            .text_color(look.ink),
                    )
                    .children(chosen.then(|| {
                        icon("check", 14, color::ACCENT_TEXT)
                            .key("check")
                            .name("Check")
                            .anchor_point(Vec2::new(1.0, 0.5))
                            .position(UDim2::new(1.0, -8, 0.5, 0))
                    }))
            })
        }))
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Range {
    pub min: f64,
    pub max: f64,
    pub step: f64,
}

impl Range {
    pub fn snap(self, value: f64) -> f64 {
        let steps = ((value - self.min) / self.step + 0.5).floor();
        let snapped = ((self.min + steps * self.step) * 100.0 + 0.5).floor() / 100.0;
        snapped.clamp(self.min, self.max)
    }

    fn share(self, value: f64) -> f32 {
        ((value - self.min) / (self.max - self.min)).clamp(0.0, 1.0) as f32
    }
}

struct Slider {
    label: String,
    value: f64,
    range: Range,
    shown: String,
    change: Callback<f64>,
    watch: Callback<()>,
}

pub fn slider(
    label: &str,
    value: f64,
    range: Range,
    shown: String,
    change: Callback<f64>,
    watch: Callback<()>,
) -> El {
    component(
        slider_view,
        Slider {
            label: label.to_owned(),
            value,
            range,
            shown,
            change,
            watch,
        },
    )
    .key("control")
}

fn dragged(scene: &WorldEdit, cursor: u64) -> (Option<f32>, bool, u64) {
    const BEGIN: u32 = 0;
    const CHANGE: u32 = 1;
    let log = scene.input().records();
    let (mut x, mut released) = (None, false);
    for record in log.since(cursor) {
        let (state, at) = match record {
            InputRecord::Input { event, .. }
                if event.input_type == USER_INPUT_TYPE_MOUSE_MOVEMENT
                    || event.input_type == *USER_INPUT_TYPE_MOUSE_BUTTONS.start() =>
            {
                (event.state, event.position.x)
            }
            InputRecord::Touch { touch, .. } => (touch.state, touch.position.x),
            _ => continue,
        };
        x = Some(at);
        released |= state != BEGIN && state != CHANGE;
    }
    (x, released, log.end())
}

fn slider_view(cx: &mut Cx, props: &Slider) -> El {
    let range = props.range;
    let value = props.value;
    let track = cx.use_element();
    let seen = cx.scene().input().records().end();
    let cursor = cx.use_ref(|| seen);
    let (held, set_held) = cx.use_transient_state(|| false);
    let report = {
        let change = props.change.clone();
        move |event: &mut Event<'_, '_>, next: f64| {
            let next = range.snap(next);
            if next != value {
                change.call(event, next)
            } else {
                Ok(())
            }
        }
    };
    {
        let report = report.clone();
        cx.use_effect_each_render(move |event| {
            let from = event.with_ref(cursor, |cursor| *cursor).unwrap_or(0);
            let (x, released, end) = dragged(event.scene(), from);
            event.with_ref(cursor, |cursor| *cursor = end);
            if !held {
                return;
            }
            let rect = event
                .element(track)
                .and_then(|track| event.scene().gui_rect(track).ok());
            if let (Some(x), Some(rect)) = (x, rect) {
                let knob = size::SLIDER_KNOB as f32;
                let room = (rect.size.x - knob).max(1.0);
                let share = ((x - rect.position.x - knob / 2.0) / room).clamp(0.0, 1.0);
                let next = range.min + f64::from(share) * (range.max - range.min);
                if let Err(problem) = report(event, next) {
                    tracing::warn!("slider: {problem}");
                }
            }
            if released {
                event.set(set_held, false);
            }
        });
    }
    let step = |by: f64| {
        let report = report.clone();
        move |event: &mut Event<'_, '_>| report(event, value + by * range.step)
    };
    let asked = report.clone();
    let share = range.share(value);
    let knob = size::SLIDER_KNOB;
    pane()
        .name("SliderRow")
        .size(UDim2::from_offset(size::WIDTH, size::ROW))
        .child(
            text(&*props.shown, type_size::CAPTION, Weight::Medium)
                .key("value")
                .name("Value")
                .anchor_point(Vec2::new(1.0, 0.0))
                .position(UDim2::from_scale(1.0, 0.0))
                .size(UDim2::new(0.0, size::SLIDER_VALUE, 1.0, 0))
                .text_x_alignment(TextXAlignment::Right),
        )
        .child(
            watched(text_button(""), &props.watch)
                .key("slider")
                .name("Slider")
                .element_ref(track)
                .accessible_name(&*props.label)
                .accessible_role(AccessibleRole::Slider)
                .accessible_value(value, range.min, range.max)
                .auto_button_color(false)
                .background_transparency(1.0)
                .border_size(0)
                .corner_radius(radius::CONTROL)
                .size(UDim2::new(1.0, -(size::SLIDER_VALUE + 8), 1.0, 0))
                .on_pressed(move |event| {
                    event.set(set_held, true);
                    let track = event.element(track).map(|track| track.upcast());
                    event.scene().ui_mut()?.set_focused_object(track)
                })
                .on_key(KeyChord::key(LEFT), step(-1.0))
                .on_key(KeyChord::key(RIGHT), step(1.0))
                .on_change("AccessibleValue", move |event| -> Result {
                    let Some(slider) = event.target() else {
                        return Ok(());
                    };
                    let slider = slider.upcast::<GuiObject>();
                    let written = event.scene().read().gui(slider)?.accessible_value();
                    if written != value {
                        asked(event, written)?;
                        event.target_gui()?.set_accessible_value(value)?;
                    }
                    Ok(())
                })
                .children([
                    pane()
                        .key("track")
                        .name("Track")
                        .anchor_point(Vec2::new(0.0, 0.5))
                        .background(color::LIGHT)
                        .background_transparency(clear::CONTROL_PRESSED)
                        .corner_radius(radius::PILL)
                        .position(UDim2::from_scale(0.0, 0.5))
                        .size(UDim2::new(1.0, 0, 0.0, size::SLIDER_TRACK)),
                    pane()
                        .key("fill")
                        .name("Fill")
                        .anchor_point(Vec2::new(0.0, 0.5))
                        .background(color::ACCENT)
                        .background_transparency(0.0)
                        .corner_radius(radius::PILL)
                        .position(UDim2::from_scale(0.0, 0.5))
                        .size(UDim2::new(
                            share,
                            (knob as f32 * (1.0 - share) + 0.5).floor() as i32,
                            0.0,
                            size::SLIDER_TRACK,
                        )),
                    pane()
                        .key("knob")
                        .name("Knob")
                        .anchor_point(Vec2::new(share, 0.5))
                        .background(color::PLATE)
                        .background_transparency(0.0)
                        .corner_radius(radius::PILL)
                        .position(UDim2::from_scale(share, 0.5))
                        .size(UDim2::from_offset(knob, knob)),
                ]),
        )
}

struct Scroller {
    name: &'static str,
    gap: i32,
    gutter: i32,
    log: Option<Log>,
    view: El,
    children: Vec<El>,
}

#[derive(Clone, Copy)]
pub struct Log {
    pub most: i32,
    pub indent: i32,
}

pub fn scroller(
    key: impl std::fmt::Display,
    name: &'static str,
    gap: i32,
    gutter: i32,
    children: Vec<El>,
    dress: impl FnOnce(El) -> El,
) -> El {
    scrolling(key, name, [gap, gutter], None, children, dress)
}

pub fn tail(
    key: impl std::fmt::Display,
    name: &'static str,
    gap: i32,
    gutter: i32,
    log: Log,
    children: Vec<El>,
    dress: impl FnOnce(El) -> El,
) -> El {
    scrolling(key, name, [gap, gutter], Some(log), children, dress)
}

fn scrolling(
    key: impl std::fmt::Display,
    name: &'static str,
    [gap, gutter]: [i32; 2],
    log: Option<Log>,
    children: Vec<El>,
    dress: impl FnOnce(El) -> El,
) -> El {
    let view = dress(
        scrolling_frame()
            .background_transparency(1.0)
            .border_size(0)
            .clips_descendants(true)
            .scroll_bar_color(color::LIGHT)
            .scroll_bar_opacity(0.25)
            .set("ScrollBarThickness", 4),
    );
    component(
        scroller_view,
        Scroller {
            name,
            gap,
            gutter,
            log,
            view,
            children,
        },
    )
    .key(key)
}

fn scroller_view(cx: &mut Cx, props: &Scroller) -> El {
    let (view, content) = (cx.use_element(), cx.use_element());
    let (tall, set_tall) = cx.use_transient_state(|| 0);
    let log = props.log;
    cx.use_effect_each_render(move |event| {
        let now = event.element(content).and_then(|id| {
            let rect = event.scene().gui_rect(id).ok()?;
            Some(rect.size.y.round() as i32)
        });
        let Some(now) = now.filter(|now| *now != tall) else {
            return;
        };
        event.set(set_tall, now);
        if let Some(log) = log
            && let Some(view) = event.element(view)
        {
            let world = event.scene().world();
            let end = |tall: i32| (tall - log.most).max(0) as f32;
            let following = ScrollingFrameRef::of(world, view.id())
                .is_ok_and(|view| view.canvas_position().y >= end(tall) - 2.0);
            if following {
                let _ = ScrollingFrameMut::unchecked(world, view.id())
                    .set_canvas_position(Vec2::new(0.0, end(now)));
            }
        }
    });
    let mut frame = props.view.clone();
    if let Some(log) = log {
        frame = frame.size(UDim2::new(1.0, -log.indent, 0.0, tall.min(log.most)));
    }
    frame
        .name(props.name)
        .element_ref(view)
        .set("CanvasSize", UDim2::from_offset(0, tall))
        .child(
            pane()
                .key("content")
                .name("Content")
                .element_ref(content)
                .automatic_size(Fit::Y)
                .size(UDim2::new(1.0, -props.gutter, 0.0, 0))
                .child(flow(
                    Flow::Column,
                    props.gap,
                    Align::Stretch,
                    Justify::Start,
                ))
                .children(props.children.iter().cloned()),
        )
}

pub fn sheet(name: &str, title: &str, body: &str, width: i32, answers: Vec<El>) -> El {
    use asterune_game_core::astrux::FocusScope;
    glass(clear::SHEET, radius::PANEL)
        .key("sheet")
        .name(name)
        .accessible_name(title)
        .active(true)
        .anchor_point(Vec2::splat(0.5))
        .automatic_size(Fit::Y)
        .focus_scope(FocusScope::Trap)
        .position(UDim2::from_scale(0.5, 0.5))
        .size(UDim2::from_offset(width, 0))
        .children([
            shadow(),
            flow(Flow::Column, 6, Align::Stretch, Justify::Start),
            inset(20, 20),
            text(title, type_size::TITLE, Weight::SemiBold)
                .key("title")
                .name("SheetTitle")
                .size(UDim2::new(1.0, 0, 0.0, 22)),
            paragraph(body, type_size::LABEL)
                .key("body")
                .name("SheetBody"),
            pane()
                .key("answers")
                .name("SheetAnswers")
                .size(UDim2::new(1.0, 0, 0.0, size::HEIGHT + 14))
                .child(flow(Flow::Row, 8, Align::End, Justify::End))
                .children(answers),
        ])
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn range_snaps_to_steps_and_ends() {
        let range = Range {
            min: 0.5,
            max: 2.0,
            step: 0.05,
        };
        assert_eq!(range.snap(0.9774), 1.0);
        assert_eq!(range.snap(0.12), 0.5);
        assert_eq!(range.snap(7.0), 2.0);
    }
}
