use anyhow::{Context, Result};
use asterune_game_core::assets;
use asterune_studio::{StudioProject, library};

fn main() -> Result<()> {
    asterune_studio::compress_textures();
    let path = std::env::args_os().nth(1).context("project directory")?;
    let script = match std::env::args_os().nth(2) {
        Some(file) => std::fs::read_to_string(&file).context("place script")?,
        None => String::new(),
    };
    let project = StudioProject::open(std::path::Path::new(&path))?;
    let game = asterune_game_core::game::pack_game(std::path::Path::new(&path))?;
    assets::set_project_root(Some(library::root(&project)));
    asterune_engine::run(asterune_engine::EngineConfig {
        system: Default::default(),
        native: None,
        launch: asterune_engine::GameLaunch {
            game_name: "Imported project preview".into(),
            game_astg: Some(game),
            script_source: Some(script),
            ..Default::default()
        },
        vr: Some(false),
        player: asterune_engine::LocalPlayer::named("preview"),
        ..Default::default()
    })
}
