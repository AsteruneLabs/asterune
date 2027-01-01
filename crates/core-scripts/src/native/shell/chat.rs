use std::collections::BTreeMap;

use asterune_game_core::astrux::{
    Cx, El, Root, TextXAlignment, UDim2, Vec2, billboard_gui, component, fragment, memo, text_box,
};
use asterune_game_core::native::{
    App, CoreScript, GuiEvents, Res, ResMut, Result, Role, Stage, Time, WorldEdit,
};
use asterune_game_core::reflection::Variant;
use asterune_game_core::world_api::{
    BindableEvent, BubbleColor, BuiltInUI, Folder, Handle, Instance, Object, RemoteValue,
    TextLabel, Vec3, WorldRead,
};

use super::hides_desktop_hud;
use super::ui::{self, SLASH};
use crate::native::game_ui::tokens::{
    self, bubble as bubble_size, chat as size, clear, color, hud, layer, motion, radius,
    text as type_size,
};
use crate::native::game_ui::{
    Align, Fit, Flow, Glide, Justify, Log, Pace, Weight, escape, flow, frost, glass, hex, inset,
    keycap, limit, pane, paragraph, tail, text,
};
use crate::native::preferences;

pub const CHAT: CoreScript = CoreScript {
    id: "shell/Chat",
    package: None,
    parent: None,
    roles: &[Role::Client],
    install,
    source: include_str!("chat.rs"),
};

pub const CHAT_WINDOW: CoreScript = CoreScript {
    id: "shell/ChatWindow",
    package: Some(crate::native::hud::PACKAGE),
    parent: None,
    roles: &[Role::Client],
    install: install_window,
    source: include_str!("chat.rs"),
};

#[derive(Debug, Default, serde::Serialize, serde::Deserialize)]
struct Chat {
    root: Root,
    cursor: u64,
    relayed: u64,
    noticed: u64,
    keys: u64,
    toggles: u64,
    lines: Vec<Line>,
    said: u64,
    open: Option<bool>,
    asked: u32,
    within: bool,
    typing: bool,
    idle: f32,
    asleep: bool,
    seen: Glide,
    slide: Glide,
    lift: Glide,
}

#[derive(Clone, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
struct Line {
    id: u64,
    text: String,
    speaker: Option<String>,
}

pub fn install(app: &mut App) -> Result {
    app.insert_snapshot_resource("core.ShellChatBubbles", Bubbles::default());
    app.add_system("core.ShellChatBubbles", Stage::Render, bubbles)?;
    Ok(())
}

pub fn install_window(app: &mut App) -> Result {
    app.insert_snapshot_resource("core.ShellChat", Chat::default());
    app.add_system("core.ShellChat", Stage::Input, chat)?;
    Ok(())
}

pub const RELAY_FOLDER: &str = "Chat";
pub const RELAY_SUBMITTED: &str = "Submitted";
pub const RELAY_CHATTED: &str = "Chatted";
pub const RELAY_SYSTEM: &str = "System";

#[derive(Clone, Copy, Debug)]
pub struct ChatRelay {
    pub folder: Handle<Folder>,
    pub submitted: Handle<BindableEvent>,
    pub chatted: Handle<BindableEvent>,
    pub system: Option<Handle<BindableEvent>>,
}

pub fn chat_relay(read: &WorldRead) -> Option<ChatRelay> {
    let shared = read.shared().ok()?;
    let folder = read
        .find_first_child::<Folder>(shared, RELAY_FOLDER)
        .ok()
        .flatten()?;
    let event = |name| {
        read.find_first_child::<BindableEvent>(folder, name)
            .ok()
            .flatten()
    };
    Some(ChatRelay {
        folder,
        submitted: event(RELAY_SUBMITTED)?,
        chatted: event(RELAY_CHATTED)?,
        system: event(RELAY_SYSTEM),
    })
}

fn bounded(message: &str) -> String {
    message
        .trim()
        .chars()
        .take(size::LONGEST as usize)
        .collect()
}

pub fn window_shows(read: &WorldRead) -> bool {
    read.uses_package(crate::native::hud::PACKAGE)
        && (read.world().local_chat_enabled() || chat_relay(read).is_some())
        && read.built_in_enabled(BuiltInUI::Chat)
}

