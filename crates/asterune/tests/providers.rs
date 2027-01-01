use asterune::prelude::*;
use asterune::providers::{FixedClock, Providers, ScriptedHttp};
use asterune::world_api::{DataStoreResponse, DataStoreResult, HttpResult};

#[derive(Default)]
struct Seen {
    visits: Option<i64>,
    motd: Option<String>,
    started_at: f64,
    rolls: Vec<i64>,
}

fn install(app: &mut App) -> Result {
    app.insert_resource(Seen::default());
    app.add_startup_systems(ask)?;
    app.add_systems(Stage::Events, (stored, fetched))?;
    Ok(())
}

fn ask(mut seen: ResMut<Seen>, mut scene: WorldEdit) -> Result {
    scene.data_store_increment("game", "visits", 1);
    scene.http()?.set_http_enabled(true)?;
    scene
        .http()?
        .request(HttpRequest::get("https://example.test/motd"))?;
    seen.started_at = scene.read().unix_time();
    seen.rolls = (0..3).map(|_| scene.random_int(1..7)).collect();
    Ok(())
}

fn stored(answers: Events<DataStoreResult>, mut seen: ResMut<Seen>) {
    for answer in &answers {
        if let Ok(DataStoreResponse::Value { value, .. }) = &answer.result {
            seen.visits = value.as_i64();
        }
    }
}

fn fetched(answers: Events<HttpResult>, mut seen: ResMut<Seen>) {
    for answer in &answers {
        if let Ok(response) = &answer.result {
            seen.motd = Some(response.body.clone());
        }
    }
}

fn seen(world: &asterune_game_core::World) -> &Seen {
    world.native().unwrap().resources().get::<Seen>().unwrap()
}

#[test]
fn game_runs_against_test_doubles_unchanged() {
    let http = ScriptedHttp::new().answer("https://example.test/motd", 200, "Welcome back");
    let providers = || {
        Providers::doubles()
            .with_http(http.clone())
            .with_clock(FixedClock::at(1_800_000_000.0))
    };
    let world =
        asterune::run_headless_with(install, Role::Solo, 10, 1.0 / 60.0, providers()).unwrap();
    let first = seen(&world);
    assert_eq!(first.visits, Some(1), "the store answered");
    assert_eq!(
        first.motd.as_deref(),
        Some("Welcome back"),
        "the scripted HTTP answered"
    );
    assert_eq!(first.started_at, 1_800_000_000.0, "the clock stood still");
    assert_eq!(http.requests()[0].url, "https://example.test/motd");
    assert!(first.rolls.iter().all(|roll| (1..7).contains(roll)));
    let again =
        asterune::run_headless_with(install, Role::Solo, 10, 1.0 / 60.0, providers()).unwrap();
    assert_eq!(seen(&again).rolls, first.rolls);
}

#[test]
fn request_reports_missing_provider() {
    let world = asterune::run_headless_with(install, Role::Solo, 10, 1.0 / 60.0, Providers::none())
        .unwrap();
    let seen = seen(&world);
    assert_eq!(seen.visits, None, "no store: the answer was a refusal");
    assert_eq!(seen.motd, None, "no HTTP: the answer was a refusal");
}
