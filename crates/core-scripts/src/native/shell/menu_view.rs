use asterune_game_core::astrux::{
    Callback, Cx, El, Event, FocusScope, UDim2, Vec2, component, frame, text_button,
};
use asterune_game_core::project_settings::Control;
use asterune_game_core::world_api::Color;

use super::super::preferences::{self, Kind, Row};
use crate::native::game_ui::tokens::{
    clear, color, control, layer, menu as size, radius, text as type_size,
};
use crate::native::game_ui::{
    Align, Fit, Flow, Justify, Look, Range, TextY, Weight, avatar, button, chip, dropdown, enter,
    flow, frost, glass, icon, inset, keycap, limit, line, looks, mark, options, options_height,
    pane, paragraph, pressable, rule, scroller, segments, shadow, sheet, slider, switch, text,
    watched,
};

pub const PLAYERS: &str = "Players";
pub const BINDINGS: &str = "Bindings";

const MOST_SEGMENTS: usize = 3;

pub struct Tab {
    pub id: &'static str,
    icon: &'static str,
}

fn icon_of(section: &str) -> &'static str {
    match section {
        "Graphics" => "graphics",
        "Audio" => "audio",
        "Controls" => "class/game-controller",
        "Interface" => "layout",
        "Accessibility" => "class/person-arms-spread",
        "VR" => "class/virtual-reality",
        _ => "gear",
    }
}

pub fn settings_tabs(headset: bool) -> Vec<Tab> {
    let mut tabs = Vec::new();
    for section in preferences::sections(headset) {
        tabs.push(Tab {
            id: section.id,
            icon: icon_of(section.id),
        });
        if section.id == "Controls" {
            tabs.push(Tab {
                id: BINDINGS,
                icon: "keyboard",
            });
        }
    }
    tabs
}

fn find_tab(id: &str, headset: bool) -> &'static str {
    settings_tabs(headset)
        .into_iter()
        .find(|tab| tab.id == id)
        .map_or(PLAYERS, |tab| tab.id)
}

#[derive(Clone, Debug, PartialEq)]
pub struct Person {
    pub id: i64,
    pub name: String,
    pub detail: Option<String>,
    pub mine: bool,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Binding {
    pub name: String,
    pub shows: String,
    pub default: String,
    pub changed: bool,
    pub waiting: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
pub enum Confirm {
    LeaveGame,
    RestoreDefaults,
}

#[derive(Clone, Debug, Default, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct Point {
    pub row: String,
    pub option: Option<usize>,
}

#[derive(Clone, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct Picking {
    pub row: String,
    pub at: Vec2,
}

pub struct Model {
    pub version: String,
    pub tab: String,
    pub turned: bool,
    pub people: Vec<Person>,
    pub entries: Vec<(String, String)>,
    pub settings: serde_json::Value,
    pub bindings: Vec<Binding>,
    pub headset: bool,
    pub narrow: bool,
    pub large: bool,
    pub tall: f32,
    pub pointed: Option<Point>,
    pub picking: Option<Picking>,
    pub confirm: Option<Confirm>,
}

#[derive(Clone, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
pub enum Ask {
    Close,
    Open(String),
    Entry(String),
    Point(Point),
    Pick(Option<Picking>),
    Choose { row: String, at: usize },
    Confirm(Confirm),
    Answer(bool),
    Capture(String),
    ResetBindings,
    Recenter,
}

fn emit(event: &mut Event<'_, '_>, ask: &Ask) {
    event.emit(serde_json::to_string(ask).expect("an ask is plain JSON"));
}

fn ask(ask: Ask) -> impl Fn(&mut Event<'_, '_>) + Send + Sync + 'static {
    move |event| emit(event, &ask)
}

fn point(row: &str) -> Callback<()> {
    let point = Ask::Point(Point {
        row: row.to_owned(),
        option: None,
    });
    Callback::new(move |event: &mut Event<'_, '_>, ()| emit(event, &point))
}

fn point_option(row: &str) -> Callback<usize> {
    let row = row.to_owned();
    Callback::new(move |event: &mut Event<'_, '_>, option| {
        let row = row.clone();
        let option = Some(option);
        emit(event, &Ask::Point(Point { row, option }));
    })
}

