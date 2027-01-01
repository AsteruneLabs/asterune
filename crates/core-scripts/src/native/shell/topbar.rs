use asterune_game_core::astrux::{El, Root, UDim2, Vec2};
use asterune_game_core::native::{
    App, CoreScript, GuiEvents, Res, ResMut, Result, Role, Stage, Time, WorldEdit,
};
use asterune_game_core::world_api::BuiltInUI;

use super::hides_desktop_hud;
use super::ui;
use crate::native::game_ui::tokens::{
    clear, color, control, hud as size, layer, radius, text as type_size,
};
use crate::native::game_ui::{
    Align, Fit, Flow, Justify, Weight, flow, frost, glass, icon, inset, looks, mark, pane,
    pressable, rule, text,
};
use crate::native::hud::{self, Piece};
use crate::native::preferences;

pub const TOPBAR: CoreScript = CoreScript {
    id: "shell/Topbar",
    package: None,
    parent: None,
    roles: &[Role::Client],
    install,
    source: include_str!("topbar.rs"),
};

#[derive(Debug, Default, serde::Serialize, serde::Deserialize)]
struct Topbar {
    root: Root,
    smoothed: f32,
    left: f32,
    fps: String,
}

pub fn install(app: &mut App) -> Result {
    app.insert_snapshot_resource("core.ShellTopbar", Topbar::default());
    app.add_system("core.ShellTopbar", Stage::Input, topbar)?;
    Ok(())
}

impl Topbar {
    fn count(&mut self, dt: f32) {
        if self.smoothed == 0.0 {
            self.smoothed = 1.0 / 60.0;
        }
        if dt > 0.0 {
            self.smoothed += (dt - self.smoothed) * size::FPS_SMOOTHING;
            self.left -= dt;
            if self.left <= 0.0 {
                self.left = size::FPS_EVERY;
                self.fps = format!("{}", (1.0 / self.smoothed).round());
            }
        }
    }
}

fn topbar(
    mut scene: WorldEdit,
    mut bar: ResMut<Topbar>,
    events: Res<GuiEvents>,
    time: Res<Time>,
) -> Result {
    bar.root.dispatch(&mut scene, &events)?;
    bar.count(time.dt());
    let Some(player_ui) = ui::player_ui(&scene) else {
        return Ok(());
    };
    let shown = scene.built_in_enabled(BuiltInUI::Topbar)
        && !hides_desktop_hud(scene.vr())
        && !ui::covered(&scene);
    let read = scene.read();
    let fps = preferences::value(read.client_settings(), "showFps") == true;
    let tree = ui::layer("ShellTopbar", layer::TOPBAR).child(view(&Model {
        shown,
        menu: scene.built_in_enabled(BuiltInUI::GameMenu),
        chat: super::chat::window_shows(&read).then(|| ui::shows(&scene, &["ShellChat", "Chat"])),
        players: hud::enabled(&read, Piece::PlayerList)
            .then(|| ui::shows(&scene, &["ShellPlayerList", "PlayerList"])),
        fps: fps.then(|| bar.fps.clone()),
    }));
    bar.root.render(&mut scene, player_ui, tree)
}

struct Model {
    shown: bool,
    menu: bool,
    chat: Option<bool>,
    players: Option<bool>,
    fps: Option<String>,
}

fn view(model: &Model) -> El {
    let picture = |name: &str, open: bool| {
        icon(
            name,
            control::ICON,
            if open { color::TEXT } else { color::MUTED },
        )
    };
    let items = [
        model.menu.then(|| {
            (
                "TopbarMenu",
                "Menu",
                BuiltInUI::GameMenu.name(),
                false,
                mark(size::MARK),
            )
        }),
        model.chat.map(|open| {
            (
                "TopbarChat",
                "Chat",
                BuiltInUI::Chat.name(),
                open,
                picture("chat", open),
            )
        }),
        model.players.map(|open| {
            (
                "TopbarPlayers",
                "Players",
                Piece::PlayerList.name(),
                open,
                picture("people", open),
            )
        }),
    ];
    let any = items.iter().any(Option::is_some);
    let buttons = items.into_iter().enumerate().filter_map(|(at, item)| {
        let (name, label, piece, open, picture) = item?;
        let look = if open { looks::HELD } else { looks::GHOST };
        Some(pressable(name, look, |plate| {
            plate
                .name(name)
                .accessible_name(label)
                .accessible_selected(open)
                .corner_radius(radius::CONTROL)
                .layout_order(at as i32 + 1)
                .size(UDim2::from_offset(size::BUTTON, size::BUTTON))
                .on_activated(move |event| event.scene().toggle_ui(piece))
                .child(
                    picture
                        .key("icon")
                        .anchor_point(Vec2::splat(0.5))
                        .position(UDim2::from_scale(0.5, 0.5)),
                )
        }))
    });
    glass(clear::HUD, radius::HUD)
        .key("Topbar")
        .automatic_size(Fit::X)
        .position(UDim2::from_offset(size::MARGIN, size::MARGIN))
        .size(UDim2::from_offset(0, size::BAR))
        .visible(model.shown && (any || model.fps.is_some()))
        .z_index(layer::TOPBAR)
        .child(frost())
        .child(flow(Flow::Row, size::PAD, Align::Center, Justify::Start))
        .child(inset(size::PAD, 0))
        .children(buttons)
        .children((any && model.fps.is_some()).then(|| {
            rule()
                .key("rule")
                .name("Rule")
                .layout_order(4)
                .size(UDim2::from_offset(1, 16))
        }))
        .children(model.fps.as_deref().map(readout))
}

fn readout(fps: &str) -> El {
    pane()
        .key("fps")
        .name("FpsReadout")
        .automatic_size(Fit::X)
        .layout_order(5)
        .size(UDim2::new(0.0, 0, 1.0, 0))
        .child(flow(Flow::Row, 4, Align::Center, Justify::Center))
        .child(inset(8, 0))
        .child(
            text(fps, type_size::CAPTION, Weight::Medium)
                .key("value")
                .name("FpsValue")
                .layout_order(1)
                .automatic_size(Fit::X)
                .size(UDim2::new(0.0, 0, 1.0, 0)),
        )
        .child(
            text("fps", type_size::CAPTION, Weight::Regular)
                .key("caption")
                .name("FpsCaption")
                .automatic_size(Fit::X)
                .layout_order(2)
                .size(UDim2::new(0.0, 0, 1.0, 0))
                .text_color(color::MUTED),
        )
}
