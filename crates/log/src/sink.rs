use asterune_platform::fs::File;
use std::io::Write;
use std::path::{Path, PathBuf};

use tracing::Level;

use crate::record::Record;

pub const KEEP_SESSIONS: usize = 10;

pub(crate) const SOFT_LIMIT: u64 = 16 * 1024 * 1024;

pub(crate) const HARD_LIMIT: u64 = 24 * 1024 * 1024;

pub(crate) struct FileSink {
    file: File,
    pub path: PathBuf,
    written: u64,
    full: bool,
    closed: bool,
}

impl FileSink {
    pub fn create(directory: &Path, program: &str, stamp: &str) -> std::io::Result<Self> {
        asterune_platform::fs::create_dir_all(directory)?;
        prune(directory, program, KEEP_SESSIONS.saturating_sub(1));
        let path = directory.join(format!(
            "{program}-{stamp}-{}.log",
            asterune_platform::process_id()
        ));
        Self::at(path)
    }

    pub fn at(path: PathBuf) -> std::io::Result<Self> {
        if let Some(parent) = path
            .parent()
            .filter(|parent| !parent.as_os_str().is_empty())
        {
            asterune_platform::fs::create_dir_all(parent)?;
        }
        let file = File::create(&path)?;
        Ok(Self {
            file,
            path,
            written: 0,
            full: false,
            closed: false,
        })
    }

    pub fn raw(&mut self, text: &str) {
        if self.closed {
            return;
        }
        if self.file.write_all(text.as_bytes()).is_ok() {
            self.written += text.len() as u64;
        }
    }

    pub fn write(&mut self, record: &Record) {
        if self.closed || (self.full && record.level > Level::WARN) {
            return;
        }
        let mut line = record.file_line();
        line.push('\n');
        if self.written + line.len() as u64 > HARD_LIMIT {
            self.closed = true;
            let _ = self.file.write_all(
                format!(
                    "Log file size limit reached ({} MiB); no further lines are written\n",
                    HARD_LIMIT >> 20
                )
                .as_bytes(),
            );
            return;
        }
        self.raw(&line);
        if !self.full && self.written > SOFT_LIMIT {
            self.full = true;
            self.raw(&format!(
                "Log file size limit reached ({} MiB); only warnings and errors are written from here\n",
                SOFT_LIMIT >> 20
            ));
        }
    }
}

