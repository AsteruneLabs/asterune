use std::path::PathBuf;
use std::sync::{Mutex, OnceLock};

use crate::{prompt, splash};

mod crash_dialog;
mod native;
pub mod termination;

pub fn run_dialog_if_requested() -> bool {
    prompt::run_if_requested() || splash::run_if_requested() || crash_dialog::run_if_requested()
}

const KEEP_REPORTS: usize = 20;

static APPLICATION: OnceLock<crate::ApplicationMetadata> = OnceLock::new();

static NOTE: Mutex<Option<String>> = Mutex::new(None);
static ARGUMENTS: Mutex<Option<Vec<std::ffi::OsString>>> = Mutex::new(None);

static FATAL: Mutex<Option<PathBuf>> = Mutex::new(None);

pub fn directory() -> Option<PathBuf> {
    asterune_env::LOG_DIR
        .path()
        .or_else(|| logs_directory_for(&application()?))
}

pub fn logs_directory_for(application: &crate::ApplicationMetadata) -> Option<PathBuf> {
    let id = &application.application_id;
    if cfg!(target_os = "windows") {
        let mut directory = PathBuf::from(std::env::var_os("LOCALAPPDATA")?);
        if let Some(vendor) = application
            .vendor
            .as_deref()
            .filter(|vendor| !vendor.trim().is_empty())
            && !application.is_asterune_client()
        {
            directory.push(vendor);
        }
        Some(directory.join(id).join("Logs"))
    } else if cfg!(target_os = "macos") {
        Some(
            PathBuf::from(std::env::var_os("HOME")?)
                .join("Library")
                .join("Logs")
                .join(id),
        )
    } else {
        let name = if application.is_asterune_client() {
            "asterune".to_owned()
        } else {
            id.clone()
        };
        let state = std::env::var_os("XDG_STATE_HOME")
            .filter(|value| !value.is_empty())
            .map(PathBuf::from)
            .or_else(|| {
                Some(
                    PathBuf::from(std::env::var_os("HOME")?)
                        .join(".local")
                        .join("state"),
                )
            })?;
        Some(state.join(name).join("logs"))
    }
}

pub fn start_logging(
    program: &str,
    application: &crate::ApplicationMetadata,
    filter: Option<String>,
) -> bool {
    let mut header = Vec::new();
    if !application.is_asterune_client() {
        header.push(format!("Application: {}", application.application_id));
    }
    if let Some(vendor) = application
        .vendor
        .as_deref()
        .filter(|vendor| !vendor.trim().is_empty())
        .filter(|_| !application.is_asterune_client())
    {
        header.push(format!("Vendor: {vendor}"));
    }
    if let Some(build) = application
        .build_id
        .as_deref()
        .filter(|build| !build.trim().is_empty())
    {
        header.push(format!("Build: {build}"));
    }
    header.push(format!(
        "Engine: Asterune {} ({})",
        crate::VERSION,
        crate::COMMIT
    ));
    asterune_log::init(asterune_log::Config {
        program: program.to_owned(),
        product: format!("{} {}", application.display_name, application.version),
        directory: logs_directory_for(application),
        header,
        filter,
        console: asterune_log::Console::Auto,
    })
}

fn application() -> Option<crate::ApplicationMetadata> {
    APPLICATION
        .get()
        .cloned()
        .or_else(crate::settings::application)
}

pub fn set_crash_note(note: impl Into<String>) {
    *NOTE
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner) = Some(note.into());
}

fn crash_note() -> Option<String> {
    NOTE.lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
        .clone()
}

pub fn arguments() -> Vec<std::ffi::OsString> {
    ARGUMENTS
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
        .clone()
        .unwrap_or_else(|| std::env::args_os().skip(1).collect())
}

pub fn go_on_as(arguments: Vec<std::ffi::OsString>) {
    *ARGUMENTS
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner) = Some(arguments);
    if let Some(application) = APPLICATION.get()
        && let Some(prepared) = prepare_native(application)
    {
        native::install(prepared);
    }
}

pub fn install(application: crate::ApplicationMetadata) {
    if APPLICATION.set(application.clone()).is_err() {
        return;
    }
    if !asterune_log::is_active() {
        start_logging("client", &application, None);
    }
    let previous = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |info| {
        if asterune_game_core::native::catching_panics() {
            return previous(info);
        }
        let thread = asterune_platform::thread::current();
        tracing::error!(
            "Panic on thread '{}': {}{}",
            thread.name().unwrap_or("unnamed"),
            payload_text(info.payload()),
            info.location()
                .map(|at| format!(" at {}:{}", at.file(), at.line()))
                .unwrap_or_default()
        );
        asterune_telemetry::on_crash();
        match write_report(&describe_panic(info)) {
            Some(path) => {
                tracing::error!("Crash report written to {}", path.display());
                if asterune_platform::thread::current().name() == Some("main") {
                    note_fatal(path);
                }
            }
            None => tracing::error!("Crash report could not be written"),
        }
        previous(info);
    }));
    if let Some(prepared) = prepare_native(&application) {
        native::install(prepared);
    }
    if GUARDED.get() {
        crash_for_test();
    }
}

