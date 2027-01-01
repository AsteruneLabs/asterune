pub use asterune_log::PIPE_MARKER as LOG_PIPE_MARKER;
pub use asterune_log::pipe_prefix as log_pipe_prefix;

pub fn log_pipe() -> Option<&'static str> {
    static PREFIX: std::sync::OnceLock<Option<String>> = std::sync::OnceLock::new();
    PREFIX
        .get_or_init(|| {
            asterune_env::LOG_PIPE
                .string()
                .filter(|token| !token.is_empty())
                .map(|token| log_pipe_prefix(&token))
        })
        .as_deref()
}
