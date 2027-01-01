use std::io::Write;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::{Duration, Instant};

use super::style::{self, ColorLevel, Style};
use super::{term, text, ui};

const TICK: Duration = Duration::from_millis(80);

struct State {
    label: String,
    detail: String,
    done: usize,
    total: usize,
    started: Instant,
    frame: usize,
    drawn: bool,
}

struct Shared {
    state: Mutex<State>,
    stop: AtomicBool,
}

static ACTIVE: Mutex<Option<Arc<Shared>>> = Mutex::new(None);

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(|poison| poison.into_inner())
}

pub struct Progress {
    shared: Option<Arc<Shared>>,
    ticker: Option<std::thread::JoinHandle<()>>,
    started: Instant,
}

impl Progress {
    pub fn start(label: impl Into<String>) -> Progress {
        let started = Instant::now();
        if !ui().interactive() {
            return Progress {
                shared: None,
                ticker: None,
                started,
            };
        }
        let shared = Arc::new(Shared {
            state: Mutex::new(State {
                label: label.into(),
                detail: String::new(),
                done: 0,
                total: 0,
                started,
                frame: 0,
                drawn: false,
            }),
            stop: AtomicBool::new(false),
        });
        {
            let mut active = lock(&ACTIVE);
            if let Some(previous) = active.take() {
                previous.stop.store(true, Ordering::SeqCst);
                clear(&mut lock(&previous.state));
            }
            *active = Some(shared.clone());
        }
        term::hide_cursor();
        let ticking = shared.clone();
        let ticker = std::thread::spawn(move || {
            while !ticking.stop.load(Ordering::SeqCst) {
                {
                    let mut state = lock(&ticking.state);
                    if ticking.stop.load(Ordering::SeqCst) {
                        break;
                    }
                    state.frame = state.frame.wrapping_add(1);
                    draw(&mut state);
                }
                std::thread::sleep(TICK);
            }
        });
        Progress {
            shared: Some(shared),
            ticker: Some(ticker),
            started,
        }
    }

    pub fn set_label(&self, label: impl Into<String>) {
        if let Some(shared) = &self.shared {
            let mut state = lock(&shared.state);
            state.label = label.into();
            state.done = 0;
            state.total = 0;
            state.detail.clear();
            draw(&mut state);
        }
    }

    pub fn set_detail(&self, detail: impl Into<String>) {
        if let Some(shared) = &self.shared {
            lock(&shared.state).detail = detail.into();
        }
    }

    pub fn set(&self, done: usize, total: usize) {
        if let Some(shared) = &self.shared {
            let mut state = lock(&shared.state);
            state.done = done;
            state.total = total;
        }
    }

    pub fn finish(mut self) -> Duration {
        self.stop();
        self.started.elapsed()
    }

    fn stop(&mut self) {
        let Some(shared) = self.shared.take() else {
            return;
        };
        shared.stop.store(true, Ordering::SeqCst);
        {
            let mut active = lock(&ACTIVE);
            if active
                .as_ref()
                .is_some_and(|active| Arc::ptr_eq(active, &shared))
            {
                *active = None;
            }
            clear(&mut lock(&shared.state));
        }
        if let Some(ticker) = self.ticker.take() {
            let _ = ticker.join();
        }
        term::show_cursor();
    }
}

impl Drop for Progress {
    fn drop(&mut self) {
        self.stop();
    }
}

pub fn suspended<R>(write: impl FnOnce() -> R) -> R {
    let active = lock(&ACTIVE);
    let Some(shared) = active.as_ref() else {
        drop(active);
        return write();
    };
    let mut state = lock(&shared.state);
    clear(&mut state);
    let result = write();
    draw(&mut state);
    result
}

fn clear(state: &mut State) {
    if state.drawn {
        emit("\r\x1b[2K");
        state.drawn = false;
    }
}

fn emit(text: &str) {
    let mut err = std::io::stderr().lock();
    let _ = err.write_all(text.as_bytes());
    let _ = err.flush();
}

fn draw(state: &mut State) {
    let line = render(state, ui().err_width());
    let line = if ui().err_color {
        line
    } else {
        text::strip_ansi(&line).into_owned()
    };
    emit(&format!("\r\x1b[2K{line}"));
    state.drawn = true;
}

fn render(state: &State, width: usize) -> String {
    let g = ui().glyphs();
    let spinner = g.spinner[state.frame % g.spinner.len()];
    let mut line = format!(
        "  {} {}",
        style::accent(spinner),
        style::strong(&state.label)
    );
    let elapsed = state.started.elapsed();
    let clock = if elapsed >= Duration::from_secs(1) {
        format!("  {}", style::faint(text::duration(elapsed)))
    } else {
        String::new()
    };
    if state.total > 0 {
        let bar_width = width.saturating_sub(text::width(&line) + 40).clamp(10, 28);
        line.push_str("  ");
        line.push_str(&bar(state.done, state.total, bar_width));
        line.push_str(&format!(
            " {}",
            style::faint(format!("{}/{}", state.done, state.total))
        ));
    }
    let room = width
        .saturating_sub(1)
        .saturating_sub(text::width(&line) + text::width(&clock) + 2);
    if !state.detail.is_empty() && room > 6 {
        line.push_str("  ");
        line.push_str(&style::muted(text::truncate(&state.detail, room)).to_string());
    }
    line.push_str(&clock);
    text::truncate(&line, width.saturating_sub(1))
}

pub fn bar(done: usize, total: usize, width: usize) -> String {
    let g = ui().glyphs();
    let ui = ui();
    let fraction = if total == 0 {
        0.0
    } else {
        (done as f64 / total as f64).clamp(0.0, 1.0)
    };
    let filled = (fraction * width as f64).floor() as usize;
    let mut out = String::new();
    for cell in 0..filled {
        if ui.level == ColorLevel::TrueColor {
            let t = cell as f32 / width.max(1) as f32;
            let from = if ui.light {
                style::VIOLET_3.light
            } else {
                style::VIOLET_2.dark
            };
            let to = if ui.light {
                style::ACCENT.light
            } else {
                style::ACCENT.dark
            };
            let rgb = from.mix(to, t);
            out.push_str(&format!(
                "\x1b[{}m{}",
                style::rgb_code(rgb, ui.level, false),
                g.bar_full
            ));
        } else {
            out.push_str(&Style::fg(style::ACCENT).prefix());
            out.push_str(g.bar_full);
        }
    }
    let mut rest = width - filled;
    if filled > 0 && rest > 0 {
        out.push_str(&Style::fg(style::ACCENT).prefix());
        out.push_str(g.bar_tip);
        rest -= 1;
    }
    if ui.level != ColorLevel::None {
        out.push_str(&Style::fg(style::LINE).prefix());
    }
    out.push_str(&g.bar_empty.repeat(rest));
    if ui.level != ColorLevel::None {
        out.push_str("\x1b[0m");
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn progress_bar_preserves_requested_width() {
        for (done, total) in [(0, 10), (3, 10), (10, 10), (11, 10), (0, 0)] {
            assert_eq!(text::width(&bar(done, total, 20)), 20, "{done}/{total}");
        }
    }
}