fn choose(row: &str) -> Callback<usize> {
    let row = row.to_owned();
    Callback::new(move |event: &mut Event<'_, '_>, at| {
        let row = row.clone();
        emit(event, &Ask::Choose { row, at });
    })
}

#[derive(Clone, Copy, PartialEq)]
enum Item {
    Plain,
    Chosen,
    Danger,
}

fn rail_item(
    model: &Model,
    order: usize,
    key: &str,
    mark: &str,
    label: &str,
    item: Item,
    asks: Ask,
) -> El {
    let look = match item {
        Item::Plain => looks::GHOST,
        Item::Chosen => looks::LIT,
        Item::Danger => looks::GHOST_DANGER,
    };
    let chosen = item == Item::Chosen;
    pressable(key, look, |plate| {
        plate
            .name(key)
            .accessible_name(label)
            .accessible_selected(chosen)
            .corner_radius(radius::CONTROL)
            .layout_order(order as i32)
            .size(UDim2::new(1.0, 0, 0.0, item_height(model)))
            .on_activated(ask(asks))
            .child(flow(
                Flow::Row,
                12,
                Align::Center,
                if model.narrow {
                    Justify::Center
                } else {
                    Justify::Start
                },
            ))
            .child(inset(if model.narrow { 0 } else { 12 }, 0))
            .child(
                icon(
                    mark,
                    control::ICON,
                    if chosen { color::ACCENT_TEXT } else { look.ink },
                )
                .key("icon")
                .name("Icon"),
            )
            .children((!model.narrow).then(|| {
                line(label, type_size::LABEL, Weight::Medium)
                    .key("label")
                    .name("Label")
                    .grow(1.0)
                    .size(UDim2::new(0.0, 0, 1.0, 0))
                    .text_color(look.ink)
            }))
    })
}

fn item_height(model: &Model) -> i32 {
    if model.large {
        size::ITEM_LARGE
    } else {
        size::ITEM
    }
}

fn heading(order: usize, label: &str) -> El {
    text(label, type_size::CAPTION, Weight::Medium)
        .key(format!("heading-{label}"))
        .name("Heading")
        .layout_order(order as i32)
        .size(UDim2::new(1.0, 0, 0.0, size::HEADING))
        .text_color(color::FAINT)
        .text_y_alignment(TextY::Bottom)
        .child(inset(size::ROW_PAD, 6))
}

fn rail_heading(model: &Model, order: usize, label: &str) -> El {
    if !model.narrow {
        return heading(order, label);
    }
    pane()
        .key(format!("heading-{label}"))
        .name("Heading")
        .layout_order(order as i32)
        .size(UDim2::new(1.0, 0, 0.0, 12))
        .child(
            rule()
                .key("rule")
                .name("Rule")
                .position(UDim2::from_offset(0, 5)),
        )
}

fn divider(key: &'static str) -> El {
    rule()
        .key(key)
        .name("Divider")
        .size(UDim2::new(0.0, 1, 1.0, -size::HEADER))
}

