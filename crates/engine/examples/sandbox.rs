fn main() -> anyhow::Result<()> {
    let path = asterune_env::ENGINE_SCRIPT
        .os()
        .filter(|path| !path.is_empty());
    let place = path.as_ref().is_some_and(|path| {
        std::path::Path::new(path)
            .extension()
            .is_some_and(|ext| ext == "astx")
    });
    let (script_source, place_astx) = match path {
        Some(path) if place => (None, Some(std::fs::read(path)?)),
        Some(path) => (Some(std::fs::read_to_string(path)?), None),
        None => (None, None),
    };
    asterune_engine::run(asterune_engine::EngineConfig {
        system: Default::default(),
        native: None,
        console: None,
        vr: None,
        vr_required: false,
        launch: asterune_engine::GameLaunch {
            script_source,
            place_astx,
            game_name: std::env::args()
                .nth(1)
                .unwrap_or_else(|| "Sandbox".to_owned()),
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