pub(crate) fn prune(directory: &Path, program: &str, keep: usize) {
    let Ok(entries) = asterune_platform::fs::read_dir(directory) else {
        return;
    };
    let prefix = format!("{program}-");
    let mut sessions: Vec<PathBuf> = entries
        .filter_map(Result::ok)
        .map(|entry| entry.path())
        .filter(|path| {
            path.file_name()
                .and_then(|name| name.to_str())
                .and_then(|name| name.strip_prefix(&prefix))
                .is_some_and(|rest| {
                    rest.ends_with(".log") && rest.starts_with(|c: char| c.is_ascii_digit())
                })
        })
        .collect();
    if sessions.len() <= keep {
        return;
    }
    sessions.sort();
    let doomed = sessions.len() - keep;
    for path in sessions.into_iter().take(doomed) {
        let _ = asterune_platform::fs::remove_file(path);
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ConsoleFormat {
    Text,
    Json,
}

#[cfg_attr(target_family = "wasm", allow(dead_code))]
pub(crate) struct ConsoleSink {
    pub format: ConsoleFormat,
    pub color: bool,
}

impl ConsoleSink {
    pub fn new(format: ConsoleFormat) -> Self {
        use std::io::IsTerminal;
        let color = format == ConsoleFormat::Text
            && cfg!(unix)
            && std::env::var_os("NO_COLOR").is_none_or(|value| value.is_empty())
            && std::io::stderr().is_terminal();
        Self { format, color }
    }

    #[cfg(target_family = "wasm")]
    pub fn write(&self, record: &Record) {
        let line = record.console_line().into();
        match record.level {
            Level::ERROR => web_sys::console::error_1(&line),
            Level::WARN => web_sys::console::warn_1(&line),
            Level::INFO => web_sys::console::log_1(&line),
            Level::DEBUG | Level::TRACE => web_sys::console::debug_1(&line),
        }
    }

    #[cfg(not(target_family = "wasm"))]
    pub fn write(&self, record: &Record) {
        let mut line = match self.format {
            ConsoleFormat::Json => record.json().to_string(),
            ConsoleFormat::Text if self.color => colored(record),
            ConsoleFormat::Text => record.console_line(),
        };
        line.push('\n');
        let _ = std::io::stderr().lock().write_all(line.as_bytes());
    }
}

#[cfg(not(target_family = "wasm"))]
fn colored(record: &Record) -> String {
    let plain = record.console_line();
    let level = record.level_label();
    let color = match record.level {
        Level::ERROR => "\x1b[1;31m",
        Level::WARN => "\x1b[33m",
        Level::INFO => "\x1b[32m",
        Level::DEBUG => "\x1b[34m",
        Level::TRACE => "\x1b[2m",
    };
    let Some((stamp, rest)) = plain.split_once(' ') else {
        return plain;
    };
    let Some(rest) = rest.strip_prefix(level) else {
        return plain;
    };
    let area_end = rest.find(": ").map(|index| index + 1).unwrap_or(0);
    let (area, text) = rest.split_at(area_end);
    let text = if record.level <= Level::WARN {
        format!("{color}{text}\x1b[0m")
    } else {
        text.to_owned()
    };
    format!("\x1b[2m{stamp}\x1b[0m {color}{level}\x1b[0m\x1b[2m{area}\x1b[0m{text}")
}

#[cfg(target_os = "android")]
pub(crate) struct LogcatSink {
    tag: std::ffi::CString,
}

#[cfg(target_os = "android")]
impl LogcatSink {
    pub fn new(tag: &str) -> Self {
        Self {
            tag: std::ffi::CString::new(tag).unwrap_or_else(|_| c"Asterune".to_owned()),
        }
    }

    pub fn write(&self, record: &Record) {
        #[link(name = "log")]
        unsafe extern "C" {
            fn __android_log_write(
                priority: i32,
                tag: *const std::ffi::c_char,
                text: *const std::ffi::c_char,
            ) -> i32;
        }
        let priority = match record.level {
            Level::ERROR => 6,
            Level::WARN => 5,
            Level::INFO => 4,
            Level::DEBUG => 3,
            Level::TRACE => 2,
        };
        let text = format!("{}: {}", record.area, record.text()).replace('\0', " ");
        let Ok(text) = std::ffi::CString::new(text) else {
            return;
        };
        // Safety: both strings are NUL-terminated and outlive the call.
        unsafe {
            __android_log_write(priority, self.tag.as_ptr(), text.as_ptr());
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sessions_are_pruned_per_program() {
        let directory = asterune_testkit::scratch("log-prune");
        for day in 10..25 {
            asterune_platform::fs::write(
                directory.join(format!("studio-2026-11-{day}-120000-1.log")),
                "x",
            )
            .unwrap();
        }
        asterune_platform::fs::write(directory.join("studio-cli-2026-11-01-120000-1.log"), "x")
            .unwrap();
        asterune_platform::fs::write(directory.join("player-2026-11-01-120000-1.log"), "x")
            .unwrap();
        asterune_platform::fs::write(directory.join("crash-2026-11-01-120000.log"), "x").unwrap();
        prune(&directory, "studio", 4);
        let mut left: Vec<String> = asterune_platform::fs::read_dir(&directory)
            .unwrap()
            .map(|entry| entry.unwrap().file_name().to_string_lossy().into_owned())
            .collect();
        left.sort();
        assert_eq!(
            left,
            [
                "crash-2026-11-01-120000.log",
                "player-2026-11-01-120000-1.log",
                "studio-2026-11-21-120000-1.log",
                "studio-2026-11-22-120000-1.log",
                "studio-2026-11-23-120000-1.log",
                "studio-2026-11-24-120000-1.log",
                "studio-cli-2026-11-01-120000-1.log",
            ]
        );
    }

    #[test]
    fn full_log_keeps_problems_then_stops() {
        let directory = asterune_testkit::scratch("log-full");
        let mut sink = FileSink::at(directory.join("x.log")).unwrap();
        sink.written = SOFT_LIMIT;
        sink.write(&Record::new(
            Level::INFO,
            "asterune_engine",
            "kept: crosses the line",
        ));
        sink.write(&Record::new(Level::INFO, "asterune_engine", "dropped"));
        sink.write(&Record::new(Level::WARN, "asterune_engine", "warning kept"));
        sink.written = HARD_LIMIT;
        sink.write(&Record::new(
            Level::ERROR,
            "asterune_engine",
            "past the end",
        ));
        sink.write(&Record::new(Level::ERROR, "asterune_engine", "also past"));
        let text = asterune_platform::fs::read_to_string(directory.join("x.log")).unwrap();
        assert!(text.contains("kept: crosses the line"), "{text}");
        assert!(!text.contains("dropped"), "{text}");
        assert!(text.contains("warning kept"), "{text}");
        assert!(text.contains("only warnings and errors"), "{text}");
        assert!(text.contains("no further lines"), "{text}");
        assert!(!text.contains("past the end"), "{text}");
        assert_eq!(text.matches("no further lines").count(), 1, "{text}");
    }
}
