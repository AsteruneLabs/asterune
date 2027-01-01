use crate::sanitize;
use crate::schema::{Cause, Context, Crash, Origin, Product, SCHEMA, Surface, Symbols, System};
use crate::stack::{self, NativeStack};
use crate::symbol;

pub const MARKER: &str = "telemetry ";

const BACKTRACE_LIMIT: usize = 64;
const LOG_LIMIT: usize = 60;

pub struct Parsed {
    pub session: String,
    pub surface: Surface,
    pub crash: Crash,
    pub(crate) native: Option<NativeStack>,
}

impl Parsed {
    pub fn read_native_stack(&mut self, same_build: bool) {
        if let Some(native) = self.native.take()
            && self.crash.backtrace.is_empty()
        {
            self.crash.backtrace =
                backtrace_lines(&stack::text(stack::native(&native, same_build)));
        }
    }
}

pub fn parse(file_name: &str, text: &str, install: &str, system: &System) -> Option<Parsed> {
    let (header, body) = text.split_once("\n\n").unwrap_or((text, ""));
    let mut session = None;
    let mut surface = Surface::Editor;
    let mut profile = String::new();
    let mut version = String::new();
    let mut engine = (String::new(), String::new());
    let mut symbols = None;
    for (index, line) in header.lines().enumerate() {
        if let Some(rest) = line.strip_prefix(MARKER) {
            let mut parts = rest.split_whitespace();
            session = parts.next().map(str::to_owned);
            surface = parts
                .next()
                .and_then(Surface::from_name)
                .unwrap_or(Surface::Editor);
            profile = parts.next().unwrap_or_default().to_owned();
        } else if let Some(rest) = line.strip_prefix("symbols ") {
            if let Some((module, id)) = rest.trim().rsplit_once(' ')
                && Symbols::is_valid_id(id)
            {
                symbols = Some(Symbols {
                    module: module.to_owned(),
                    id: id.to_owned(),
                });
            }
        } else if let Some(rest) = line.strip_prefix("engine ") {
            let (number, commit) = rest.split_once(' ').unwrap_or((rest, ""));
            engine = (
                number.to_owned(),
                commit.trim_matches(['(', ')']).to_owned(),
            );
        } else if index == 0 {
            version = line.rsplit(' ').next().unwrap_or_default().to_owned();
        }
    }
    let session = session?;

    let (cause, message, location, thread, backtrace, log, native) = read_body(body);
    let product = Product {
        name: "studio".to_owned(),
        version: if version.is_empty() {
            engine.0.clone()
        } else {
            version
        },
        commit: engine.1,
        profile,
        channel: None,
    };
    Some(Parsed {
        crash: Crash {
            origin: Origin {
                schema: SCHEMA,
                id: format!("crash-{session}"),
                install: install.to_owned(),
                session: session.clone(),
                product,
                surface,
                system: system.clone(),
                language: None,
            },
            occurred_at: occurred_at(file_name).unwrap_or_default(),
            cause,
            message,
            location,
            thread,
            backtrace,
            stack: native.as_ref().map(stack::addresses).unwrap_or_default(),
            symbols,
            log,
            context: Context::default(),
        },
        session,
        surface,
        native,
    })
}

type Body = (
    Cause,
    String,
    Option<String>,
    Option<String>,
    Vec<String>,
    Vec<String>,
    Option<NativeStack>,
);