fn header(model: &Model) -> El {
    let people = match model.people.len() {
        1 => "1 player".to_owned(),
        count => format!("{count} players"),
    };
    let left = if model.narrow {
        [
            (size::RAIL_NARROW - size::MARK) / 2,
            size::RAIL_NARROW + 1 + 2 * size::ROW_PAD,
        ]
    } else {
        [
            size::PAD + size::ROW_PAD,
            size::PAD + size::ROW_PAD + control::ICON + 12,
        ]
    };
    let resume = pressable("resume", looks::PRIMARY, |plate| {
        plate
            .name("MenuResume")
            .accessible_name("Resume")
            .automatic_size(Fit::X)
            .corner_radius(radius::CONTROL)
            .layout_order(2)
            .size(UDim2::from_offset(0, control::ROW))
            .on_activated(ask(Ask::Close))
            .child(flow(Flow::Row, 8, Align::Center, Justify::Center))
            .child(inset(12, 0))
            .child(
                text("Resume", type_size::LABEL, Weight::Medium)
                    .key("label")
                    .name("Label")
                    .automatic_size(Fit::X)
                    .layout_order(1)
                    .size(UDim2::new(0.0, 0, 1.0, 0)),
            )
            .children((!model.large).then(|| {
                keycap("Esc")
                    .key("cap")
                    .background_transparency(clear::CONTROL_PRESSED)
                    .layout_order(2)
                    .text_color(color::TEXT)
            }))
    });
    pane()
        .key("header")
        .name("MenuHeader")
        .size(UDim2::new(1.0, 0, 0.0, size::HEADER))
        .children([
            mark(size::MARK)
                .key("mark")
                .position(UDim2::from_offset(left[0], (size::HEADER - size::MARK) / 2)),
            line("Menu", type_size::TITLE, Weight::SemiBold)
                .key("title")
                .name("MenuTitle")
                .position(UDim2::from_offset(left[1], 0))
                .size(UDim2::new(1.0, -left[1] - 220, 1.0, 0)),
            pane()
                .key("end")
                .name("MenuHeaderEnd")
                .anchor_point(Vec2::new(1.0, 0.0))
                .position(UDim2::new(1.0, -size::ROW_PAD, 0.0, 0))
                .size(UDim2::new(0.0, 200, 1.0, 0))
                .child(flow(Flow::Row, 14, Align::Center, Justify::End))
                .child(
                    text(people, type_size::CAPTION, Weight::Regular)
                        .key("population")
                        .name("MenuPopulation")
                        .automatic_size(Fit::X)
                        .layout_order(1)
                        .size(UDim2::new(0.0, 0, 1.0, 0))
                        .text_color(color::MUTED),
                )
                .child(resume),
            rule()
                .key("rule")
                .name("Rule")
                .anchor_point(Vec2::new(0.0, 1.0))
                .position(UDim2::from_scale(0.0, 1.0)),
        ])
}

fn rail(model: &Model) -> El {
    let tab = |order: usize, id: &str, mark: &str| {
        let item = if model.tab == id {
            Item::Chosen
        } else {
            Item::Plain
        };
        rail_item(
            model,
            order,
            &format!("Tab_{id}"),
            mark,
            id,
            item,
            Ask::Open(id.to_owned()),
        )
    };
    let mut items = vec![tab(1, PLAYERS, "people")];
    if !model.entries.is_empty() {
        items.push(rail_heading(model, items.len() + 1, "Game"));
        let first = items.len() + 1;
        items.extend(model.entries.iter().enumerate().map(|(at, (id, label))| {
            rail_item(
                model,
                first + at,
                &format!("MenuEntry_{id}"),
                "sparkle",
                label,
                Item::Plain,
                Ask::Entry(id.clone()),
            )
        }));
    }
    items.push(rail_heading(model, items.len() + 1, "Settings"));
    let first = items.len() + 1;
    items.extend(
        settings_tabs(model.headset)
            .iter()
            .enumerate()
            .map(|(at, section)| tab(first + at, section.id, section.icon)),
    );
    let foot =
        item_height(model) * if model.headset { 2 } else { 1 } + if model.narrow { 0 } else { 24 };
    pane()
        .key("rail")
        .name("MenuRail")
        .position(UDim2::from_offset(0, size::HEADER))
        .size(UDim2::new(0.0, rail_width(model), 1.0, -size::HEADER))
        .child(scroller(
            "tabs",
            "MenuTabs",
            size::ROW_GAP,
            size::PAD,
            items,
            |view| {
                view.position(UDim2::from_offset(size::PAD, size::PAD))
                    .size(UDim2::new(1.0, -size::PAD, 1.0, -(3 * size::PAD + foot)))
            },
        ))
        .child(
            pane()
                .key("foot")
                .name("MenuFoot")
                .anchor_point(Vec2::new(0.0, 1.0))
                .position(UDim2::new(0.0, size::PAD, 1.0, -size::PAD))
                .size(UDim2::new(1.0, -2 * size::PAD, 0.0, foot))
                .child(flow(Flow::Column, 0, Align::Stretch, Justify::Start))
                .children(model.headset.then(|| {
                    rail_item(
                        model,
                        1,
                        "MenuRecenter",
                        "class/virtual-reality",
                        "Recenter",
                        Item::Plain,
                        Ask::Recenter,
                    )
                }))
                .child(rail_item(
                    model,
                    2,
                    "MenuLeave",
                    "leave",
                    "Leave game",
                    Item::Danger,
                    Ask::Confirm(Confirm::LeaveGame),
                ))
                .children((!model.narrow).then(|| {
                    line(&*model.version, type_size::MICRO, Weight::Regular)
                        .key("version")
                        .name("MenuVersion")
                        .layout_order(3)
                        .size(UDim2::new(1.0, 0, 0.0, 24))
                        .text_color(color::FAINT)
                        .text_y_alignment(TextY::Bottom)
                        .child(inset(size::ROW_PAD, 2))
                })),
        )
}

