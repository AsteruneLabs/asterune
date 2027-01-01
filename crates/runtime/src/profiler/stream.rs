//! Frames on the log pipe, batched.
//!
//! Every ~100 ms a streaming process prints one line behind its log pipe
//! prefix:
//!
//! ```text
//! {"profile":{"epoch":3,"header":{...},"dict":{...},"frames":[{...},...]}}
//! ```
//!
//! `epoch` changes whenever the stream starts over (the settings changed), and
//! the first batch of an epoch carries the `header`: which timing tracks,
//! GPU passes and counters a frame's arrays hold, in order. `dict` carries the
//! sampler's new functions, call nodes and scope labels. A frame is
//!
//! ```text
//! {"i":frame,"t":ms since the epoch began,"dt":ms since the last frame,
//!  "cpu":ms of work,"k":[track ms],"g":[gpu pass ms]|null,"c":[counter],
//!  "s":[[node,µs,samples]],"l":[[function,line,µs]],"m":[[label,µs,count]],
//!  "z":[[label,start µs,µs,depth]]}
//! ```
//!
//! with the sampler's arrays left out when empty.

use asterune_platform::time::{Duration, Instant};
use std::fmt::Write as _;

use super::{control, sampler};
use crate::log_pipe;

const FLUSH_EVERY: Duration = Duration::from_millis(100);
const MAX_BATCH: usize = 240;

#[derive(Clone, Debug, PartialEq, serde::Serialize)]
pub struct TrackSpec {
    pub id: String,
    pub label: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub parent: Option<String>,
    pub category: &'static str,
}

impl TrackSpec {
    pub fn new(id: impl Into<String>, label: impl Into<String>, category: &'static str) -> Self {
        Self {
            id: id.into(),
            label: label.into(),
            parent: None,
            category,
        }
    }

    pub fn under(mut self, parent: impl Into<String>) -> Self {
        self.parent = Some(parent.into());
        self
    }
}

#[derive(Clone, Debug, PartialEq, serde::Serialize)]
pub struct CounterSpec {
    pub id: String,
    pub label: String,
    pub unit: &'static str,
    pub group: &'static str,
}

impl CounterSpec {
    pub fn new(
        id: impl Into<String>,
        label: impl Into<String>,
        unit: &'static str,
        group: &'static str,
    ) -> Self {
        Self {
            id: id.into(),
            label: label.into(),
            unit,
            group,
        }
    }
}

#[derive(Clone, Debug, Default, PartialEq, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Header {
    pub role: String,
    pub tracks: Vec<TrackSpec>,
    pub gpu: Vec<String>,
    pub counters: Vec<CounterSpec>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub tick_hz: Option<f32>,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct FrameRecord {
    pub index: u64,
    pub interval_ms: f32,
    pub cpu_ms: f32,
    pub tracks: Vec<f32>,
    pub gpu: Option<Vec<f32>>,
    pub counters: Vec<f64>,
}

pub struct ProfileStream {
    header: Header,
    generation: Option<u64>,
    started: Instant,
    last_flush: Instant,
    batch: String,
    frames: usize,
    header_due: bool,
}

fn number(out: &mut String, value: f64, places: i32) {
    if !value.is_finite() {
        out.push('0');
        return;
    }
    let scale = 10f64.powi(places);
    let rounded = (value * scale).round() / scale;
    if rounded == rounded.trunc() && rounded.abs() < 1e15 {
        let _ = write!(out, "{}", rounded as i64);
    } else {
        let _ = write!(out, "{rounded}");
    }
}

fn micros(nanos: u64) -> f64 {
    nanos as f64 / 1_000.0
}

impl ProfileStream {
    pub fn new(header: Header) -> Self {
        let now = Instant::now();
        Self {
            header,
            generation: None,
            started: now,
            last_flush: now,
            batch: String::new(),
            frames: 0,
            header_due: true,
        }
    }

    pub fn active(&self) -> bool {
        control::streaming() && log_pipe::log_pipe().is_some()
    }

    pub fn begin_frame(&self, at: Instant) {
        if control::streaming() {
            sampler::begin_frame(at);
        }
    }

    pub fn header(&self) -> &Header {
        &self.header
    }

    pub fn record(&mut self, frame: FrameRecord) {
        let Some(prefix) = log_pipe::log_pipe() else {
            return;
        };
        self.record_to(frame, |line| asterune_log::pipe_line(prefix, line));
    }

    pub fn record_to(&mut self, frame: FrameRecord, mut send: impl FnMut(&str)) {
        if !control::streaming() {
            if self.generation.take().is_some() {
                self.batch.clear();
                self.frames = 0;
            }
            return;
        }
        let now = Instant::now();
        let generation = control::generation();
        if self.generation != Some(generation) {
            sampler::reset();
            self.generation = Some(generation);
            self.started = now;
            self.last_flush = now;
            self.batch.clear();
            self.frames = 0;
            self.header_due = true;
            let _ = sampler::take_frame();
            return;
        }
        let samples = sampler::take_frame();
        self.write_frame(&frame, &samples, now);
        if now.duration_since(self.last_flush) >= FLUSH_EVERY || self.frames >= MAX_BATCH {
            let line = self.finish();
            self.last_flush = now;
            send(&line);
        }
    }