fn read_body(body: &str) -> Body {
    let (main, tail) = match body.find("\nLast ") {
        Some(at) => (&body[..at], &body[at + 1..]),
        None => (body, ""),
    };
    let mut cause = Cause::Fatal;
    let mut message = String::new();
    let mut location = None;
    let mut thread = None;
    let mut backtrace_lines = Vec::new();
    let mut in_backtrace = false;
    let mut native = NativeStack::default();
    let mut maps = false;
    for line in main.lines() {
        if line == "maps:" {
            maps = true;
            continue;
        }
        if native.read_line(line, maps) {
            continue;
        }
        if let Some(rest) = line.strip_prefix("panic: ") {
            cause = Cause::Panic;
            message = sanitize::message(rest);
        } else if let Some(rest) = line.strip_prefix("native crash: ") {
            cause = Cause::Native;
            let rest = rest.split(" at address ").next().unwrap_or(rest);
            message = sanitize::message(rest);
        } else if let Some(rest) = line.strip_prefix("error: ")
            && message.is_empty()
        {
            cause = Cause::Fatal;
            message = sanitize::message(rest);
        } else if let Some(rest) = line.strip_prefix("at: ") {
            location = Some(place(rest.trim()));
        } else if let Some(rest) = line.strip_prefix("thread: ") {
            thread = Some(sanitize::message(rest.trim()));
        } else if frame_number(line).is_some() {
            in_backtrace = true;
            backtrace_lines.push(line);
        } else if in_backtrace && line.trim_start().starts_with("at ") {
            backtrace_lines.push(line);
        }
    }
    let mut log: Vec<String> = tail.lines().skip(1).filter_map(log_line).collect();
    log.drain(..log.len().saturating_sub(LOG_LIMIT));
    if location.as_deref().is_some_and(is_game_code) {
        message = GAME_PANIC.to_owned();
        thread = None;
    }
    native.finish();
    (
        cause,
        message,
        location,
        thread,
        frames(&backtrace_lines),
        log,
        (!native.frames.is_empty()).then_some(native),
    )
}

pub(crate) fn backtrace_lines(text: &str) -> Vec<String> {
    let lines: Vec<&str> = text
        .lines()
        .filter(|line| frame_number(line).is_some() || line.trim_start().starts_with("at "))
        .collect();
    frames(&lines)
}

pub(crate) fn recent_log() -> Vec<String> {
    let mut log: Vec<String> = asterune_log::recent_for_report()
        .iter()
        .filter_map(|line| log_line(line))
        .collect();
    log.drain(..log.len().saturating_sub(LOG_LIMIT));
    log
}

fn frame_number(line: &str) -> Option<(usize, &str)> {
    let trimmed = line.trim_start();
    let (number, rest) = trimmed.split_once(": ")?;
    let number = number.parse().ok()?;
    Some((number, rest.trim()))
}

fn frames(lines: &[&str]) -> Vec<String> {
    let mut frames: Vec<(String, Option<String>)> = Vec::new();
    for line in lines {
        if let Some((_, function)) = frame_number(line) {
            frames.push((strip_hash(function).to_owned(), None));
        } else if let Some(last) = frames.last_mut()
            && last.1.is_none()
        {
            last.1 = Some(place(line.trim_start().trim_start_matches("at ").trim()));
        }
    }
    let dependencies: Vec<String> = frames
        .iter()
        .filter_map(|(_, place)| symbol::registry_crate(place.as_deref()?))
        .collect();
    // Only the run on top: `std::panicking::catch_unwind` and the like come
    // again below the code that panicked, and must not take it with them.
    let first_own = frames
        .iter()
        .take_while(|(function, _)| sanitize::is_machinery(function))
        .count();
    frames
        .into_iter()
        .skip(first_own)
        .take(BACKTRACE_LIMIT)
        .map(|(function, place)| match place {
            Some(place) if is_game_code(&place) => format!("(game code) @ {place}"),
            Some(place) => format!(
                "{} @ {place}",
                symbol::type_arguments(&function, &dependencies)
            ),
            None => function,
        })
        .collect()
}

fn strip_hash(function: &str) -> &str {
    match function.rsplit_once("::h") {
        Some((head, hash)) if hash.len() == 16 && hash.chars().all(|c| c.is_ascii_hexdigit()) => {
            head
        }
        _ => function,
    }
}

fn log_line(line: &str) -> Option<String> {
    let line = line.trim_end();
    if line.is_empty() || line.starts_with(char::is_whitespace) {
        return None;
    }
    let level_at = ["ERROR", " WARN", " INFO", "DEBUG", "TRACE"]
        .iter()
        .filter_map(|level| line.find(level))
        .min()?;
    let rest = line[level_at..].trim_start();
    let (level, rest) = rest.split_once(' ')?;
    let (area, message) = rest.split_once(": ")?;
    if area == "script" {
        return None;
    }
    let (area, source) = match area.split_once(" [") {
        Some((area, source)) => (area, Some(source.trim_end_matches(']'))),
        None => (area, None),
    };
    Some(format!(
        "{level} {area}: {}",
        log_text(area, source, message)
    ))
}