fn rail_width(model: &Model) -> i32 {
    if model.narrow {
        size::RAIL_NARROW
    } else {
        size::RAIL
    }
}

fn explains(model: &Model, tab: &str) -> bool {
    !model.narrow && tab != PLAYERS
}

fn is_pointed(model: &Model, at: usize, row: &str) -> bool {
    model
        .pointed
        .as_ref()
        .map_or(at == 0, |point| point.row == row)
}

fn row_fill(row: El, pointed: bool) -> El {
    row.background(color::LIGHT)
        .background_transparency(if pointed { clear::FILL } else { 1.0 })
        .border_size(0)
        .corner_radius(radius::CONTROL)
}

fn person_row(at: usize, person: &Person) -> El {
    pane()
        .key(person.id)
        .name(format!("Person_{}", person.id))
        .accessible_name(&*person.name)
        .focusable(true)
        .corner_radius(radius::CONTROL)
        .layout_order(at as i32 + 1)
        .size(UDim2::new(1.0, 0, 0.0, size::PERSON))
        .child(flow(Flow::Row, 12, Align::Center, Justify::Start))
        .child(inset(size::ROW_PAD, 0))
        .child(avatar(&person.name, size::AVATAR).key("avatar"))
        .child(
            pane()
                .key("lines")
                .name("Lines")
                .grow(1.0)
                .size(UDim2::new(0.0, 0, 1.0, 0))
                .child(flow(Flow::Column, 0, Align::Stretch, Justify::Center))
                .child(
                    line(&*person.name, type_size::LABEL, Weight::Medium)
                        .key("name")
                        .name("Name")
                        .size(UDim2::new(1.0, 0, 0.0, 19)),
                )
                .children(person.detail.as_deref().map(|detail| {
                    line(detail, type_size::CAPTION, Weight::Regular)
                        .key("detail")
                        .name("Detail")
                        .size(UDim2::new(1.0, 0, 0.0, 17))
                        .text_color(color::MUTED)
                })),
        )
        .children(
            person
                .mine
                .then(|| chip("You", color::ACCENT_TEXT).key("you").name("You")),
        )
}

fn row_button(name: &str, label: &str, look: Look, row: &str, asks: Ask) -> El {
    button("control", look, label, None, |plate| {
        watched(plate, &point(row))
            .name(name)
            .size(UDim2::from_offset(size::ACTION, control::ROW))
            .on_activated(ask(asks))
    })
}

fn setting_control(row: &'static Row, settings: &serde_json::Value) -> El {
    let id = row.id();
    match row.kind {
        Kind::Action(_) => row_button("Do", row.title, looks::QUIET, id, Ask::Recenter),
        Kind::Setting(Control::Switch) => switch(
            row.title,
            preferences::value(settings, row.key).as_bool() == Some(true),
            Callback::new(move |event: &mut Event<'_, '_>, on: bool| {
                event.scene().request_core_setting(row.set_switch(on));
            }),
            point(id),
        ),
        Kind::Setting(Control::Slider { min, max, step, .. }) => {
            let range = Range { min, max, step };
            slider(
                row.title,
                preferences::value(settings, row.key)
                    .as_f64()
                    .unwrap_or(min),
                range,
                row.shows(settings),
                Callback::new(move |event: &mut Event<'_, '_>, value: f64| {
                    event.scene().request_core_setting(row.set_number(value));
                }),
                point(id),
            )
        }
        Kind::Setting(_) => {
            let choices = row.choices();
            let at = row.chosen(settings);
            if choices.len() <= MOST_SEGMENTS {
                return segments(
                    row.title,
                    &labels(&choices),
                    at,
                    choose(id),
                    point_option(id),
                );
            }
            let open = Callback::new(move |event: &mut Event<'_, '_>, at: Vec2| {
                let row = id.to_owned();
                emit(event, &Ask::Pick(Some(Picking { row, at })));
            });
            dropdown(row.title, choices[at].label, open, point(id))
        }
    }
}