#[derive(Debug, Default, serde::Serialize, serde::Deserialize)]
struct Bubbles {
    root: Root,
    chat_cursor: u64,
    bubble_cursor: u64,
    next: u64,
    live: Vec<LiveBubble>,
    custom: BTreeMap<u64, Handle<Instance>>,
}

#[derive(Debug, serde::Serialize, serde::Deserialize)]
struct LiveBubble {
    id: u64,
    anchor: Handle<Object>,
    lift: f32,
    message: String,
    color: Option<String>,
    age: f32,
    seen: Glide,
}

fn bubbles(mut scene: WorldEdit, mut state: ResMut<Bubbles>, time: Res<Time>) -> Result {
    let state = &mut *state;
    let hidden = !scene.built_in_enabled(BuiltInUI::Chat) || hides_desktop_hud(scene.vr());
    let mut said: Vec<(Option<(Handle<Object>, f32)>, String, Option<String>)> = Vec::new();
    {
        let read = scene.read();
        let (lines, cursor) = read.chat_since(state.chat_cursor);
        state.chat_cursor = cursor;
        for line in lines {
            let anchor = read
                .player(line.player_id)
                .ok()
                .and_then(|player| player.controlled())
                .and_then(|body| read.bubble_anchor(body));
            said.push((anchor, line.message, None));
        }
        let (bubbles, cursor) = read.bubbles_since(state.bubble_cursor);
        state.bubble_cursor = cursor;
        for bubble in bubbles {
            let color = match bubble.color {
                BubbleColor::Blue => "Blue",
                BubbleColor::Green => "Green",
                BubbleColor::Red => "Red",
                BubbleColor::White => "White",
            };
            said.push((
                read.bubble_anchor(bubble.origin),
                bubble.message,
                Some(color.to_owned()),
            ));
        }
    }
    for (anchor, message, color) in said {
        let Some((anchor, lift)) = anchor else {
            continue;
        };
        state.next += 1;
        state.live.push(LiveBubble {
            id: state.next,
            anchor,
            lift,
            message: bounded(&message),
            color,
            age: 0.0,
            seen: Glide::at(0.0),
        });
    }
    let pace = Pace::new(&scene.read(), time.dt());
    for bubble in &mut state.live {
        bubble.age += pace.dt;
        if bubble.age < bubble_size::LIFE - bubble_size::FADE {
            bubble.seen.toward(1.0, motion::ENTER, pace);
        } else {
            bubble.seen.toward(0.0, bubble_size::FADE, pace);
        }
    }
    {
        let read = scene.read();
        state
            .live
            .retain(|bubble| bubble.age < bubble_size::LIFE && read.object(bubble.anchor).is_ok());
    }
    let extra = state.live.len().saturating_sub(bubble_size::MOST as usize);
    state.live.drain(..extra);

    let custom_scene = scene.read().chat_bubble_scene();
    let custom = !custom_scene.is_empty();
    let Some(player_ui) = ui::player_ui(&scene) else {
        return Ok(());
    };
    let views: Vec<El> = state
        .live
        .iter()
        .map(|bubble| bubble_view(bubble, !hidden, custom))
        .collect();
    state.root.render(&mut scene, player_ui, fragment(views))?;
    fill_custom_bubbles(&mut scene, state, &custom_scene)
}

fn bubble_view(bubble: &LiveBubble, shows: bool, custom: bool) -> El {
    let billboard = billboard_gui()
        .key(format!("bubble-{}", bubble.id))
        .name("ChatBubble")
        .set("Adornee", Variant::Instance(Some(bubble.anchor.id())))
        .set("AlwaysOnTop", true)
        .set("Enabled", shows)
        .set(
            "Size",
            UDim2::from_offset(bubble_size::WIDTH, bubble_size::HEIGHT),
        )
        .set("SizeOffset", Vec2::new(0.0, 0.5))
        .set(
            "ViewOffset",
            Vec3::new(0.0, bubble.lift + bubble_size::LIFT, 0.0),
        );
    if custom {
        return billboard;
    }
    let ground = match bubble.color.as_deref() {
        Some("Blue") => color::BUBBLE_BLUE,
        Some("Green") => color::BUBBLE_GREEN,
        Some("Red") => color::BUBBLE_RED,
        _ => color::BUBBLE,
    };
    billboard.child(
        text(&*bubble.message, type_size::LABEL, Weight::Medium)
            .key("Message")
            .anchor_point(Vec2::new(0.5, 1.0))
            .automatic_size(Fit::XY)
            .background(ground)
            .background_transparency(0.03)
            .corner_radius(radius::HUD)
            .opacity(bubble.seen.value())
            .position(UDim2::from_scale(0.5, 1.0))
            .size(UDim2::from_offset(0, 0))
            .text_color(color::INK)
            .text_wrapped(true)
            .text_x_alignment(TextXAlignment::Center)
            .child(inset(12, 8))
            .child(limit(
                Vec2::ZERO,
                Vec2::new(bubble_size::WIDTH as f32, bubble_size::HEIGHT as f32),
            )),
    )
}

