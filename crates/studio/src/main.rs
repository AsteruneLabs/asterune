#[cfg(not(target_family = "wasm"))]
use asterune_engine::diagnostics;

#[cfg(target_family = "wasm")]
fn main() {
    asterune_studio::web::start();
}

#[cfg(not(target_family = "wasm"))]
fn main() -> anyhow::Result<()> {
    asterune_log::startup::mark("main");
    if std::env::args_os()
        .nth(1)
        .is_some_and(|arg| arg == asterune_spawn::HELPER_ARG)
    {
        asterune_spawn::serve();
        return Ok(());
    }
    if diagnostics::run_dialog_if_requested() {
        return Ok(());
    }
    asterune_engine::opened_links::install();
    // A launcher started while this runs must not prune its build.
    asterune_update::client::hold_running_build();
    let result = asterune_studio::cli::run(std::env::args_os().skip(1));
    asterune_studio::settings::flush();
    asterune_engine::shell::finish_process(result)
}