fn labels(choices: &[preferences::Choice]) -> Vec<(String, &'static str)> {
    choices
        .iter()
        .map(|choice| (choice.id.clone(), choice.label))
        .collect()
}

struct RowText<'a> {
    order: usize,
    key: &'a str,
    name: String,
    title: &'a str,
    ink: Color,
    hint: &'a str,
    pointed: bool,
}

fn setting_row(model: &Model, row: &RowText<'_>, control: El) -> El {
    let title = line(row.title, type_size::LABEL, Weight::Medium)
        .key("title")
        .name("Title")
        .text_color(row.ink);
    let entered = point(row.key);
    let plate = row_fill(frame(), row.pointed)
        .key(row.key)
        .name(&*row.name)
        .layout_order(row.order as i32)
        .on_pointer_entered(move |event| entered.call(event, ()))
        .child(flow(Flow::Row, 16, Align::Center, Justify::Start));
    if !model.narrow || row.hint.is_empty() {
        let height = if model.large {
            size::ROW_LARGE
        } else {
            size::ROW
        };
        return plate
            .size(UDim2::new(1.0, 0, 0.0, height))
            .child(inset(size::ROW_PAD, 0))
            .child(title.grow(1.0).size(UDim2::new(0.0, 0, 1.0, 0)))
            .child(control);
    }
    plate
        .automatic_size(Fit::Y)
        .size(UDim2::new(1.0, 0, 0.0, 0))
        .child(inset(size::ROW_PAD, 8))
        .child(
            pane()
                .key("lines")
                .name("Lines")
                .automatic_size(Fit::Y)
                .grow(1.0)
                .size(UDim2::from_offset(0, 0))
                .child(flow(Flow::Column, 1, Align::Stretch, Justify::Start))
                .child(title.size(UDim2::new(1.0, 0, 0.0, 20)))
                .child(
                    paragraph(row.hint, type_size::CAPTION)
                        .key("hint")
                        .name("Hint"),
                ),
        )
        .child(control)
}

fn binding_title(name: &str) -> &str {
    name.strip_prefix("UI:").unwrap_or(name)
}

fn binding_row(model: &Model, at: usize, binding: &Binding) -> El {
    let (label, look) = if binding.waiting {
        ("Press a key…", looks::PRIMARY)
    } else {
        (&*binding.shows, looks::QUIET)
    };
    setting_row(
        model,
        &RowText {
            order: at + 1,
            key: &binding.name,
            name: format!("Binding_{}", binding.name),
            title: binding_title(&binding.name),
            ink: if binding.changed {
                color::ACCENT_TEXT
            } else {
                color::TEXT
            },
            hint: "",
            pointed: is_pointed(model, at, &binding.name),
        },
        row_button(
            &format!("BindingKey_{}", binding.name),
            label,
            look,
            &binding.name,
            Ask::Capture(binding.name.clone()),
        ),
    )
}

fn settings_of<'a>(model: &'a Model, id: &str) -> impl Iterator<Item = &'static Row> + 'a {
    preferences::section(id)
        .into_iter()
        .flat_map(|section| &section.rows)
        .filter(|row| row.applies(&model.settings))
}

