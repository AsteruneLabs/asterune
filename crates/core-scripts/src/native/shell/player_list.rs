use asterune_game_core::astrux::{Cx, El, Root, UDim2, Vec2, fragment, memo};
use asterune_game_core::native::{
    App, CoreScript, GuiEvents, Res, ResMut, Result, Role, Stage, Time, WorldEdit,
};
use asterune_game_core::world_api::{BuiltInUI, WorldRead};

use super::hides_desktop_hud;
use super::ui::{self, TAB};
use crate::native::game_ui::tokens::{
    clear, color, hud, layer, list as size, radius, text as type_size,
};
use crate::native::game_ui::{
    Align, Fit, Flow, Justify, Pace, Reveal, Weight, avatar, button, flow, frost, glass, inset,
    line, looks, pane, text,
};

pub const PLAYER_LIST: CoreScript = CoreScript {
    id: "shell/PlayerList",
    package: Some("@asterune/hud"),
    parent: None,
    roles: &[Role::Client],
    install,
    source: include_str!("player_list.rs"),
};

#[derive(Debug, Default, serde::Serialize, serde::Deserialize)]
struct PlayerList {
    root: Root,
    keys: u64,
    open: Option<bool>,
    toggles: u64,
    reveal: Reveal,
}

#[derive(Clone, Debug, PartialEq)]
pub struct RosterRow {
    pub player_id: i64,
    pub name: String,
    pub detail: Option<String>,
}

pub fn roster(read: &WorldRead) -> Vec<RosterRow> {
    let mut rows: Vec<RosterRow> = read
        .players()
        .into_iter()
        .filter_map(|player_id| {
            let name = read.player_name(player_id)?;
            let detail = read
                .player(player_id)
                .ok()
                .map(|player| player.display_name())
                .filter(|shown| !shown.is_empty() && *shown != name);
            Some(RosterRow {
                player_id,
                name,
                detail,
            })
        })
        .collect();
    rows.sort_by_key(|row| (row.name.to_lowercase(), row.player_id));
    rows
}

pub fn install(app: &mut App) -> Result {
    app.insert_snapshot_resource("core.ShellPlayerList", PlayerList::default());
    app.add_system("core.ShellPlayerList", Stage::Render, player_list)?;
    Ok(())
}

fn player_list(
    mut scene: WorldEdit,
    mut list: ResMut<PlayerList>,
    events: Res<GuiEvents>,
    time: Res<Time>,
) -> Result {
    use crate::native::hud::{self, Piece};
    list.root.dispatch(&mut scene, &events)?;
    let enabled = hud::enabled(&scene.read(), Piece::PlayerList) && !hides_desktop_hud(scene.vr());
    let covered = ui::covered(&scene);
    let (keys, cursor) = ui::pressed(&scene, list.keys);
    list.keys = cursor;
    let (asked, toggles) = scene.ui_toggles_since(list.toggles);
    list.toggles = toggles;
    let mut open = list.open.unwrap_or_else(|| !scene.input().prefers_touch());
    let presses = keys.iter().filter(|key| **key == TAB).count()
        + asked
            .iter()
            .filter(|name| *name == Piece::PlayerList.name())
            .count();
    if enabled && !covered && presses % 2 == 1 {
        open = !open;
    }
    list.open = Some(open);
    let Some(player_ui) = ui::player_ui(&scene) else {
        return Ok(());
    };
    let read = scene.read();
    let pace = Pace::new(&read, time.dt());
    let seen = list.reveal.step(open && enabled && !covered, pace);
    let model = Model {
        people: roster(&read),
        me: read.local_player_id(),
    };
    let tree = ui::layer("ShellPlayerList", layer::PLAYER_LIST).child(list_view(model, seen));
    list.root.render(&mut scene, player_ui, pace.over(tree))
}

#[derive(PartialEq)]
struct Model {
    people: Vec<RosterRow>,
    me: Option<i64>,
}

