use asterune_platform::time::{Duration, Instant};
use std::borrow::Cow;
use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::fmt;
use std::panic::Location;

use super::SystemId;

pub struct Error {
    error: Box<dyn std::error::Error + Send + Sync + 'static>,
    at: Origin,
}

enum Origin {
    Raised(&'static Location<'static>),
    Panic {
        file: String,
        line: u32,
        column: u32,
        frames: Vec<String>,
    },
    Unknown,
}

impl<E> From<E> for Error
where
    E: Into<Box<dyn std::error::Error + Send + Sync + 'static>>,
{
    #[track_caller]
    fn from(error: E) -> Self {
        Self {
            error: error.into(),
            at: Origin::Raised(Location::caller()),
        }
    }
}

impl Error {
    #[track_caller]
    pub fn msg(message: impl fmt::Display) -> Self {
        Self::from(message.to_string())
    }

    pub fn location(&self) -> Option<(&str, u32, u32)> {
        match &self.at {
            Origin::Raised(at) => Some((at.file(), at.line(), at.column())),
            Origin::Panic {
                file, line, column, ..
            } => Some((file.as_str(), *line, *column)),
            Origin::Unknown => None,
        }
    }

    pub fn is_panic(&self) -> bool {
        matches!(self.at, Origin::Panic { .. })
    }

    pub fn frames(&self) -> &[String] {
        match &self.at {
            Origin::Panic { frames, .. } => frames,
            _ => &[],
        }
    }

    pub fn downcast_ref<T: std::error::Error + 'static>(&self) -> Option<&T> {
        self.error.downcast_ref()
    }

    pub fn into_boxed(self) -> Box<dyn std::error::Error + Send + Sync + 'static> {
        self.error
    }

    pub fn located(&self) -> String {
        match self.location() {
            Some((file, line, column)) => {
                format!("{} ({}:{line}:{column})", self.error, short_path(file))
            }
            None => self.error.to_string(),
        }
    }
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        fmt::Display::fmt(&self.error, f)
    }
}

impl fmt::Debug for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.located())
    }
}

pub fn short_path(file: &str) -> Cow<'_, str> {
    thread_local! {
        static PROJECT: Option<String> = asterune_env::PROJECT
            .path()
            .and_then(|path| asterune_fs::canonicalize(&path).ok())
            .map(|path| path.to_string_lossy().replace('\\', "/"));
    }
    let normal = file.replace('\\', "/");
    PROJECT.with(|project| {
        if let Some(project) = project
            && let Some(inside) = normal.strip_prefix(project.as_str())
        {
            return Cow::Owned(inside.trim_start_matches('/').to_owned());
        }
        if normal == file {
            Cow::Borrowed(file)
        } else {
            Cow::Owned(normal)
        }
    })
}

thread_local! {
    static CATCHING: Cell<u32> = const { Cell::new(0) };
    static CAUGHT: RefCell<Option<Caught>> = const { RefCell::new(None) };
}

struct Caught {
    message: String,
    file: String,
    line: u32,
    column: u32,
    backtrace: std::backtrace::Backtrace,
}

pub fn catching_panics() -> bool {
    CATCHING.get() > 0
}

fn install_hook() {
    static HOOK: std::sync::Once = std::sync::Once::new();
    HOOK.call_once(|| {
        let previous = std::panic::take_hook();
        std::panic::set_hook(Box::new(move |info| {
            if !catching_panics() {
                return previous(info);
            }
            let (file, line, column) = info.location().map_or((String::new(), 0, 0), |at| {
                (at.file().to_owned(), at.line(), at.column())
            });
            CAUGHT.set(Some(Caught {
                message: payload_text(info.payload()),
                file,
                line,
                column,
                backtrace: std::backtrace::Backtrace::force_capture(),
            }));
        }));
    });
}

fn payload_text(payload: &(dyn std::any::Any + Send)) -> String {
    payload
        .downcast_ref::<&str>()
        .map(|text| (*text).to_owned())
        .or_else(|| payload.downcast_ref::<String>().cloned())
        .unwrap_or_else(|| "a panic with no message".to_owned())
}

pub fn guarded<T>(run: impl FnOnce() -> super::Result<T>) -> super::Result<T> {
    install_hook();
    CATCHING.set(CATCHING.get() + 1);
    let outcome = std::panic::catch_unwind(std::panic::AssertUnwindSafe(run));
    CATCHING.set(CATCHING.get() - 1);
    match outcome {
        Ok(result) => result,
        Err(payload) => {
            let caught = CAUGHT.take();
            let (message, file, line, column, frames) = match caught {
                Some(caught) => (
                    caught.message,
                    caught.file,
                    caught.line,
                    caught.column,
                    game_frames(&caught.backtrace.to_string()),
                ),
                None => (
                    payload_text(payload.as_ref()),
                    String::new(),
                    0,
                    0,
                    Vec::new(),
                ),
            };
            Err(Error {
                error: message.into(),
                at: if file.is_empty() {
                    Origin::Unknown
                } else {
                    Origin::Panic {
                        file,
                        line,
                        column,
                        frames,
                    }
                },
            })
        }
    }
}