fn fill_custom_bubbles(scene: &mut WorldEdit, state: &mut Bubbles, custom_scene: &str) -> Result {
    let live: Vec<u64> = if custom_scene.is_empty() {
        Vec::new()
    } else {
        state.live.iter().map(|bubble| bubble.id).collect()
    };
    let gone: Vec<u64> = state
        .custom
        .keys()
        .copied()
        .filter(|id| !live.contains(id))
        .collect();
    for id in gone {
        if let Some(made) = state.custom.remove(&id)
            && let Ok(mut made) = scene.instance_mut(made)
        {
            made.destroy()?;
        }
    }
    let scene_id = scene.read().world_root().scene();
    for bubble in state.live.iter().filter(|_| !custom_scene.is_empty()) {
        if state.custom.contains_key(&bubble.id) {
            continue;
        }
        let key = format!("bubble-{}", bubble.id);
        let Some(billboard) = state.root.find(&[&key]) else {
            continue;
        };
        let billboard = Handle::<Instance>::new(scene_id, billboard);
        let made = match scene.instantiate_scene(custom_scene, Some(billboard), None) {
            Ok(made) => made,
            Err(why) => {
                tracing::warn!(target: asterune_log::SCRIPT, "Chat.Bubble \"{custom_scene}\" could not be made: {why}");
                continue;
            }
        };
        state.custom.insert(bubble.id, made);
        if let Ok(size @ Variant::UDim2(_)) = scene.property(made, "Size") {
            scene.set_property(billboard, "Size", size)?;
        }
        let label = scene
            .read()
            .find_first_descendant::<TextLabel>(made, "Message")
            .ok()
            .flatten();
        if let Some(label) = label {
            scene.gui_mut(label)?.set_text(bubble.message.clone())?;
        }
        scene.instance_mut(made)?.set_attribute(
            "Color".to_owned(),
            Variant::String(bubble.color.clone().unwrap_or_else(|| "White".to_owned())),
        )?;
    }
    Ok(())
}

impl Chat {
    fn add(&mut self, text: String, speaker: Option<String>) {
        self.said += 1;
        self.lines.push(Line {
            id: self.said,
            text,
            speaker,
        });
        let extra = self.lines.len().saturating_sub(size::LINES as usize);
        self.lines.drain(..extra);
        self.stir();
    }

    fn stir(&mut self) {
        self.idle = 0.0;
        self.asleep = false;
    }

    fn write(&mut self) {
        self.open = Some(true);
        self.asked += 1;
        self.stir();
    }

    fn listen(&mut self, read: &WorldRead) {
        let (said, cursor) = read.chat_since(self.cursor);
        self.cursor = cursor;
        for message in said {
            let name = read
                .player_name(message.player_id)
                .unwrap_or_else(|| format!("Player {}", message.player_id));
            self.add(bounded(&message.message), Some(name));
        }
        let (notices, cursor) = read.notices_since(self.noticed);
        self.noticed = cursor;
        for notice in notices {
            if notice.category == "chat" {
                self.add(notice.message, None);
            }
        }
        let (fired, cursor) = read.bindable_fires_since(self.relayed);
        self.relayed = cursor;
        let Some(relay) = chat_relay(read) else {
            return;
        };
        for fired in &fired {
            if fired.is(relay.chatted) {
                let (RemoteValue::Instance(player), Some(text)) = (
                    fired.arguments.first().cloned().unwrap_or_default(),
                    fired.arguments.get(1).and_then(RemoteValue::as_str),
                ) else {
                    continue;
                };
                let speaker = read
                    .players()
                    .into_iter()
                    .find(|id| {
                        read.player_instance(*id)
                            .is_some_and(|found| found.id() == player)
                    })
                    .and_then(|id| read.player_name(id))
                    .unwrap_or_else(|| "Someone".to_owned());
                self.add(bounded(text), Some(speaker));
            } else if relay.system.is_some_and(|system| fired.is(system))
                && let Some(text) = fired.arguments.first().and_then(RemoteValue::as_str)
                && !text.trim().is_empty()
            {
                self.add(text.trim().to_owned(), None);
            }
        }
    }