fn list_view(model: Model, seen: Option<f32>) -> El {
    let shown = seen.unwrap_or(0.0);
    let slide = (size::SLIDE as f32 * (1.0 - shown)).round() as i32;
    glass(clear::HUD, radius::HUD)
        .key("PlayerList")
        .anchor_point(Vec2::new(1.0, 0.0))
        .automatic_size(Fit::Y)
        .opacity(shown)
        .position(UDim2::new(1.0, slide - hud::MARGIN, 0.0, hud::MARGIN))
        .size(UDim2::from_offset(size::WIDTH, 0))
        .visible(seen.is_some())
        .z_index(layer::PLAYER_LIST)
        .child(frost())
        .child(flow(Flow::Column, 2, Align::Stretch, Justify::Start))
        .child(inset(size::PAD, size::PAD))
        .child(memo(rows, model).key("rows"))
}

fn rows(_: &mut Cx, model: &Model) -> El {
    let shown = model.people.iter().take(size::MOST_ROWS as usize);
    let left = model.people.len().saturating_sub(shown.len());
    let mut rows = vec![header(model)];
    rows.extend(shown.enumerate().map(|(at, person)| {
        let mine = Some(person.player_id) == model.me;
        row(at + 1, person, mine)
    }));
    if left > 0 {
        rows.push(more(rows.len(), left));
    }
    fragment(rows)
}

fn header(model: &Model) -> El {
    pane()
        .key("header")
        .name("PlayerListHeader")
        .layout_order(0)
        .size(UDim2::new(1.0, 0, 0.0, size::HEADER))
        .child(flow(Flow::Row, 6, Align::Center, Justify::Start))
        .child(inset(size::ROW_PAD, 0))
        .child(
            text("Players", type_size::CAPTION, Weight::Medium)
                .key("title")
                .name("PlayerListTitle")
                .automatic_size(Fit::X)
                .layout_order(1)
                .size(UDim2::new(0.0, 0, 1.0, 0))
                .text_color(color::MUTED),
        )
        .child(
            text(
                model.people.len().to_string(),
                type_size::CAPTION,
                Weight::Medium,
            )
            .key("count")
            .name("PlayerCount")
            .grow(1.0)
            .layout_order(2)
            .size(UDim2::new(0.0, 0, 1.0, 0))
            .text_color(color::FAINT),
        )
}

fn row(order: usize, person: &RosterRow, mine: bool) -> El {
    let names = pane()
        .key("names")
        .name("Names")
        .grow(1.0)
        .layout_order(2)
        .size(UDim2::new(0.0, 0, 1.0, 0))
        .child(flow(Flow::Column, 0, Align::Stretch, Justify::Center))
        .child(
            line(&*person.name, type_size::LABEL, Weight::Medium)
                .key("name")
                .name("PlayerName")
                .layout_order(1)
                .size(UDim2::new(1.0, 0, 0.0, 18)),
        )
        .children(person.detail.as_deref().map(|detail| {
            line(detail, type_size::MICRO, Weight::Regular)
                .key("detail")
                .name("PlayerDetail")
                .layout_order(2)
                .size(UDim2::new(1.0, 0, 0.0, 14))
                .text_color(color::FAINT)
        }));
    pane()
        .key(format!("player-{}", person.player_id))
        .name(format!("PlayerRow_{}", person.player_id))
        .background(color::LIGHT)
        .background_transparency(if mine { clear::CONTROL_HOVER } else { 1.0 })
        .corner_radius(radius::CONTROL)
        .layout_order(order as i32)
        .size(UDim2::new(1.0, 0, 0.0, size::ROW))
        .child(flow(Flow::Row, 10, Align::Center, Justify::Start))
        .child(inset(size::ROW_PAD, 0))
        .child(
            avatar(&person.name, size::AVATAR)
                .key("avatar")
                .layout_order(1),
        )
        .child(names)
}

fn more(order: usize, count: usize) -> El {
    button(
        "more",
        looks::GHOST,
        &format!("{count} more"),
        None,
        |plate| {
            plate
                .name("PlayerListMore")
                .layout_order(order as i32)
                .size(UDim2::new(1.0, 0, 0.0, size::HEADER))
                .on_activated(|event| event.scene().toggle_ui(BuiltInUI::GameMenu.name()))
        },
    )
}