// Anything else may carry a name the user chose, so only its place in the engine's source is sent.
const SENT_IN_FULL: &[&str] = &[
    "wgpu",
    "wgpu_core",
    "wgpu_hal",
    "render.render.gfx",
    "render.render.ui_gfx",
    "render.render.multisample",
    "engine.xr.session",
];

pub(crate) fn log_text(area: &str, source: Option<&str>, message: &str) -> String {
    let in_full = SENT_IN_FULL.iter().any(|sent| {
        area.strip_prefix(sent)
            .is_some_and(|rest| rest.is_empty() || rest.starts_with('.'))
    });
    if in_full {
        return sanitize::message(message);
    }
    source.map_or_else(|| "(text not sent)".to_owned(), place)
}

const GAME_PANIC: &str = "(panic in the game's own code)";

fn place(text: &str) -> String {
    let place = sanitize::location(text);
    let Some(path) = place.strip_prefix("crates/") else {
        return place;
    };
    let name = path.split('/').next().unwrap_or_default();
    if asterune_log::is_engine_crate(name) {
        place
    } else {
        sanitize::location(&format!("/{}", path))
    }
}

fn is_game_code(place: &str) -> bool {
    place.starts_with("<path>")
}

pub fn occurred_at(file_name: &str) -> Option<u64> {
    let stamp = file_name.strip_prefix("crash-")?.get(..17)?;
    let number = |range: std::ops::Range<usize>| stamp.get(range)?.parse::<u64>().ok();
    let (year, month, day) = (number(0..4)?, number(5..7)?, number(8..10)?);
    let (hour, minute, second) = (number(11..13)?, number(13..15)?, number(15..17)?);
    Some(days_from_civil(year as i64, month, day)? * 86_400 + hour * 3600 + minute * 60 + second)
}

fn days_from_civil(year: i64, month: u64, day: u64) -> Option<u64> {
    if !(1..=12).contains(&month) || !(1..=31).contains(&day) {
        return None;
    }
    let year = if month <= 2 { year - 1 } else { year };
    let era = year.div_euclid(400);
    let year_of_era = year - era * 400;
    let month = month as i64;
    let day_of_year =
        (153 * (if month > 2 { month - 3 } else { month + 9 }) + 2) / 5 + day as i64 - 1;
    let day_of_era = year_of_era * 365 + year_of_era / 4 - year_of_era / 100 + day_of_year;
    u64::try_from(era * 146_097 + day_of_era - 719_468).ok()
}

pub fn is_report(file_name: &str) -> bool {
    file_name.starts_with("crash-") && file_name.ends_with(".log")
}

#[cfg(test)]
mod tests {
    use super::*;

    const PANIC: &str = "Asterune Studio 0.4.0\napplication asterune\nengine 0.4.0 (abc1234)\nlinux x86_64\ntelemetry 5f3a studio-bogus\nlogs /home/ada/.local/state/asterune/logs\n\npanic: index out of bounds: the len is 3 but the index is 7 in \"Kart Level\"\nthread: main\nat: crates/studio/src/document.rs:1402:18\n\n   0: std::backtrace_rs::backtrace::libunwind::trace\n             at /rustc/4d91de4e48198da2e33413efdcd9cd2cc0c46688/library/std/src/../../backtrace/src/backtrace/libunwind.rs:116:5\n   1: std::panicking::begin_panic_handler::{{closure}}\n   2: core::panicking::panic_bounds_check\n             at /rustc/4d91de4e48198da2e33413efdcd9cd2cc0c46688/library/core/src/panicking.rs:280:5\n   3: asterune_studio::document::StudioDocument::apply::h0123456789abcdef\n             at /home/ada/src/asterune/crates/studio/src/document.rs:1402:18\n   4: main\n\nLast 4 log lines:\n2026-12-05 10:11:10  INFO studio [crates/studio/src/host.rs:12]: Opened Secret: Kart\n2026-12-05 10:11:11  INFO script: my secret print\n2026-12-05 10:11:12 ERROR render.render.gfx [crates/render/src/render/gfx/device_health.rs:57]: Device lost while drawing \"Grandma\"\n2026-12-05 10:11:12  WARN winit.platform: Secret Kart\n";

