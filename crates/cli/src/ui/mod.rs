pub mod progress;
pub mod prompt;
pub mod style;
pub mod term;
pub mod text;
pub mod widgets;

use std::borrow::Cow;
use std::io::Write;
use std::sync::OnceLock;

pub use style::ColorLevel;
use term::Stream;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ColorChoice {
    Auto,
    Always,
    Never,
}

impl ColorChoice {
    pub fn parse(value: &str) -> Option<ColorChoice> {
        match value {
            "auto" => Some(ColorChoice::Auto),
            "always" => Some(ColorChoice::Always),
            "never" => Some(ColorChoice::Never),
            _ => None,
        }
    }
}

#[derive(Debug)]
pub struct Ui {
    pub level: ColorLevel,
    pub out_color: bool,
    pub err_color: bool,
    pub out_tty: bool,
    pub err_tty: bool,
    pub in_tty: bool,
    pub unicode: bool,
    pub light: bool,
    pub quiet: bool,
    pub verbose: bool,
}

impl Ui {
    pub fn interactive(&self) -> bool {
        self.err_tty && !self.quiet
    }

    pub fn out_width(&self) -> Option<usize> {
        self.out_tty.then(|| term::width(Stream::Out)).flatten()
    }

    pub fn page_width(&self) -> usize {
        self.out_width().unwrap_or(88).min(96)
    }

    pub fn err_width(&self) -> usize {
        if self.err_tty {
            term::width(Stream::Err).unwrap_or(80)
        } else {
            80
        }
    }

    pub fn glyphs(&self) -> &'static widgets::Glyphs {
        if self.unicode {
            &widgets::UNICODE
        } else {
            &widgets::ASCII
        }
    }
}

static UI: OnceLock<Ui> = OnceLock::new();

pub fn init(choice: ColorChoice, quiet: bool, verbose: bool) {
    let _ = UI.set(detect(choice, quiet, verbose));
    let ui = ui();
    if ui.err_tty || ui.in_tty {
        term::install_restore_on_interrupt();
    }
}

pub fn ui() -> &'static Ui {
    UI.get_or_init(|| detect(ColorChoice::Auto, false, false))
}

fn env_set(name: &str) -> bool {
    std::env::var_os(name).is_some_and(|value| !value.is_empty() && value != "0")
}

fn detect(choice: ColorChoice, quiet: bool, verbose: bool) -> Ui {
    let out_tty = term::is_terminal(Stream::Out);
    let err_tty = term::is_terminal(Stream::Err);
    let in_tty = term::is_terminal(Stream::In);
    let term_name = std::env::var("TERM").unwrap_or_default();
    let dumb = term_name == "dumb";
    let forced =
        choice == ColorChoice::Always || (choice == ColorChoice::Auto && env_set("CLICOLOR_FORCE"));
    let refused =
        choice == ColorChoice::Never || (choice == ColorChoice::Auto && env_set("NO_COLOR"));
    let wanted = !refused && (forced || ((out_tty || err_tty) && !dumb));
    let ansi = wanted && ((out_tty || err_tty) && term::enable_ansi() || forced);
    let level = if !ansi {
        ColorLevel::None
    } else {
        color_level(&term_name)
    };
    let keeps = |tty: bool| level != ColorLevel::None && (forced || (tty && !dumb));
    Ui {
        level,
        out_color: keeps(out_tty),
        err_color: keeps(err_tty),
        out_tty,
        err_tty,
        in_tty,
        unicode: unicode(&term_name),
        light: light_background(),
        quiet,
        verbose,
    }
}