static CONSOLE_LINES: OnceLock<asterune_log::Tap> = OnceLock::new();

const CONSOLE_LINES_HELD: usize = 256;

pub(crate) fn open_console_lines() {
    CONSOLE_LINES.get_or_init(|| asterune_log::Tap::new(tracing::Level::WARN, CONSOLE_LINES_HELD));
}

pub(crate) fn console_lines() -> Vec<asterune_log::Record> {
    CONSOLE_LINES
        .get()
        .map(asterune_log::Tap::drain)
        .unwrap_or_default()
}

thread_local! {
    static GUARDED: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

fn prepare_native(application: &crate::ApplicationMetadata) -> Option<native::Prepared> {
    let directory = directory()?;
    asterune_platform::fs::create_dir_all(&directory).ok()?;
    let report = directory.join(format!(
        "crash-{}-native-{}.log",
        utc_stamp(now_seconds()),
        asterune_platform::process_id()
    ));
    let dialog = (!crash_dialog::suppressed())
        .then(|| crash_dialog::environment(&report, application, crash_note().as_deref()));
    Some(native::Prepared {
        report,
        header: summary(),
        dialog,
    })
}

fn note_fatal(path: PathBuf) {
    *FATAL
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner) = Some(path);
}

fn take_fatal() -> Option<PathBuf> {
    FATAL
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
        .take()
}

pub(crate) fn report_failure(what: &str) -> Option<PathBuf> {
    tracing::error!("Fatal: {what}");
    asterune_telemetry::on_crash();
    let path = write_report(&format!("error: {what}\n"))?;
    tracing::error!("Crash report written to {}", path.display());
    note_fatal(path.clone());
    Some(path)
}

pub fn guard<T>(run: impl FnOnce() -> anyhow::Result<T>) -> anyhow::Result<T> {
    match std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        GUARDED.set(true);
        if APPLICATION.get().is_some() {
            crash_for_test();
        }
        run()
    })) {
        Ok(Ok(value)) => Ok(value),
        Ok(Err(error)) => {
            if let Some(report) = take_fatal() {
                show_crash_dialog(&report);
            }
            Err(error)
        }
        Err(payload) => {
            let report = take_fatal()
                .or_else(|| write_report(&format!("panic: {}\n", payload_text(payload.as_ref()))));
            if let Some(report) = report {
                show_crash_dialog(&report);
            }
            std::panic::resume_unwind(payload)
        }
    }
}

/// `ASTERUNE_TEST_CRASH=panic|segfault|abort` crashes the program on purpose,
/// inside [`guard`] once [`install`] has run, to try out the crash report, dialog and recovery by hand.
fn crash_for_test() {
    match asterune_env::TEST_CRASH.string().as_deref() {
        Some("panic") => panic!("a crash asked for by ASTERUNE_TEST_CRASH"),
        Some("segfault") => unsafe { std::ptr::null_mut::<u8>().write_volatile(1) },
        Some("abort") => std::process::abort(),
        _ => {}
    }
}

fn show_crash_dialog(report: &std::path::Path) {
    let application = application().unwrap_or_else(crate::ApplicationMetadata::asterune_client);
    crash_dialog::launch(report, &application, crash_note().as_deref());
}

fn payload_text(payload: &(dyn std::any::Any + Send)) -> String {
    payload
        .downcast_ref::<&str>()
        .map(|text| (*text).to_owned())
        .or_else(|| payload.downcast_ref::<String>().cloned())
        .unwrap_or_else(|| "a panic with no message".to_owned())
}

pub fn summary() -> String {
    let application = application().unwrap_or_else(crate::ApplicationMetadata::asterune_client);
    let mut lines = vec![
        format!("{} {}", application.display_name, application.version),
        format!("application {}", application.application_id),
    ];
    if let Some(vendor) = application
        .vendor
        .as_deref()
        .filter(|vendor| !vendor.trim().is_empty())
    {
        lines.push(format!("vendor {vendor}"));
    }
    if let Some(build) = application
        .build_id
        .as_deref()
        .filter(|build| !build.trim().is_empty())
    {
        lines.push(format!("build {build}"));
    }
    lines.push(format!("engine {} ({})", crate::VERSION, crate::COMMIT));
    if let Some(symbols) = asterune_telemetry::symbols() {
        lines.push(format!("symbols {} {}", symbols.module, symbols.id));
    }
    lines.push(format!(
        "{} {}",
        std::env::consts::OS,
        std::env::consts::ARCH
    ));
    if let Some(directory) = directory() {
        lines.push(format!("logs {}", directory.display()));
    }
    if let Some(log) = asterune_log::file_path() {
        lines.push(format!("session log {}", log.display()));
    }
    if let Some(marker) = asterune_telemetry::crash_marker() {
        lines.push(marker);
    }
    lines.join("\n")
}