    #[test]
    fn panic_report_reads_as_sanitized_crash() {
        let parsed = parse(
            "crash-2026-12-05-101112.log",
            PANIC,
            "install",
            &System::default(),
        )
        .expect("a marked report");
        assert_eq!(parsed.session, "5f3a");
        assert_eq!(
            parsed.surface,
            Surface::Editor,
            "an unknown surface is the editor"
        );
        let crash = parsed.crash;
        assert_eq!(crash.cause, Cause::Panic);
        assert_eq!(
            crash.message,
            "index out of bounds: the len is 3 but the index is 7 in \"…\""
        );
        assert_eq!(
            crash.location.as_deref(),
            Some("crates/studio/src/document.rs:1402:18")
        );
        assert_eq!(crash.thread.as_deref(), Some("main"));
        assert_eq!(crash.origin.product.version, "0.4.0");
        assert_eq!(crash.origin.product.commit, "abc1234");
        assert_eq!(
            crash.backtrace,
            vec![
                "asterune_studio::document::StudioDocument::apply @ crates/studio/src/document.rs:1402:18".to_owned(),
                "main".to_owned(),
            ],
            "the panic machinery is left off the top"
        );
        assert_eq!(
            crash.log,
            vec![
                "INFO studio: crates/studio/src/host.rs:12".to_owned(),
                "ERROR render.render.gfx: Device lost while drawing \"…\"".to_owned(),
                "WARN winit.platform: (text not sent)".to_owned(),
            ]
        );
        assert_eq!(crash.occurred_at, 1_796_465_472);
    }

    #[test]
    fn game_code_panic_omits_message_and_names() {
        for source in [
            "/home/ada/My Secret Kart/src/boss.rs:10:5",
            "src/boss.rs:10:5",
            "/home/ada/kart/crates/secret/src/boss.rs:10:5",
            "crates/secret/src/boss.rs:10:5",
        ] {
            let report = format!(
                "Asterune Studio 0.4.0\nengine 0.4.0 (abc)\ntelemetry 77 playtest debug\n\npanic: Grandma lost\nthread: secret\nat: {source}\n\n   0: secret_kart::boss::lose\n             at {source}\n   1: asterune_game_core::native::guarded\n             at ./crates/game-core/src/native.rs:9:1\n"
            );
            let crash = parse("crash-x.log", &report, "i", &System::default())
                .unwrap()
                .crash;
            assert_eq!(crash.message, "(panic in the game's own code)");
            assert_eq!(crash.location.as_deref(), Some("<path>.rs:10:5"));
            assert_eq!(crash.thread, None);
            assert_eq!(
                crash.backtrace,
                [
                    "(game code) @ <path>.rs:10:5",
                    "asterune_game_core::native::guarded @ crates/game-core/src/native.rs:9:1",
                ]
            );
        }
    }

    #[test]
    fn game_types_hidden_in_library_frames() {
        let report = "Asterune Studio 0.4.0\nengine 0.4.0 (abc)\ntelemetry 77 playtest debug\n\npanic: Grandma lost\nthread: main\nat: /home/ada/kart/src/boss.rs:10:5\n\n   0: secret_kart::boss::lose\n             at /home/ada/kart/src/boss.rs:10:5\n   1: <secret_kart::boss::lose as core::ops::function::FnOnce<()>>::call_once\n             at /rustc/58cf8f9c35b355199727627d07ae34a4e2846d67/library/core/src/ops/function.rs:250:5\n   2: rayon_core::join::<secret_kart::Boss, rayon_core::Job>\n             at /home/ada/.cargo/registry/src/index.crates.io-1949cf8c6b5b557f/rayon-core-1.13.0/src/lib.rs:9:1\n";
        let crash = parse("crash-x.log", report, "i", &System::default())
            .unwrap()
            .crash;
        assert_eq!(
            crash.backtrace,
            [
                "(game code) @ <path>.rs:10:5",
                "<(other crate) as core::ops::function::FnOnce<()>>::call_once @ 58cf8f9c35b355199727627d07ae34a4e2846d67/library/core/src/ops/function.rs:250:5",
                "rayon_core::join::<(other crate), rayon_core::Job> @ index.crates.io-1949cf8c6b5b557f/rayon-core-1.13.0/src/lib.rs:9:1",
            ]
        );
    }