pub(crate) fn game_frames(backtrace: &str) -> Vec<String> {
    let mut frames = Vec::new();
    let mut lines = backtrace.lines().peekable();
    while let Some(line) = lines.next() {
        let Some((number, function)) = line.trim().split_once(": ") else {
            continue;
        };
        if number.parse::<u32>().is_err() {
            continue;
        }
        let Some(at) = lines
            .peek()
            .and_then(|next| next.trim().strip_prefix("at "))
            .map(str::to_owned)
        else {
            continue;
        };
        lines.next();
        let function = function.trim();
        let engine = [
            "std::",
            "core::",
            "alloc::",
            "asterune",
            "<asterune",
            "__rust",
            "rust_",
            "<alloc::",
            "<core::",
            "<std::",
            "tracing",
            "serde",
            "hashbrown::",
        ]
        .iter()
        .any(|prefix| function.starts_with(prefix));
        let foreign = at.starts_with("/rustc/")
            || at.contains("/.cargo/registry/")
            || at.contains("/.cargo/git/")
            || at.contains("/rustlib/")
            || at.contains("/crates/game-core/")
            || at.contains("/crates/asterune/")
            || at.contains("/crates/core-scripts/");
        if engine || foreign {
            continue;
        }
        let function = match function.rsplit_once("::h") {
            Some((name, hash))
                if hash.len() == 16 && hash.chars().all(|c| c.is_ascii_hexdigit()) =>
            {
                name
            }
            _ => function,
        };
        frames.push(format!("{function} ({})", short_path(&at)));
        if frames.len() == 8 {
            break;
        }
    }
    frames
}

pub const PANICS_TO_PAUSE: u32 = 3;

const ERROR_BUDGET: usize = 16;

const REPEAT_EVERY: Duration = Duration::from_secs(5);

#[derive(Default)]
pub(crate) struct Failures {
    systems: HashMap<SystemId, Health>,
    summed: Option<Instant>,
}

#[derive(Default)]
struct Health {
    seen: Vec<(String, u64)>,
    dropped: u64,
    panics_in_a_row: u32,
    paused: bool,
}

pub(crate) struct Reported {
    pub(crate) text: String,
    #[cfg_attr(not(test), allow(dead_code))]
    pub(crate) paused: bool,
}

impl Failures {
    pub(crate) fn paused(&self, system: SystemId) -> bool {
        self.systems
            .get(&system)
            .is_some_and(|health| health.paused)
    }

    pub(crate) fn paused_systems(&self) -> Vec<SystemId> {
        let mut paused: Vec<SystemId> = self
            .systems
            .iter()
            .filter(|(_, health)| health.paused)
            .map(|(id, _)| *id)
            .collect();
        paused.sort();
        paused
    }

    pub(crate) fn of(&self, system: SystemId) -> Vec<(String, u64)> {
        self.systems
            .get(&system)
            .map(|health| {
                health
                    .seen
                    .iter()
                    .map(|(text, count)| (text.clone(), count + 1))
                    .collect()
            })
            .unwrap_or_default()
    }

    pub(crate) fn ran(&mut self, system: SystemId) {
        if let Some(health) = self.systems.get_mut(&system) {
            health.panics_in_a_row = 0;
        }
    }

    pub(crate) fn report(&mut self, system: SystemId, error: &Error) -> Reported {
        let health = self.systems.entry(system).or_default();
        let text = describe(system, error);
        let mut paused = false;
        if error.is_panic() {
            health.panics_in_a_row += 1;
            if health.panics_in_a_row >= PANICS_TO_PAUSE && !health.paused {
                health.paused = true;
                paused = true;
            }
        } else {
            health.panics_in_a_row = 0;
        }
        let headline = text.lines().next().unwrap_or_default().to_owned();
        let known = health.seen.iter().position(|(seen, _)| *seen == headline);
        match known {
            Some(index) => health.seen[index].1 += 1,
            None if health.seen.len() < ERROR_BUDGET => {
                health.seen.push((headline, 0));
                tracing::error!(target: asterune_log::SCRIPT, "{text}");
            }
            None => health.dropped += 1,
        }
        if paused {
            tracing::warn!(
                target: asterune_log::SCRIPT,
                "{system} is paused: it panicked {PANICS_TO_PAUSE} times in a row. It runs again once the game is built again (save an edit)."
            );
        }
        Reported { text, paused }
    }

