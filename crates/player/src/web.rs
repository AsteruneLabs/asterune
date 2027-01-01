use std::collections::BTreeMap;
use std::path::Path;

use anyhow::{Context, Result, anyhow, bail};
use asterune_engine::{diagnostics, web};
use asterune_game_core::native::Install;
use asterune_platform::fs::web as files;

use super::{PlayerRole, check_build, parse_args, resolve, run};

const PROGRAM: &str = "/game/game";
const VOLUME: &str = "/game/game.astv";

const LARGEST: u64 = 2 * 1024 * 1024 * 1024;

pub(super) fn start(native: Option<Install>, role: PlayerRole, code: Option<String>) {
    web::start();
    web::spawn(async move {
        if let Err(error) = play(native, role, code.as_deref()).await {
            web::tell_failure(&error);
        }
    });
}

async fn play(native: Option<Install>, role: PlayerRole, code: Option<&str>) -> Result<()> {
    if let Some(given) = web::attribute("data-environment") {
        let given: BTreeMap<String, String> =
            serde_json::from_str(&given).context("the canvas's data-environment")?;
        for (name, value) in &given {
            asterune_env::page::set(name, value);
        }
    }
    let arguments: Vec<String> = match web::attribute("data-arguments") {
        Some(given) => serde_json::from_str(&given).context("the canvas's data-arguments")?,
        None => Vec::new(),
    };
    let launch = parse_args(arguments.into_iter().map(Into::into))?
        .ok_or_else(|| anyhow!("the canvas's data-arguments only ask for help"))?;
    if role == PlayerRole::Client && launch.connect.is_none() {
        bail!("this is the game's online client: the page has to pass --connect");
    }
    let Some(game) = web::attribute("data-game") else {
        bail!("the canvas names no game (data-game)");
    };
    let (device, volume) = web::both(web::open_page_device(), web::download(&game, LARGEST)).await;
    device?;
    files::put(VOLUME, volume.map_err(|error| anyhow!(error))?)?;
    let launch = resolve(launch, Path::new(PROGRAM))?;
    check_build(code, launch.manifest_code.as_deref())?;
    let application = launch
        .application
        .clone()
        .unwrap_or_else(asterune_engine::ApplicationMetadata::asterune_client);
    diagnostics::start_logging("player", &application, launch.log.clone());
    if let Err(error) = files::open_saves(&application.application_id).await {
        tracing::warn!("Saves will not outlive this page: {error}");
    }
    run(launch, native, role)
}