fn setting_rows(model: &Model, id: &str) -> Vec<El> {
    let mut rows = Vec::new();
    let mut group = "";
    for (at, row) in settings_of(model, id).enumerate() {
        if row.group != group {
            group = row.group;
            rows.push(heading(rows.len() + 1, group));
        }
        rows.push(setting_row(
            model,
            &RowText {
                order: rows.len() + 1,
                key: row.id(),
                name: format!("Setting_{}", row.id()),
                title: row.title,
                ink: color::TEXT,
                hint: row.hint,
                pointed: is_pointed(model, at, row.id()),
            },
            setting_control(row, &model.settings),
        ));
    }
    rows
}

fn rows(model: &Model, tab: &str) -> Vec<El> {
    let mut rows: Vec<El> = match tab {
        PLAYERS => model
            .people
            .iter()
            .enumerate()
            .map(|(at, person)| person_row(at, person))
            .collect(),
        BINDINGS => model
            .bindings
            .iter()
            .enumerate()
            .map(|(at, binding)| binding_row(model, at, binding))
            .collect(),
        id => setting_rows(model, id),
    };
    if !rows.is_empty() {
        let end = pane()
            .key("end")
            .name("End")
            .layout_order(rows.len() as i32 + 1)
            .size(UDim2::new(1.0, 0, 0.0, size::ROW_PAD - size::ROW_GAP));
        rows.push(end);
        return rows;
    }
    vec![
        paragraph(
            "This game has no bindings to change on this device.",
            type_size::LABEL,
        )
        .key("empty")
        .name("PageEmpty")
        .child(inset(size::ROW_PAD, 0)),
    ]
}

struct Page {
    arriving: bool,
    rows: Vec<El>,
}

fn page_view(cx: &mut Cx, page: &Page) -> El {
    let seen = enter(cx, page.arriving);
    pane()
        .name("MenuPage")
        .opacity(seen)
        .position(UDim2::from_offset(
            size::ROW_PAD + ((1.0 - seen) * size::SLIDE as f32).round() as i32,
            size::PAGE_HEADER,
        ))
        .size(UDim2::new(
            1.0,
            -2 * size::ROW_PAD + size::GUTTER,
            1.0,
            -size::PAGE_HEADER,
        ))
        .child(scroller(
            "rows",
            "MenuRows",
            size::ROW_GAP,
            size::GUTTER,
            page.rows.clone(),
            |view| view.size(UDim2::from_scale(1.0, 1.0)),
        ))
}

fn side(model: &Model, tab: &'static str) -> El {
    let reset = |name: &'static str, label: &str, width: i32, asks: Ask| {
        button("reset", looks::GHOST, label, Some("reset"), |plate| {
            plate
                .name(name)
                .anchor_point(Vec2::new(1.0, 0.0))
                .position(UDim2::new(1.0, -size::ROW_PAD, 0.0, 16))
                .size(UDim2::from_offset(width, control::ROW))
                .on_activated(ask(asks))
        })
    };
    let reset = match tab {
        PLAYERS => None,
        BINDINGS => Some(reset("BindingsReset", "Reset all", 112, Ask::ResetBindings)),
        _ => Some(reset(
            "RestoreDefaults",
            "Restore defaults",
            158,
            Ask::Confirm(Confirm::RestoreDefaults),
        )),
    };
    let left = rail_width(model) + 1;
    let right = if explains(model, tab) {
        size::DETAILS + 1
    } else {
        0
    };
    pane()
        .key("side")
        .name("MenuSide")
        .position(UDim2::from_offset(left, size::HEADER))
        .size(UDim2::new(1.0, -left - right, 1.0, -size::HEADER))
        .child(
            line(tab, type_size::HEADING, Weight::SemiBold)
                .key("title")
                .name("PageTitle")
                .position(UDim2::from_offset(2 * size::ROW_PAD, 18))
                .size(UDim2::new(1.0, -2 * size::ROW_PAD - 180, 0.0, 28)),
        )
        .children(reset)
        .child(
            component(
                page_view,
                Page {
                    arriving: model.turned,
                    rows: rows(model, tab),
                },
            )
            .key(format!("page:{tab}")),
        )
}

struct Details {
    order: i32,
    lines: Vec<El>,
}

impl Details {
    fn add(&mut self, key: &str, name: &str, el: El) {
        self.order += 1;
        self.lines
            .push(el.key(key).name(name).layout_order(self.order));
    }

