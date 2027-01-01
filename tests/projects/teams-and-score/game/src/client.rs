use asterune::prelude::*;
use asterune::ui::prelude::*;
use asterune::world_api::FieldValue;

use crate::shared::{MEMBERSHIP, SCORE};

#[asterune::state]
#[derive(Default)]
struct Scoreboard {
    root: Root,
}

pub fn install(app: &mut App) -> Result {
    app.insert_state(Scoreboard::default());
    app.add_systems(Stage::Render, scoreboard)?;
    Ok(())
}

fn points(read: &WorldRead, team: &str) -> i64 {
    let field = |player, component, field| read.component_field(player, component, field).ok();
    let players = read.players().into_iter().filter_map(|id| read.player_instance(id));
    players
        .filter(|player| field(*player, MEMBERSHIP, "Team") == Some(FieldValue::String(team.into())))
        .filter_map(|player| match field(player, SCORE, "Points") {
            Some(FieldValue::Float(points)) => Some(points as i64),
            _ => None,
        })
        .sum()
}

fn scoreboard(mut scene: WorldEdit, mut board: ResMut<Scoreboard>) -> Result {
    let Some(ui) = scene.local_player_id().and_then(|player| scene.player_ui(player)) else {
        return Ok(());
    };
    let team = |name: &str, color: Color, left: i32| {
        text_label(format!("{name}  {}", points(&scene.read(), name)))
            .key(name)
            .position(UDim2::new(0.5, left, 0.0, 16))
            .size(UDim2::from_offset(110, 36))
            .background(color)
            .text_color(Color::from_rgb(255, 255, 255))
            .text_size(18.0)
            .corner_radius(8.0)
    };
    let tree = screen_gui()
        .key("Scoreboard")
        .child(team("Red", Color::from_rgb(190, 60, 60), -114))
        .child(team("Blue", Color::from_rgb(60, 100, 200), 4));
    board.root.render(&mut scene, ui, tree)
}