    fn write_frame(&mut self, frame: &FrameRecord, samples: &sampler::FrameSamples, now: Instant) {
        let out = &mut self.batch;
        if self.frames > 0 {
            out.push(',');
        }
        self.frames += 1;
        let _ = write!(out, "{{\"i\":{},\"t\":", frame.index);
        number(
            out,
            now.duration_since(self.started).as_secs_f64() * 1_000.0,
            2,
        );
        out.push_str(",\"dt\":");
        number(out, f64::from(frame.interval_ms), 3);
        out.push_str(",\"cpu\":");
        number(out, f64::from(frame.cpu_ms), 3);
        out.push_str(",\"k\":[");
        for (index, value) in frame.tracks.iter().enumerate() {
            if index > 0 {
                out.push(',');
            }
            number(out, f64::from(*value), 3);
        }
        out.push_str("],\"g\":");
        match &frame.gpu {
            Some(gpu) => {
                out.push('[');
                for (index, value) in gpu.iter().enumerate() {
                    if index > 0 {
                        out.push(',');
                    }
                    number(out, f64::from(*value), 3);
                }
                out.push(']');
            }
            None => out.push_str("null"),
        }
        out.push_str(",\"c\":[");
        for (index, value) in frame.counters.iter().enumerate() {
            if index > 0 {
                out.push(',');
            }
            number(out, *value, 2);
        }
        out.push(']');
        if !samples.nodes.is_empty() {
            out.push_str(",\"s\":[");
            for (index, (node, nanos, count)) in samples.nodes.iter().enumerate() {
                if index > 0 {
                    out.push(',');
                }
                let _ = write!(out, "[{node},");
                number(out, micros(*nanos), 2);
                let _ = write!(out, ",{count}]");
            }
            out.push(']');
        }
        if !samples.lines.is_empty() {
            out.push_str(",\"l\":[");
            for (index, (function, line, nanos)) in samples.lines.iter().enumerate() {
                if index > 0 {
                    out.push(',');
                }
                let _ = write!(out, "[{function},{line},");
                number(out, micros(*nanos), 2);
                out.push(']');
            }
            out.push(']');
        }
        if !samples.scopes.is_empty() {
            out.push_str(",\"m\":[");
            for (index, (label, nanos, count)) in samples.scopes.iter().enumerate() {
                if index > 0 {
                    out.push(',');
                }
                let _ = write!(out, "[{label},");
                number(out, micros(*nanos), 2);
                let _ = write!(out, ",{count}]");
            }
            out.push(']');
        }
        if !samples.spans.is_empty() {
            out.push_str(",\"z\":[");
            for (index, (label, start, nanos, depth)) in samples.spans.iter().enumerate() {
                if index > 0 {
                    out.push(',');
                }
                let _ = write!(out, "[{label},");
                number(out, micros(*start), 1);
                out.push(',');
                number(out, micros(*nanos), 2);
                let _ = write!(out, ",{depth}]");
            }
            out.push(']');
        }
        out.push('}');
    }

    fn finish(&mut self) -> String {
        let settings = control::settings();
        let mut line = String::with_capacity(self.batch.len() + 256);
        let _ = write!(
            line,
            "{{\"profile\":{{\"epoch\":{}",
            self.generation.unwrap_or_default()
        );
        if std::mem::take(&mut self.header_due) {
            let mut header = serde_json::to_value(&self.header).unwrap_or_default();
            if let Some(object) = header.as_object_mut() {
                object.insert("astra".into(), settings.astra.into());
                object.insert("scopes".into(), settings.scopes.into());
                object.insert("intervalUs".into(), settings.interval_us.into());
                object.insert("pid".into(), asterune_platform::process_id().into());
            }
            let _ = write!(line, ",\"header\":{header}");
        }
        let dictionary = sampler::take_dictionary();
        if !dictionary.is_empty() {
            let functions: Vec<serde_json::Value> = dictionary
                .functions
                .iter()
                .map(|entry| {
                    serde_json::json!([entry.id, entry.name, entry.source, entry.line, entry.kind])
                })
                .collect();
            let labels: Vec<serde_json::Value> = dictionary
                .labels
                .iter()
                .map(|(id, label)| serde_json::json!([id, label]))
                .collect();
            let dict = serde_json::json!({
                "functions": functions,
                "nodes": dictionary.nodes,
                "labels": labels,
            });
            let _ = write!(line, ",\"dict\":{dict}");
        }
        let _ = write!(line, ",\"frames\":[{}]}}}}", self.batch);
        self.batch.clear();
        self.frames = 0;
        line
    }
}
