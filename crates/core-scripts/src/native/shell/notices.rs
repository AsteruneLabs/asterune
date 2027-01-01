use asterune_game_core::astrux::{El, Root, UDim2, Vec2, memo};
use asterune_game_core::native::{
    App, CoreScript, GuiEvents, Res, ResMut, Result, Role, Stage, Time, WorldEdit,
};
use asterune_game_core::world_api::{BuiltInUI, Color, Handle, Instance, Notice};

use super::ui;
use crate::native::game_ui::tokens::{
    clear, color, control, hud, layer, motion, notice as size, radius, text as type_size,
};
use crate::native::game_ui::{
    Align, Fit, Flow, Glide, Justify, Pace, Weight, flow, frost, glass, icon_button, inset, line,
    looks, pane, paragraph, tile,
};

pub const NOTICES: CoreScript = CoreScript {
    id: "shell/Notices",
    package: None,
    parent: None,
    roles: &[Role::Client],
    install,
    source: include_str!("notices.rs"),
};

const NOTICE_REPEAT_WINDOW: f32 = 3.0;

#[derive(Debug, Default, serde::Serialize, serde::Deserialize)]
struct Notices {
    root: Root,
    cursor: u64,
    next_id: u64,
    shown: Vec<Toast>,
    recent: Vec<(String, f32)>,
    held: bool,
}

#[derive(Debug, serde::Serialize, serde::Deserialize)]
struct Toast {
    id: u64,
    severity: String,
    title: String,
    message: String,
    left: f32,
    leaving: bool,
    place: Option<Place>,
}

#[derive(Debug, serde::Serialize, serde::Deserialize)]
struct Place {
    at: f32,
    y: Glide,
    seen: Glide,
}

struct Tone {
    icon: &'static str,
    tint: Color,
    title: &'static str,
    life: f32,
}

fn tone(severity: &str) -> Tone {
    let (icon, tint, title, life) = match severity {
        "success" => ("check-circle", color::SUCCESS, "Done", size::SUCCESS),
        "warning" => ("warning", color::WARNING, "Warning", size::WARNING),
        "error" => ("error", color::DANGER, "Error", size::ERROR),
        _ => ("info", color::ACCENT_TEXT, "Notice", size::INFO),
    };
    Tone {
        icon,
        tint,
        title,
        life,
    }
}

pub fn notice_lifetime(severity: &str, asked: Option<f32>) -> f32 {
    asked
        .filter(|asked| *asked >= 1.0)
        .unwrap_or_else(|| tone(severity).life)
}

pub fn install(app: &mut App) -> Result {
    app.insert_snapshot_resource("core.ShellNotices", Notices::default());
    app.add_system("core.ShellNotices", Stage::Render, notices)?;
    Ok(())
}

impl Notices {
    fn hear(&mut self, message: &str) {
        match message {
            "hold" => self.held = true,
            "let go" => self.held = false,
            _ => {
                let id = message
                    .strip_prefix("dismiss:")
                    .and_then(|id| id.parse().ok());
                if let Some(toast) = self.shown.iter_mut().find(|toast| Some(toast.id) == id) {
                    toast.leaving = true;
                    self.held = false;
                }
            }
        }
    }

    fn show(&mut self, notice: Notice) {
        if self
            .recent
            .iter()
            .any(|(message, _)| *message == notice.message)
        {
            return;
        }
        self.recent.push((notice.message.clone(), 0.0));
        let left = notice_lifetime(&notice.severity, notice.duration);
        let showing = self
            .shown
            .iter_mut()
            .find(|toast| !toast.leaving && toast.message == notice.message);
        if let Some(toast) = showing {
            toast.left = left;
            return;
        }
        self.next_id += 1;
        self.shown.push(Toast {
            id: self.next_id,
            title: notice
                .title
                .filter(|title| !title.is_empty())
                .unwrap_or_else(|| tone(&notice.severity).title.to_owned()),
            severity: notice.severity,
            message: notice.message,
            left,
            leaving: false,
            place: None,
        });
        self.shown
            .iter_mut()
            .rev()
            .filter(|toast| !toast.leaving)
            .skip(size::LIMIT as usize)
            .for_each(|toast| toast.leaving = true);
    }

    fn place(&mut self, scene: &WorldEdit, top: bool, pace: Pace) {
        let mut next = 0.0;
        for toast in self.shown.iter_mut().rev() {
            if !toast.leaving {
                let key = format!("notice-{}", toast.id);
                let height = self
                    .root
                    .find(&["ShellNotices", "Notices", &key])
                    .and_then(|id| scene.gui_rect(Handle::<Instance>::new(scene.id(), id)).ok())
                    .map_or(0.0, |rect| rect.size.y);
                if height <= 0.0 {
                    continue;
                }
                let at = if top { next } else { next - height };
                next = if top {
                    at + height + size::GAP as f32
                } else {
                    at - size::GAP as f32
                };
                match &mut toast.place {
                    Some(place) => place.at = at,
                    None => {
                        toast.place = Some(Place {
                            at,
                            y: Glide::at(at),
                            seen: Glide::at(0.0),
                        });
                    }
                }
            }
            if let Some(place) = &mut toast.place {
                place.y.toward(place.at, motion::ENTER, pace);
                let (seen, seconds) = if toast.leaving {
                    (0.0, motion::EXIT)
                } else {
                    (1.0, motion::ENTER)
                };
                place.seen.toward(seen, seconds, pace);
            }
        }
    }
}

