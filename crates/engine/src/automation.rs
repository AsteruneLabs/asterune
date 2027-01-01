pub use asterune_game_core::log_pipe::{LOG_PIPE_MARKER, log_pipe_prefix};

pub(crate) fn shutdown_after() -> Option<asterune_platform::time::Duration> {
    let seconds: f64 = asterune_env::EXIT_AFTER.string()?.trim().parse().ok()?;
    (seconds > 0.0).then(|| asterune_platform::time::Duration::from_secs_f64(seconds))
}

pub(crate) fn log_pipe() -> Option<&'static str> {
    asterune_game_core::log_pipe::log_pipe()
}
