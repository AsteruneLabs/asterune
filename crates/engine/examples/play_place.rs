use asterune_game_core::game;

fn main() -> anyhow::Result<()> {
    let path = std::env::args()
        .nth(1)
        .ok_or_else(|| anyhow::anyhow!("usage: play_place <place.astx|game.astg> [name]"))?;
    let bytes = std::fs::read(&path)?;
    let bundled = game::load_bundle(&bytes).ok();
    let name = std::env::args().nth(2).unwrap_or_else(|| {
        bundled
            .as_ref()
            .map(|bundle| bundle.manifest.name.clone())
            .unwrap_or_else(|| "Converted Place".to_owned())
    });
    let script_source = asterune_env::BOOT_LUA
        .string()
        .filter(|value| !value.is_empty());
    asterune_engine::run(asterune_engine::EngineConfig {
        system: Default::default(),
        native: None,
        console: None,
        vr: None,
        vr_required: false,
        launch: asterune_engine::GameLaunch {
            game_name: name,
            script_source,
            place_astx: (bundled.is_none()).then(|| bytes.clone()),
            game_astg: bundled.is_some().then_some(bytes),
            start_place: asterune_env::START_PLACE.string(),
            ..Default::default()
        },
        application: None,
        player: asterune_engine::LocalPlayer::named("developer"),
        networking: asterune_engine::NetworkConfig::offline(),
        providers: asterune_engine::local_providers(None, false)
            .with_storage(asterune_engine::providers::MemoryStorage::new()),
        restore: None,
        shaders: Vec::new(),
        snapshot_request: None,
    })
}