fn notices(
    mut scene: WorldEdit,
    mut state: ResMut<Notices>,
    events: Res<GuiEvents>,
    time: Res<Time>,
) -> Result {
    let state = &mut *state;
    for message in state.root.dispatch(&mut scene, &events)? {
        state.hear(&message);
    }
    let pace = Pace::new(&scene.read(), time.dt());
    let (fresh, cursor) = scene.read().notices_since(state.cursor);
    state.cursor = cursor;
    for entry in &mut state.recent {
        entry.1 += pace.dt;
    }
    state.recent.retain(|(_, age)| *age < NOTICE_REPEAT_WINDOW);
    if scene.built_in_enabled(BuiltInUI::Notifications) {
        fresh.into_iter().for_each(|notice| state.show(notice));
    } else {
        state.shown.clear();
    }
    if state.shown.is_empty() {
        state.held = false;
    }
    let covered = ui::covered(&scene);
    for toast in state.shown.iter_mut().filter(|toast| !toast.leaving) {
        if !state.held && !covered {
            toast.left -= pace.dt;
            toast.leaving = toast.left <= 0.0;
        }
    }
    let top = scene.input().prefers_touch() || scene.vr().enabled;
    state.place(&scene, top, pace);
    state.shown.retain(|toast| {
        !toast.leaving
            || toast
                .place
                .as_ref()
                .is_some_and(|place| !place.seen.settled())
    });
    let Some(player_ui) = ui::player_ui(&scene) else {
        return Ok(());
    };
    let tree = ui::layer("ShellNotices", layer::NOTICES)
        .children((!state.shown.is_empty()).then(|| stack(&state.shown, top).visible(!covered)));
    state.root.render(&mut scene, player_ui, tree)
}

fn stack(shown: &[Toast], top: bool) -> El {
    pane()
        .key("Notices")
        .anchor_point(if top {
            Vec2::new(0.5, 0.0)
        } else {
            Vec2::new(1.0, 1.0)
        })
        .position(if top {
            UDim2::new(0.5, 0, 0.0, size::TOP)
        } else {
            UDim2::new(1.0, -hud::MARGIN, 1.0, -size::BOTTOM)
        })
        .size(UDim2::from_offset(size::WIDTH, 0))
        .z_index(layer::NOTICES)
        .children(shown.iter().map(|toast| {
            let (y, seen) = toast
                .place
                .as_ref()
                .map_or((0.0, 0.0), |place| (place.y.value(), place.seen.value()));
            let card = Card {
                id: toast.id,
                severity: toast.severity.clone(),
                title: toast.title.clone(),
                message: toast.message.clone(),
                x: ((1.0 - seen) * size::SLIDE as f32).round() as i32,
                y: y.round() as i32,
                seen,
            };
            memo(|_, card| card_view(card), card).key(format!("notice-{}", toast.id))
        }))
}

#[derive(PartialEq)]
struct Card {
    id: u64,
    severity: String,
    title: String,
    message: String,
    x: i32,
    y: i32,
    seen: f32,
}

fn card_view(card: &Card) -> El {
    let tone = tone(&card.severity);
    let words = pane()
        .key("words")
        .name("NoticeWords")
        .automatic_size(Fit::Y)
        .grow(1.0)
        .layout_order(2)
        .size(UDim2::from_offset(0, 0))
        .child(flow(Flow::Column, 1, Align::Stretch, Justify::Start))
        .child(
            line(&*card.title, type_size::LABEL, Weight::Medium)
                .key("title")
                .name("NoticeTitle")
                .layout_order(1)
                .size(UDim2::new(1.0, 0, 0.0, 18)),
        )
        .child(
            paragraph(&*card.message, type_size::CAPTION)
                .key("message")
                .name("NoticeMessage")
                .layout_order(2),
        );
    let dismiss = format!("dismiss:{}", card.id);
    glass(clear::HUD, radius::HUD)
        .name("Notice")
        .automatic_size(Fit::Y)
        .opacity(card.seen)
        .position(UDim2::from_offset(card.x, card.y))
        .size(UDim2::new(1.0, 0, 0.0, 0))
        .on_pointer_entered(|event| event.emit("hold"))
        .on_pointer_exited(|event| event.emit("let go"))
        .child(frost())
        .child(flow(Flow::Row, size::PAD, Align::Start, Justify::Start))
        .child(inset(size::PAD, size::PAD))
        .child(
            tile(tone.icon, control::TILE, tone.tint)
                .key("icon")
                .name("NoticeIcon")
                .layout_order(1),
        )
        .child(words)
        .child(icon_button(
            "dismiss",
            looks::GHOST,
            "close",
            12,
            "Dismiss",
            |plate| {
                plate
                    .name("NoticeDismiss")
                    .layout_order(3)
                    .size(UDim2::from_offset(size::CLOSE, size::CLOSE))
                    .on_activated(move |event| event.emit(dismiss.clone()))
            },
        ))
}
