fn main() -> anyhow::Result<()> {
    let server_addr = std::env::args()
        .nth(1)
        .unwrap_or_else(|| "127.0.0.1:3020".to_owned());
    let username = std::env::args()
        .nth(2)
        .unwrap_or_else(|| "Developer".to_owned());
    asterune_engine::run(asterune_engine::EngineConfig {
        system: Default::default(),
        native: None,
        console: None,
        vr: None,
        vr_required: false,
        launch: asterune_engine::GameLaunch {
            game_name: "The Classic Obby".to_owned(),
            ..Default::default()
        },
        application: None,
        player: asterune_engine::LocalPlayer::named(username.clone()),
        networking: asterune_engine::NetworkConfig {
            endpoint: Some(server_addr),
            auth: asterune_engine::ConnectionAuth::Token(asterune_engine::JoinToken::opaque(
                username,
            )),
            listen_port: None,
        },
        providers: asterune_game_core::providers::Providers::in_memory(),
        restore: None,
        shaders: Vec::new(),
        snapshot_request: None,
    })
}
