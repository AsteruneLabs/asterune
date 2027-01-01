use std::path::Path;

use anyhow::{Context, Result, bail};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use super::model::{Epoch, Header, Layout, Source, WireFrame};
use super::selection::{Range, selected};
use crate::atomic_file;
use crate::i18n::tr;

pub const CAPTURE_EXTENSION: &str = "asprof";
const FORMAT: &str = "asterune-profile";
const VERSION: u32 = 1;

#[derive(Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct CaptureFile {
    format: String,
    version: u32,
    label: String,
    #[serde(default)]
    place: Option<String>,
    #[serde(default)]
    saved_at: u64,
    header: Header,
    epochs: Vec<Epoch>,
    frames: Vec<CaptureFrame>,
}

#[derive(Serialize, Deserialize)]
struct CaptureFrame {
    e: u16,
    a: f64,
    #[serde(flatten)]
    wire: WireFrame,
}

pub struct Capture {
    pub(crate) name: String,
    pub(crate) header: Header,
    pub(crate) epochs: Vec<Epoch>,
    pub(crate) frames: Vec<(u16, f64, WireFrame)>,
}

impl Capture {
    pub fn frame_count(&self) -> usize {
        self.frames.len()
    }

    pub fn install(self, store: &mut super::Store, path: &str) -> String {
        store.add_capture(&self.name, path, self.header, self.epochs, self.frames)
    }
}

pub fn write_capture(
    source: &Source,
    range: Option<Range>,
    place: Option<&str>,
    path: &Path,
) -> Result<usize> {
    let Some(layout) = source.layout.as_deref() else {
        bail!(
            "{}",
            tr!(
                "profiler.messages.label_no_frames_save",
                label = source.label
            )
        );
    };
    let (first, last) = match (source.first_seq(), source.last_seq()) {
        (Some(first), Some(last)) => (first, last),
        _ => bail!(
            "{}",
            tr!(
                "profiler.messages.label_no_frames_save",
                label = source.label
            )
        ),
    };
    let range = range.unwrap_or(Range {
        from: first,
        to: last,
    });
    let frames: Vec<CaptureFrame> = selected(source, Some(range))
        .map(|frame| CaptureFrame {
            e: frame.epoch,
            a: frame.at,
            wire: (*frame.wire).clone(),
        })
        .collect();
    if frames.is_empty() {
        bail!("{}", tr!("profiler.labels.no_frames_selected"));
    }
    let count = frames.len();
    let file = CaptureFile {
        format: FORMAT.into(),
        version: VERSION,
        label: source.label.clone(),
        place: place.map(str::to_owned),
        saved_at: asterune_platform::time::SystemTime::now()
            .duration_since(asterune_platform::time::UNIX_EPOCH)
            .map_or(0, |elapsed| elapsed.as_secs()),
        header: layout.header.clone(),
        epochs: source
            .epochs
            .iter()
            .map(|epoch| (**epoch).clone())
            .collect(),
        frames,
    };
    let json = serde_json::to_vec(&file)?;
    let packed = zstd::encode_all(json.as_slice(), 9)?;
    if let Some(parent) = path.parent() {
        asterune_platform::fs::create_dir_all(parent).with_context(|| {
            tr!(
                "profiler.errors.failed_create_parent",
                parent = parent.display().to_string()
            )
        })?;
    }
    atomic_file::write(path, &packed).with_context(|| {
        tr!(
            "profiler.errors.failed_write_path",
            path = path.display().to_string()
        )
    })?;
    Ok(count)
}