fn describe_panic(info: &std::panic::PanicHookInfo<'_>) -> String {
    let message = payload_text(info.payload());
    let where_at = info.location().map(|location| {
        format!(
            "{}:{}:{}",
            location.file(),
            location.line(),
            location.column()
        )
    });
    let mut text = format!("panic: {message}\n");
    if let Some(thread) = asterune_platform::thread::current().name() {
        text.push_str(&format!("thread: {thread}\n"));
    }
    if let Some(where_at) = where_at {
        text.push_str(&format!("at: {where_at}\n"));
    }
    text.push_str(&format!("\n{}", std::backtrace::Backtrace::force_capture()));
    text.push_str(&asterune_telemetry::stack_lines());
    text
}

fn write_report(body: &str) -> Option<PathBuf> {
    let directory = directory()?;
    if let Err(error) = asterune_platform::fs::create_dir_all(&directory) {
        tracing::error!("Cannot create {}: {error}", directory.display());
        return None;
    }
    let path = directory.join(format!("crash-{}.log", utc_stamp(now_seconds())));
    let mut contents = format!("{}\n\n{body}\n", summary());
    let recent = asterune_log::recent_for_report();
    if !recent.is_empty() {
        contents.push_str(&format!("\nLast {} log lines:\n", recent.len()));
        for line in recent {
            contents.push_str(&line);
            contents.push('\n');
        }
    }
    let contents = asterune_log::redact(&contents);
    if let Err(error) = asterune_platform::fs::write(&path, contents) {
        tracing::error!("Cannot write {}: {error}", path.display());
        return None;
    }
    prune(&directory);
    Some(path)
}

fn prune(directory: &std::path::Path) {
    let Ok(entries) = asterune_platform::fs::read_dir(directory) else {
        return;
    };
    let mut reports: Vec<PathBuf> = entries
        .filter_map(Result::ok)
        .map(|entry| entry.path())
        .filter(|path| {
            path.file_name()
                .and_then(|name| name.to_str())
                .is_some_and(|name| name.starts_with("crash-") && name.ends_with(".log"))
        })
        .collect();
    if reports.len() <= KEEP_REPORTS {
        return;
    }
    reports.sort();
    let doomed = reports.len() - KEEP_REPORTS;
    for path in reports.into_iter().take(doomed) {
        let _ = asterune_platform::fs::remove_file(path);
    }
}

fn now_seconds() -> u64 {
    asterune_platform::time::SystemTime::now()
        .duration_since(asterune_platform::time::UNIX_EPOCH)
        .map(|elapsed| elapsed.as_secs())
        .unwrap_or_default()
}

pub use asterune_player_meta::utc_stamp;

#[cfg(test)]
pub(crate) fn crash_prompt_for_capture(report: &std::path::Path) -> crate::prompt::Prompt {
    crash_dialog::prompt(
        "Asterune Studio",
        "panic: called `Option::unwrap()` on a `None` value\nat: crates/studio/src/document.rs:1402:18\n",
        Some(
            "Unsaved changes are kept as a recovery copy and offered the next time the project opens.",
        ),
        report,
        true,
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn crash_report_name_is_utc_timestamp() {
        assert_eq!(utc_stamp(0), "1970-01-01-000000");
        assert_eq!(utc_stamp(86_399), "1970-01-01-235959");
        assert_eq!(utc_stamp(86_400), "1970-01-02-000000");
        assert_eq!(utc_stamp(1_709_164_800), "2024-02-29-000000");
        assert_eq!(utc_stamp(1_709_251_200), "2024-03-01-000000");
        assert_eq!(utc_stamp(1_789_996_293), "2026-09-21-131133");
        assert!(
            utc_stamp(1_000) < utc_stamp(2_000),
            "reports do not sort in time order"
        );
    }

    #[test]
    fn crash_reports_are_pruned() {
        let directory = asterune_testkit::scratch_path("crash-prune");
        asterune_platform::fs::create_dir_all(&directory).unwrap();
        for index in 0..KEEP_REPORTS + 5 {
            asterune_platform::fs::write(
                directory.join(format!("crash-{}.log", utc_stamp(index as u64 * 86_400))),
                "x",
            )
            .unwrap();
        }
        asterune_platform::fs::write(directory.join("notes.txt"), "mine").unwrap();
        prune(&directory);
        let left: Vec<String> = asterune_platform::fs::read_dir(&directory)
            .unwrap()
            .filter_map(Result::ok)
            .map(|entry| entry.file_name().to_string_lossy().into_owned())
            .filter(|name| name.starts_with("crash-"))
            .collect();
        assert_eq!(left.len(), KEEP_REPORTS);
        assert!(
            !left.contains(&format!("crash-{}.log", utc_stamp(0))),
            "the oldest report was kept"
        );
        assert!(
            directory.join("notes.txt").is_file(),
            "a file that is not a report was removed"
        );
        asterune_platform::fs::remove_dir_all(&directory).unwrap();
    }
}
