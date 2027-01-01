pub mod launch;

pub use asterune_engine as engine;

#[cfg(target_os = "android")]
pub mod keyboard;
#[cfg(target_os = "android")]
pub mod link;
#[cfg(target_os = "android")]
pub mod stdio;

pub const LOG_TAG: &str = "Asterune";

#[cfg(all(target_os = "android", feature = "player"))]
#[unsafe(no_mangle)]
fn android_main(app: asterune_engine::AndroidApp) {
    start(app, None, None);
}

#[cfg(target_os = "android")]
pub fn run(
    app: asterune_engine::AndroidApp,
    install: asterune_game_core::native::Install,
    code_id: &'static str,
) {
    start(app, Some(install), Some(code_id));
}

#[cfg(target_os = "android")]
pub use asterune_engine::AndroidApp;

#[cfg(target_os = "android")]
fn start(
    app: asterune_engine::AndroidApp,
    native: Option<asterune_game_core::native::Install>,
    code: Option<&'static str>,
) {
    stdio::capture(LOG_TAG);
    if let Err(error) = play(app, native, code) {
        if asterune_log::is_active() {
            tracing::error!("Game stopped: {error:#}");
            asterune_log::finish();
        } else {
            eprintln!("error: {error:#}");
        }
    }
}

#[cfg(target_os = "android")]
fn play(
    app: asterune_engine::AndroidApp,
    native: Option<asterune_game_core::native::Install>,
    code: Option<&str>,
) -> anyhow::Result<()> {
    if std::env::var_os("RUST_BACKTRACE").is_none() {
        // SAFETY: the engine has not started; no other thread of this
        // library reads the environment yet.
        unsafe { std::env::set_var("RUST_BACKTRACE", "1") };
    }
    use launch::LaunchExt as _;
    let launch = launch::Launch::from_environment()?;
    for (key, value) in &launch.env {
        // SAFETY: nothing in this process reads the environment concurrently
        // yet: the engine has not started and this runs before its threads.
        unsafe { std::env::set_var(key, value) };
    }
    let mut config = launch.config()?;
    launch::check_build(code, launch.exported_code().as_deref())?;
    config.native = native;
    asterune_engine::diagnostics::start_logging(
        "player",
        &config
            .application
            .clone()
            .unwrap_or_else(asterune_engine::ApplicationMetadata::asterune_client),
        None,
    );
    tracing::info!("Game: {}", launch.game.display());
    let linked = launch.studio.as_ref().and_then(link::connect);
    keyboard::install(&app);
    let result = asterune_engine::run_android(app, config);
    if let Some(linked) = linked {
        linked.finish(result.as_ref().err().map(|error| format!("{error:#}")));
    }
    result
}