    fn title(&mut self, title: &str) {
        let title = paragraph(title, type_size::TITLE)
            .font_weight(Weight::SemiBold)
            .text_color(color::TEXT);
        self.add("title", "DetailsTitle", title);
    }

    fn body(&mut self, body: &str) {
        self.add("body", "DetailsBody", paragraph(body, type_size::CAPTION));
    }

    fn fact(&mut self, name: &str, value: &str) {
        let fact = pane()
            .size(UDim2::new(1.0, 0, 0.0, 20))
            .child(flow(Flow::Row, 12, Align::Center, Justify::Start))
            .child(
                line(name, type_size::CAPTION, Weight::Regular)
                    .key("name")
                    .name("FactName")
                    .grow(1.0)
                    .layout_order(1)
                    .size(UDim2::new(0.0, 0, 1.0, 0))
                    .text_color(color::FAINT),
            )
            .child(
                text(value, type_size::CAPTION, Weight::Medium)
                    .key("value")
                    .name("FactValue")
                    .automatic_size(Fit::X)
                    .layout_order(2)
                    .size(UDim2::new(0.0, 0, 1.0, 0)),
            );
        self.add(&format!("fact-{name}"), "Fact", fact);
    }

    fn rule(&mut self, key: &str) {
        let space = pane().size(UDim2::new(1.0, 0, 0.0, 17)).child(
            rule()
                .key("rule")
                .name("Rule")
                .position(UDim2::from_offset(0, 8)),
        );
        self.add(key, "Break", space);
    }

    fn setting(&mut self, model: &Model, row: &Row) {
        self.title(row.title);
        self.body(row.hint);
        if matches!(row.kind, Kind::Action(_)) {
            return;
        }
        self.rule("break");
        let choices = row.choices();
        let option = model.pointed.as_ref().and_then(|point| point.option);
        let shown = option.unwrap_or_else(|| row.chosen(&model.settings));
        if let Some(choice) = choices.get(shown).filter(|choice| !choice.hint.is_empty()) {
            let label = line(choice.label, type_size::LABEL, Weight::Medium)
                .size(UDim2::new(1.0, 0, 0.0, 18))
                .text_color(color::ACCENT_TEXT);
            self.add("choice", "DetailsChoice", label);
            self.add(
                "meaning",
                "DetailsMeaning",
                paragraph(choice.hint, type_size::CAPTION),
            );
            self.rule("break-default");
        }
        self.fact("Default", &row.shows(&serde_json::Value::Null));
    }

    fn binding(&mut self, binding: &Binding) {
        self.title(binding_title(&binding.name));
        self.body("Select the binding, then press a new key. Press Escape to cancel.");
        self.rule("break");
        self.fact("Default", &binding.default);
    }
}

fn details(model: &Model, tab: &str) -> El {
    let mut details = Details {
        order: 0,
        lines: Vec::new(),
    };
    match tab {
        BINDINGS => {
            let mut bindings = model.bindings.iter().enumerate();
            if let Some((_, binding)) =
                bindings.find(|(at, binding)| is_pointed(model, *at, &binding.name))
            {
                details.binding(binding);
            }
        }
        id => {
            if let Some((_, row)) = settings_of(model, id)
                .enumerate()
                .find(|(at, row)| is_pointed(model, *at, row.id()))
            {
                details.setting(model, row);
            }
        }
    }
    pane()
        .key("details")
        .name("MenuDetails")
        .anchor_point(Vec2::new(1.0, 0.0))
        .position(UDim2::new(1.0, 0, 0.0, size::HEADER))
        .size(UDim2::new(0.0, size::DETAILS, 1.0, -size::HEADER))
        .child(flow(
            Flow::Column,
            size::DETAILS_GAP,
            Align::Start,
            Justify::Start,
        ))
        .child(inset(size::DETAILS_PAD, 22))
        .children(details.lines)
}

