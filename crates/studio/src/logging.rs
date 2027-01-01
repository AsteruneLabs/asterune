use std::sync::OnceLock;

static OUTPUT_LINES: OnceLock<asterune_log::Tap> = OnceLock::new();

const OUTPUT_LINES_HELD: usize = 256;

pub fn start(application: &asterune_engine::ApplicationMetadata) {
    asterune_engine::diagnostics::start_logging(
        "studio",
        application,
        crate::settings::log_filter(),
    );
    OUTPUT_LINES.get_or_init(|| asterune_log::Tap::new(tracing::Level::WARN, OUTPUT_LINES_HELD));
}

pub fn start_command() {
    asterune_log::init(asterune_log::Config {
        program: "studio-cli".into(),
        product: format!("Asterune Studio {}", crate::VERSION),
        directory: None,
        header: Vec::new(),
        filter: Some("asterune=warn".into()),
        console: asterune_log::Console::Auto,
    });
}

pub(crate) fn output_lines() -> Vec<asterune_log::Record> {
    OUTPUT_LINES
        .get()
        .map(asterune_log::Tap::drain)
        .unwrap_or_default()
}