    pub(crate) fn sum_up(&mut self, now: Instant) {
        let due = self
            .summed
            .is_none_or(|summed| now.duration_since(summed) >= REPEAT_EVERY);
        if !due {
            return;
        }
        let since = self
            .summed
            .replace(now)
            .map_or(REPEAT_EVERY, |summed| now.duration_since(summed));
        let mut ids: Vec<&SystemId> = self.systems.keys().collect();
        ids.sort();
        for id in ids {
            let health = &self.systems[id];
            for (headline, count) in &health.seen {
                if *count > 0 {
                    tracing::error!(
                        target: asterune_log::SCRIPT,
                        "{headline} (×{count} more in {} s)",
                        since.as_secs().max(1)
                    );
                }
            }
        }
        for health in self.systems.values_mut() {
            for (_, count) in &mut health.seen {
                *count = 0;
            }
        }
    }
}

pub(crate) fn describe(system: SystemId, error: &Error) -> String {
    let verb = if error.is_panic() {
        "panicked"
    } else {
        "failed"
    };
    let mut text = match error.location() {
        Some((file, line, column)) => {
            format!(
                "{system} {verb} at {}:{line}:{column}: {error}",
                short_path(file)
            )
        }
        None => format!("{system} {verb}: {error}"),
    };
    for frame in error.frames() {
        text.push_str("\n    in ");
        text.push_str(frame);
    }
    text
}

#[cfg(test)]
mod tests {
    use super::*;

    fn fails() -> super::super::Result {
        let missing: Option<u32> = None;
        missing.ok_or("no player")?;
        Ok(())
    }

    #[test]
    fn error_includes_source_location() {
        let failing_line = line!() + 2;
        let probe = || -> super::super::Result {
            None::<()>.ok_or("no player")?;
            Ok(())
        };
        let error = probe().unwrap_err();
        let (file, line, _) = error.location().unwrap();
        assert_eq!(file, file!());
        assert_eq!(line, failing_line);
        assert_eq!(error.to_string(), "no player");
        assert!(
            error.located().starts_with("no player ("),
            "{}",
            error.located()
        );
    }

    #[test]
    fn panic_capture_includes_location() {
        let result: super::super::Result = guarded(|| panic!("the floor is lava"));
        let error = result.unwrap_err();
        assert!(error.is_panic());
        assert_eq!(error.to_string(), "the floor is lava");
        let (file, ..) = error.location().unwrap();
        assert!(file.ends_with("error.rs"), "{file}");
        assert!(!catching_panics());
        assert_eq!(guarded(|| Ok(4)).unwrap(), 4);
    }

    #[test]
    fn repeats_are_counted_and_panics_pause() {
        let id = SystemId::new("game.score").unwrap();
        let mut failures = Failures::default();
        let error = fails().unwrap_err();
        for _ in 0..10 {
            failures.report(id, &error);
        }
        let reports = failures.of(id);
        assert_eq!(reports.len(), 1, "a single failure in the profiler");
        assert_eq!(reports[0].1, 10, "all ten occurrences counted");
        failures.sum_up(Instant::now());
        assert_eq!(failures.of(id), [(reports[0].0.clone(), 1)]);
        let panic = guarded::<()>(|| panic!("boom")).unwrap_err();
        assert!(!failures.report(id, &panic).paused);
        failures.ran(id);
        assert!(
            !failures.report(id, &panic).paused,
            "a run between starts again"
        );
        assert!(!failures.report(id, &panic).paused);
        assert!(failures.report(id, &panic).paused, "three in a row");
        assert!(failures.paused(id));
        assert_eq!(failures.paused_systems(), [id]);
    }

    #[test]
    fn backtrace_preserves_game_frames() {
        let backtrace = "   0: std::backtrace::Backtrace::force_capture\n             at /rustc/abc/library/std/src/backtrace.rs:312:13\n   1: asterune_game_core::native::error::install_hook::{{closure}}\n             at /sdk/crates/game-core/src/native/error.rs:10:5\n   2: game::server::score::h0123456789abcdef\n             at /home/me/my-game/game/src/server.rs:42:5\n   3: core::ops::function::FnMut::call_mut\n             at /rustc/abc/library/core/src/ops/function.rs:166:5\n";
        assert_eq!(
            game_frames(backtrace),
            ["game::server::score (/home/me/my-game/game/src/server.rs:42:5)"]
        );
    }
}