    const SYMBOLIZED: &str = "Asterune Studio 26.1.0-beta.1\nengine 26.1.0-beta.1 (fda08d6120c2)\ntelemetry 9c editor release\n\npanic: index out of bounds: the len is 3 but the index is 7\nthread: main\nat: crates/studio/src/document.rs:1402:18\n\n   0: asterune_engine::diagnostics::describe_panic\n             at ./crates/engine/src/diagnostics.rs:344:36\n   1: asterune_engine::diagnostics::install::{closure#0}\n             at ./crates/engine/src/diagnostics.rs:150:29\n   2: <alloc::boxed::Box<dyn for<'a, 'b> core::ops::function::Fn<(&'a std::panic::PanicHookInfo<'b>,), Output = ()> + core::marker::Send + core::marker::Sync> as core::ops::function::Fn<(&std::panic::PanicHookInfo,)>>::call\n             at /rustc/58cf8f9c35b355199727627d07ae34a4e2846d67/library/alloc/src/boxed.rs:2334:9\n   3: std::panicking::panic_with_hook\n   4: std::panicking::panic_handler::{closure#0}\n   5: std::sys::backtrace::__rust_end_short_backtrace::<std::panicking::panic_handler::{closure#0}, !>\n   6: __rustc::rust_begin_unwind\n   7: core::panicking::panic_bounds_check\n   8: <asterune_studio::document::StudioDocument>::apply\n             at ./crates/studio/src/document.rs:1402:18\n   9: asterune_studio::host::Host::run_command\n             at ./crates/studio/src/host.rs:88:9\n  10: std::panicking::catch_unwind::<(), asterune_engine::diagnostics::guard::{closure#0}>\n  11: asterune_engine::diagnostics::guard::<()>\n             at ./crates/engine/src/diagnostics.rs:238:11\n  12: asterune_studio::main\n             at ./crates/studio/src/main.rs:19:5\n  13: std::panic::catch_unwind::<&dyn core::ops::function::Fn<(), Output = i32>, i32>\n  14: main\n";

    #[test]
    fn backtrace_trims_only_leading_runtime_frames() {
        let crash = parse("crash-x.log", SYMBOLIZED, "i", &System::default())
            .unwrap()
            .crash;
        assert_eq!(
            &crash.backtrace[..2],
            [
                "<asterune_studio::document::StudioDocument>::apply @ crates/studio/src/document.rs:1402:18",
                "asterune_studio::host::Host::run_command @ crates/studio/src/host.rs:88:9",
            ],
            "the panicking code survives the catch_unwind frames below it"
        );
        assert_eq!(crash.backtrace.last().map(String::as_str), Some("main"));
    }

    #[test]
    fn native_report_strips_addresses_and_requires_marker() {
        let native = "Asterune Studio 0.4.0\nengine 0.4.0 (abc1234)\ntelemetry 77 playtest release\n\nnative crash: SIGSEGV (invalid memory access) at address 0x00000000deadbeef\n";
        let parsed = parse(
            "crash-2026-12-05-101112-native-77.log",
            native,
            "i",
            &System::default(),
        )
        .unwrap();
        assert_eq!(parsed.surface, Surface::Playtest);
        assert_eq!(parsed.crash.origin.product.profile, "release");
        assert_eq!(parsed.crash.cause, Cause::Native);
        assert_eq!(parsed.crash.message, "SIGSEGV (invalid memory access)");
        assert!(
            parse(
                "crash-x.log",
                &native.replace("telemetry 77 playtest release\n", ""),
                "i",
                &System::default()
            )
            .is_none(),
            "a report written while crash reports were off stays on the machine"
        );
    }

    #[test]
    fn report_filename_encodes_time() {
        assert_eq!(occurred_at("crash-1970-01-01-000000.log"), Some(0));
        assert_eq!(
            occurred_at("crash-2024-02-29-000000-native-12.log"),
            Some(1_709_164_800)
        );
        assert_eq!(occurred_at("crash-junk.log"), None);
    }
}