    fn lifted(&self, scene: &WorldEdit) -> f32 {
        let keyboard = scene.input().keyboard_area().filter(|_| self.typing);
        let rect = |id| scene.gui_rect(Handle::<Instance>::new(scene.id(), id)).ok();
        let layer = self.root.instance().and_then(rect);
        let window = self.root.find(&["ShellChat", "Chat"]).and_then(rect);
        let Some((((keyboard, _), layer), window)) = keyboard.zip(layer).zip(window) else {
            return 0.0;
        };
        let bottom = layer.position.y + size::TOP as f32 + window.size.y;
        (bottom - (keyboard.y - 8.0)).max(0.0)
    }
}

fn chat(
    mut scene: WorldEdit,
    mut chat: ResMut<Chat>,
    events: Res<GuiEvents>,
    time: Res<Time>,
) -> Result {
    let chat = &mut *chat;
    for message in chat.root.dispatch(&mut scene, &events)? {
        match message.as_str() {
            "within" => chat.within = true,
            "without" => chat.within = false,
            "typing" => chat.typing = true,
            "typed" => chat.typing = false,
            _ => {}
        }
    }
    let enabled = window_shows(&scene.read()) && !hides_desktop_hud(scene.vr());
    let covered = ui::covered(&scene);
    let touch = scene.input().prefers_touch();
    chat.listen(&scene.read());

    let (keys, keys_cursor) = ui::pressed(&scene, chat.keys);
    chat.keys = keys_cursor;
    let (asked, toggles) = scene.ui_toggles_since(chat.toggles);
    chat.toggles = toggles;
    let open = *chat.open.get_or_insert(!touch);
    if enabled && !covered && keys.contains(&SLASH) {
        chat.write();
    } else if enabled && asked.iter().any(|name| name == BuiltInUI::Chat.name()) {
        if open && !chat.asleep {
            chat.open = Some(false);
        } else if touch {
            chat.open = Some(true);
            chat.stir();
        } else {
            chat.write();
        }
    }

    let pace = Pace::new(&scene.read(), time.dt());
    let fades = preferences::value(scene.read().client_settings(), "chatFade") == true;
    if chat.within || chat.typing || !fades {
        chat.stir();
    } else {
        chat.idle += pace.dt;
        if chat.idle >= size::IDLE && !chat.asleep {
            if touch {
                chat.open = Some(false);
            } else {
                chat.asleep = true;
            }
        }
    }

    let shown = enabled && !covered && chat.open == Some(true);
    let (seen, seconds) = match (shown, chat.asleep) {
        (true, false) => (1.0, motion::ENTER),
        (true, true) => (0.0, motion::SLEEP),
        (false, _) => (0.0, motion::EXIT),
    };
    chat.seen.toward(seen, seconds, pace);
    let (away, seconds) = if shown {
        (0.0, motion::ENTER)
    } else {
        (size::SLIDE as f32, motion::EXIT)
    };
    chat.slide.toward(away, seconds, pace);
    let lifted = chat.lifted(&scene);
    chat.lift.toward(lifted, motion::QUICK, pace);

    let Some(player_ui) = ui::player_ui(&scene) else {
        return Ok(());
    };
    let window = Window {
        lines: chat.lines.clone(),
        typing: chat.typing,
        keyboard: scene.input().devices().keyboard,
        asked: chat.asked,
    };
    let tree = ui::layer("ShellChat", layer::CHAT).child(
        glass(clear::HUD, radius::HUD)
            .key("Chat")
            .automatic_size(Fit::Y)
            .opacity(chat.seen.value())
            .position(UDim2::from_offset(
                hud::MARGIN - chat.slide.value().round() as i32,
                size::TOP - chat.lift.value().round() as i32,
            ))
            .size(UDim2::from_offset(size::WIDTH, 0))
            .visible(shown || !chat.seen.settled())
            .z_index(layer::CHAT)
            .on_pointer_entered(|event| event.emit("within"))
            .on_pointer_exited(|event| event.emit("without"))
            .child(frost())
            .child(flow(Flow::Column, size::GAP, Align::End, Justify::Start))
            .child(inset(size::PAD, size::PAD))
            .children(
                (!window.lines.is_empty())
                    .then(|| memo(log, Said(window.lines.clone())).key("log")),
            )
            .child(component(composer, window).key("composer")),
    );
    chat.root.render(&mut scene, player_ui, pace.over(tree))
}