pub fn read_capture(path: &Path) -> Result<Capture> {
    let bytes = asterune_platform::fs::read(path).with_context(|| {
        tr!(
            "profiler.errors.unable_read_path",
            path = path.display().to_string()
        )
    })?;
    let json = if bytes.first() == Some(&b'{') {
        bytes
    } else {
        zstd::decode_all(bytes.as_slice()).with_context(|| {
            tr!(
                "profiler.errors.path_not_profiler_capture",
                path = path.display().to_string()
            )
        })?
    };
    let file: CaptureFile = serde_json::from_slice(&json).with_context(|| {
        tr!(
            "profiler.errors.path_not_profiler_capture",
            path = path.display().to_string()
        )
    })?;
    if file.format != FORMAT {
        bail!(
            "{}",
            tr!(
                "profiler.errors.path_not_profiler_capture",
                path = path.display().to_string()
            )
        );
    }
    if file.version > VERSION {
        bail!(
            "{}",
            tr!(
                "profiler.messages.path_saved_newer_studio_capture_version_version",
                path = path.display().to_string(),
                version = file.version
            )
        );
    }
    let name = path
        .file_stem()
        .map(|stem| stem.to_string_lossy().into_owned())
        .unwrap_or_else(|| file.label.clone());
    Ok(Capture {
        name,
        header: file.header,
        epochs: file.epochs,
        frames: file
            .frames
            .into_iter()
            .map(|frame| (frame.e, frame.a, frame.wire))
            .collect(),
    })
}

pub fn chrome_trace(source: &Source, range: Option<Range>) -> Value {
    let mut events = vec![
        json!({ "ph": "M", "name": "process_name", "pid": 1, "args": { "name": source.label } }),
        json!({ "ph": "M", "name": "thread_name", "pid": 1, "tid": 1, "args": { "name": "CPU" } }),
        json!({ "ph": "M", "name": "thread_name", "pid": 1, "tid": 2, "args": { "name": "GPU" } }),
        json!({ "ph": "M", "name": "thread_name", "pid": 1, "tid": 3, "args": { "name": "Scopes" } }),
    ];
    let Some(layout) = source.layout.as_deref() else {
        return json!({ "traceEvents": events });
    };
    fn place(
        layout: &Layout,
        tracks: &[f32],
        at: usize,
        start: f64,
        base: f64,
        events: &mut Vec<Value>,
    ) {
        let value = f64::from(tracks.get(at).copied().unwrap_or_default());
        if value <= 0.0 {
            return;
        }
        let track = &layout.header.tracks[at];
        events.push(json!({
            "ph": "X", "pid": 1, "tid": 1, "name": track.label, "cat": track.category,
            "ts": (base + start) * 1_000.0, "dur": value * 1_000.0,
        }));
        let mut cursor = start;
        for child in &layout.children[at] {
            place(layout, tracks, *child, cursor, base, events);
            cursor += f64::from(tracks.get(*child).copied().unwrap_or_default());
        }
    }
    for frame in selected(source, range) {
        let base = frame.at;
        events.push(json!({
            "ph": "X", "pid": 1, "tid": 1, "name": format!("Frame {}", frame.wire.i), "cat": "frame",
            "ts": base * 1_000.0, "dur": f64::from(frame.wire.cpu) * 1_000.0,
        }));
        let mut cursor = 0.0;
        for root in &layout.roots {
            place(layout, &frame.wire.k, *root, cursor, base, &mut events);
            cursor += f64::from(frame.wire.k.get(*root).copied().unwrap_or_default());
        }
        if let Some(passes) = &frame.wire.g {
            let mut cursor = 0.0;
            for (label, value) in layout.header.gpu.iter().zip(passes) {
                if *value > 0.0 {
                    events.push(json!({
                        "ph": "X", "pid": 1, "tid": 2, "name": label, "cat": "gpu",
                        "ts": (base + cursor) * 1_000.0, "dur": f64::from(*value) * 1_000.0,
                    }));
                }
                cursor += f64::from(*value);
            }
        }
        if let Some(epoch) = source.epoch(frame) {
            for (label, start, micros, _) in &frame.wire.z {
                events.push(json!({
                    "ph": "X", "pid": 1, "tid": 3, "name": epoch.label(*label), "cat": "scope",
                    "ts": base * 1_000.0 + f64::from(*start), "dur": f64::from(*micros),
                }));
            }
        }
        for (counter, value) in layout.header.counters.iter().zip(&frame.wire.c) {
            events.push(json!({
                "ph": "C", "pid": 1, "name": counter.label, "ts": base * 1_000.0,
                "args": { "value": value },
            }));
        }
    }
    json!({ "traceEvents": events, "displayTimeUnit": "ms" })
}