fn color_level(term_name: &str) -> ColorLevel {
    let colorterm = std::env::var("COLORTERM").unwrap_or_default();
    let program = std::env::var("TERM_PROGRAM").unwrap_or_default();
    if colorterm.eq_ignore_ascii_case("truecolor")
        || colorterm.eq_ignore_ascii_case("24bit")
        || std::env::var_os("WT_SESSION").is_some()
        || matches!(
            program.as_str(),
            "iTerm.app" | "WezTerm" | "vscode" | "ghostty" | "Hyper" | "zed"
        )
        || ["kitty", "alacritty", "foot", "wezterm", "ghostty", "direct"]
            .iter()
            .any(|known| term_name.contains(known))
        || cfg!(windows)
    {
        ColorLevel::TrueColor
    } else if term_name.contains("256") || program == "Apple_Terminal" {
        ColorLevel::Ansi256
    } else if term_name == "linux" {
        ColorLevel::Ansi16
    } else {
        ColorLevel::Ansi256
    }
}

fn unicode(term_name: &str) -> bool {
    if cfg!(windows) || term_name == "linux" {
        return cfg!(windows);
    }
    let locale = ["LC_ALL", "LC_CTYPE", "LANG"]
        .iter()
        .find_map(|name| std::env::var(name).ok().filter(|value| !value.is_empty()));
    match locale {
        Some(locale) => {
            let locale = locale.to_ascii_lowercase();
            locale.contains("utf-8") || locale.contains("utf8")
        }
        None => true,
    }
}

fn light_background() -> bool {
    match asterune_env::THEME.string().as_deref() {
        Some("light") => return true,
        Some("dark") => return false,
        _ => {}
    }
    std::env::var("COLORFGBG")
        .ok()
        .and_then(|value| value.rsplit(';').next()?.parse::<u8>().ok())
        .is_some_and(|background| matches!(background, 7 | 9..=15))
}

pub fn out_line(line: &str) {
    write_line(Stream::Out, line, true);
}

pub fn err_line(line: &str) {
    write_line(Stream::Err, line, true);
}

pub fn out_lines(lines: impl IntoIterator<Item = impl AsRef<str>>) {
    for line in lines {
        out_line(line.as_ref());
    }
}

pub fn err_lines(lines: impl IntoIterator<Item = impl AsRef<str>>) {
    for line in lines {
        err_line(line.as_ref());
    }
}

pub fn out_text(text: &str) {
    write_line(Stream::Out, text, false);
}

pub fn err_text(text: &str) {
    write_line(Stream::Err, text, false);
}

pub fn err_raw(frame: &str) {
    write_raw(Stream::Err, frame, false);
}

pub fn for_stream(stream: Stream, text: &str) -> Cow<'_, str> {
    let ui = ui();
    let color = match stream {
        Stream::Out => ui.out_color,
        Stream::Err | Stream::In => ui.err_color,
    };
    if color {
        Cow::Borrowed(text)
    } else {
        text::strip_ansi(text)
    }
}

fn write_line(stream: Stream, text: &str, newline: bool) {
    write_raw(stream, &for_stream(stream, text), newline);
}

fn write_raw(stream: Stream, text: &str, newline: bool) {
    fn emit(mut to: impl Write, text: &str, newline: bool) -> std::io::Result<()> {
        to.write_all(text.as_bytes())?;
        if newline {
            to.write_all(b"\n")?;
        }
        to.flush()
    }
    progress::suspended(|| {
        let result = match stream {
            Stream::Out => emit(std::io::stdout().lock(), text, newline),
            Stream::Err | Stream::In => emit(std::io::stderr().lock(), text, newline),
        };
        if let Err(error) = result
            && error.kind() == std::io::ErrorKind::BrokenPipe
        {
            std::process::exit(0);
        }
    });
}

#[macro_export]
macro_rules! outln {
    () => { $crate::ui::out_line("") };
    ($($arg:tt)*) => { $crate::ui::out_line(&format!($($arg)*)) };
}

#[macro_export]
macro_rules! errln {
    () => { $crate::ui::err_line("") };
    ($($arg:tt)*) => { $crate::ui::err_line(&format!($($arg)*)) };
}

#[macro_export]
macro_rules! say {
    () => {
        $crate::say!("")
    };
    ($($arg:tt)*) => {
        if !$crate::ui::ui().quiet {
            $crate::ui::err_line(&format!($($arg)*))
        }
    };
}