#[derive(PartialEq)]
struct Window {
    lines: Vec<Line>,
    typing: bool,
    keyboard: bool,
    asked: u32,
}

#[derive(PartialEq)]
struct Said(Vec<Line>);

fn log(_: &mut Cx, Said(lines): &Said) -> El {
    tail(
        "log",
        "ChatLog",
        size::LINE_GAP,
        size::INDENT,
        Log {
            most: size::LOG,
            indent: size::INDENT,
        },
        lines.iter().map(line_view).collect(),
        |view| {
            view.layout_order(1)
                .on_pointer_entered(|event| event.emit("within"))
                .on_pointer_exited(|event| event.emit("without"))
        },
    )
}

fn line_view(line: &Line) -> El {
    let said = match &line.speaker {
        Some(speaker) => paragraph(
            format!(
                "<font color=\"{}\"><b>{}</b></font>  {}",
                hex(tokens::person(speaker)),
                escape(speaker),
                escape(&line.text)
            ),
            type_size::LABEL,
        )
        .name("ChatLine")
        .accessible_name(format!("{speaker}: {}", line.text))
        .rich_text(true)
        .text_color(color::TEXT),
        None => paragraph(&*line.text, type_size::LABEL).name("ChatNotice"),
    };
    said.key(format!("line-{}", line.id))
        .layout_order(line.id as i32)
        .child(inset(0, size::LINE_PAD))
}

fn composer(cx: &mut Cx, props: &Window) -> El {
    let input = cx.use_element();
    let asked = props.asked;
    cx.use_effect(asked, move |event| {
        if asked > 0
            && let Ok(mut field) = event.gui(input)
        {
            let _ = field.set_focused(true);
        }
    });
    let hint = props.keyboard && !props.typing;
    pane()
        .name("Composer")
        .background(color::LIGHT)
        .background_transparency(if props.typing {
            clear::CONTROL_HOVER
        } else {
            clear::CONTROL
        })
        .corner_radius(radius::INNER)
        .layout_order(2)
        .size(UDim2::new(1.0, 0, 0.0, size::INPUT))
        .child(
            text_box()
                .key("input")
                .name("ChatBar")
                .element_ref(input)
                .background_transparency(1.0)
                .border_size(0)
                .set("ClearTextOnFocus", false)
                .placeholder("Say something")
                .set("PlaceholderColor", color::FAINT)
                .position(UDim2::from_offset(size::INDENT, 0))
                .size(UDim2::new(1.0, -2 * size::INDENT, 1.0, 0))
                .text("")
                .text_color(color::TEXT)
                .text_size(type_size::LABEL)
                .text_x_alignment(TextXAlignment::Left)
                .on_pointer_entered(|event| event.emit("within"))
                .on_pointer_exited(|event| event.emit("without"))
                .on_focused(|event| event.emit("typing"))
                .on_submitted(|event| {
                    let message = bounded(&event.text());
                    if !message.is_empty() {
                        let scene = event.scene();
                        match chat_relay(&scene.read()) {
                            Some(relay) => {
                                let _ = scene.fire_bindable(relay.submitted, (message,));
                            }
                            None => {
                                let _ = scene.chat(&message);
                            }
                        }
                    }
                    event.target_gui()?.set_text(String::new())
                })
                .on_focus_lost(|event| {
                    event.emit("typed");
                    event.target_gui()?.set_text(String::new())
                }),
        )
        .children(hint.then(|| {
            keycap("/")
                .key("hint")
                .anchor_point(Vec2::new(1.0, 0.5))
                .position(UDim2::new(1.0, -7, 0.5, 0))
        }))
}