fn picker(model: &Model, picking: &Picking) -> Option<El> {
    let row = preferences::find(&picking.row)?;
    let choices = row.choices();
    let height = options_height(choices.len());
    let (x, y) = (picking.at.x.round() as i32, picking.at.y.round() as i32);
    let under = y + control::ROW + control::LIST_INSET;
    let y = if (under + height) as f32 <= model.tall - size::PAD as f32 {
        under
    } else {
        (y - control::LIST_INSET - height).max(size::PAD)
    };
    Some(
        text_button("")
            .key("picker")
            .name("MenuPicker")
            .auto_button_color(false)
            .background_transparency(1.0)
            .border_size(0)
            .focusable(false)
            .size(UDim2::from_scale(1.0, 1.0))
            .z_index(2)
            .on_activated(ask(Ask::Pick(None)))
            .child(
                options(
                    row.title,
                    &labels(&choices),
                    row.chosen(&model.settings),
                    choose(row.id()),
                    point_option(row.id()),
                )
                .key("options")
                .position(UDim2::from_offset(x, y)),
            ),
    )
}

fn confirmation(confirm: Confirm) -> El {
    let (title, body, yes, look) = match confirm {
        Confirm::LeaveGame => (
            "Leave the game?",
            "Your current session will end.",
            "Leave",
            looks::DANGER,
        ),
        Confirm::RestoreDefaults => (
            "Restore default settings?",
            "Resets all settings in this menu to their defaults. Key bindings are kept.",
            "Restore",
            looks::PRIMARY,
        ),
    };
    let answer = |key: &'static str, name: &'static str, label: &str, look: Look, yes: bool| {
        button(key, look, label, None, |plate| {
            plate
                .name(name)
                .size(UDim2::from_offset(104, control::HEIGHT))
                .on_activated(ask(Ask::Answer(yes)))
        })
    };
    scrim("MenuConfirm", Ask::Answer(false))
        .key("confirm")
        .z_index(2)
        .child(sheet(
            "ConfirmSheet",
            title,
            body,
            size::CONFIRM,
            vec![
                answer("cancel", "ConfirmCancel", "Cancel", looks::QUIET, false),
                answer("yes", "ConfirmAction", yes, look, true),
            ],
        ))
}

fn scrim(name: &'static str, asks: Ask) -> El {
    text_button("")
        .name(name)
        .auto_button_color(false)
        .background(color::SCRIM)
        .background_transparency(clear::SCRIM)
        .border_size(0)
        .focusable(false)
        .size(UDim2::from_scale(1.0, 1.0))
        .on_activated(ask(asks))
}

pub fn menu_view(model: &Model, seen: f32) -> El {
    let rise = ((1.0 - seen) * size::RISE as f32).round() as i32;
    let ground = scrim("GameMenu", Ask::Close);
    let ground = if model.headset {
        ground.background_transparency(1.0)
    } else {
        ground.child(frost())
    };
    let tab = find_tab(&model.tab, model.headset);
    let panel = glass(clear::PANEL, radius::PANEL)
        .key("panel")
        .name("MenuPanel")
        .accessible_name("Game menu")
        .active(true)
        .anchor_point(Vec2::splat(0.5))
        .clips_descendants(true)
        .focus_scope(FocusScope::Trap)
        .position(UDim2::new(0.5, 0, 0.5, rise))
        .size(UDim2::new(1.0, -2 * size::MARGIN, 1.0, -2 * size::MARGIN))
        .children([
            shadow(),
            limit(
                Vec2::ZERO,
                Vec2::new(size::WIDTH as f32, size::HEIGHT as f32),
            ),
            header(model),
            rail(model),
            divider("rail-edge").position(UDim2::from_offset(rail_width(model), size::HEADER)),
            side(model, tab),
        ]);
    let panel = if !explains(model, tab) {
        panel
    } else {
        panel
            .child(divider("details-edge").position(UDim2::new(
                1.0,
                -size::DETAILS - 1,
                0.0,
                size::HEADER,
            )))
            .child(details(model, tab))
    };
    ground
        .key("GameMenu")
        .z_index(layer::MENU)
        .opacity(seen)
        .child(panel)
        .children(
            model
                .picking
                .as_ref()
                .and_then(|picking| picker(model, picking)),
        )
        .children(model.confirm.map(confirmation))
}
