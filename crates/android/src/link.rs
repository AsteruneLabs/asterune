use std::io::Write as _;
use std::sync::mpsc::{self, Receiver, RecvTimeoutError};
use std::time::{Duration, Instant};

use asterune_bridge::launch::StudioLink;
use asterune_bridge::peer::RunLink;
use asterune_bridge::sealed::Reader;
use asterune_bridge::wire::{self, Line, Message, Stats, Stream};
use asterune_engine::remote;

use crate::stdio;

const BATCH_EVERY: Duration = Duration::from_millis(40);
const STATS_EVERY: Duration = Duration::from_secs(2);
const BACKLOG: usize = 20_000;

pub struct Linked {
    link: RunLink,
}

impl Linked {
    pub fn finish(self, reason: Option<String>) {
        std::thread::sleep(BATCH_EVERY * 3);
        let _ = self.link.send(&Message::Ended { reason }, &[]);
        self.link.close();
    }
}

pub fn connect(studio: &StudioLink) -> Option<Linked> {
    let (link, reader) = match RunLink::connect(studio) {
        Ok(connected) => connected,
        Err(error) => {
            tracing::warn!("Studio did not answer ({error:#}); running without Studio");
            return None;
        }
    };
    let stdin = match stdio::feed_stdin() {
        Ok(stdin) => Some(stdin),
        Err(error) => {
            tracing::warn!("Studio controls unavailable: {error}");
            None
        }
    };

    let (lines, pending) = mpsc::channel::<Line>();
    stdio::listen(move |stream, text| {
        let _ = lines.send(Line {
            stream: match stream {
                stdio::Stream::Out => Stream::Out,
                stdio::Stream::Err => Stream::Err,
            },
            text: text.to_owned(),
        });
    });
    {
        let link = link.clone();
        let _ = std::thread::Builder::new()
            .name("studio-send".into())
            .spawn(move || send_loop(link, pending));
    }
    {
        let link = link.clone();
        let _ = std::thread::Builder::new()
            .name("studio-receive".into())
            .spawn(move || receive_loop(link, reader, stdin));
    }
    Some(Linked { link })
}

fn send_loop(link: RunLink, pending: Receiver<Line>) {
    let mut batch: Vec<Line> = Vec::new();
    let mut last_stats = Instant::now();
    loop {
        match pending.recv_timeout(BATCH_EVERY) {
            Ok(line) => {
                batch.push(line);
                while batch.len() < BACKLOG {
                    match pending.try_recv() {
                        Ok(line) => batch.push(line),
                        Err(_) => break,
                    }
                }
            }
            Err(RecvTimeoutError::Timeout) => {}
            Err(RecvTimeoutError::Disconnected) => return,
        }
        if !batch.is_empty() {
            let lines = std::mem::take(&mut batch);
            if link.send(&Message::Lines { lines }, &[]).is_err() {
                return;
            }
        }
        if last_stats.elapsed() >= STATS_EVERY {
            last_stats = Instant::now();
            if link.send(&Message::Stats { stats: stats() }, &[]).is_err() {
                return;
            }
        }
    }
}

fn stats() -> Stats {
    let (fps, frame_ms) = remote::frame_stats();
    Stats {
        fps: (fps > 0.0).then_some(fps),
        frame_ms: (frame_ms > 0.0).then_some(frame_ms),
        memory_mb: resident_mb(),
        ..Stats::default()
    }
}

fn resident_mb() -> Option<f32> {
    let statm = std::fs::read_to_string("/proc/self/statm").ok()?;
    let pages: f64 = statm.split_whitespace().nth(1)?.parse().ok()?;
    // SAFETY: sysconf has no preconditions.
    let page = unsafe { libc::sysconf(libc::_SC_PAGESIZE) };
    Some((pages * page.max(4096) as f64 / (1024.0 * 1024.0)) as f32)
}

fn receive_loop(link: RunLink, mut reader: Reader, mut stdin: Option<std::fs::File>) {
    loop {
        let frame = match wire::read_frame(&mut reader) {
            Ok(Some(frame)) => frame,
            Ok(None) | Err(_) => {
                return;
            }
        };
        match frame.message {
            Message::Control { line } => {
                if let Some(pipe) = stdin.as_mut()
                    && (writeln!(pipe, "{line}").is_err() || pipe.flush().is_err())
                {
                    stdin = None;
                }
            }
            Message::Stop { .. } => {
                tracing::info!("Run stopped by Studio");
                remote::request_exit();
            }
            Message::Screenshot { id } => {
                let link = link.clone();
                remote::request_screenshot(move |result| {
                    let _ = std::thread::Builder::new()
                        .name("studio-screenshot".into())
                        .spawn(move || {
                            match result.and_then(|pixels| {
                                remote::encode_png(&pixels).map(|png| (pixels.0, pixels.1, png))
                            }) {
                                Ok((width, height, png)) => {
                                    let _ = link.send(
                                        &Message::ScreenshotTaken { id, width, height },
                                        &png,
                                    );
                                }
                                Err(error) => tracing::warn!("Screenshot failed: {error}"),
                            }
                        });
                });
            }
            Message::Ping { at } => {
                let _ = link.send(&Message::Pong { at }, &[]);
            }
            _ => {}
        }
    }
}
