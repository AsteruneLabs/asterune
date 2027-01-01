use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

use asterune_game_core::inspect::LiveSnapshot;
use serde_json::{Value, json};

use crate::StudioDocument;

pub(super) struct LiveDir {
    path: PathBuf,
}

impl LiveDir {
    pub(super) fn create(token: &str) -> std::io::Result<Self> {
        let path = asterune_platform::fs::temp_dir()
            .join("asterune-live")
            .join(
                token
                    .chars()
                    .filter(char::is_ascii_alphanumeric)
                    .collect::<String>(),
            );
        asterune_platform::fs::create_dir_all(&path)?;
        Ok(Self { path })
    }

    pub(super) fn path(&self) -> &Path {
        &self.path
    }
}

impl Drop for LiveDir {
    fn drop(&mut self) {
        let _ = asterune_platform::fs::remove_dir_all(&self.path);
    }
}

#[derive(Default)]
struct LiveProcess {
    generation: u64,
    clock: Value,
    snapshot: Option<(PathBuf, u64)>,
    revision: u64,
    refused: Vec<String>,
    cursor_locked: bool,
    text_input: bool,
}

#[derive(Clone, Default)]
pub(super) struct LiveRecords {
    inner: Arc<Mutex<BTreeMap<String, LiveProcess>>>,
}

impl LiveRecords {
    fn lock(&self) -> std::sync::MutexGuard<'_, BTreeMap<String, LiveProcess>> {
        self.inner
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
    }

    pub(super) fn clear(&self) {
        self.lock().clear();
    }

    pub(super) fn forget(&self, label: &str) {
        self.lock().remove(label);
    }

    pub(super) fn generation(&self, label: &str) -> Option<u64> {
        self.lock().get(label).map(|process| process.generation)
    }

    pub(super) fn ingest(&self, label: &str, record: Value) {
        let mut processes = self.lock();
        let process = entry(&mut processes, label);
        match record["kind"].as_str() {
            Some("clock") => process.clock = record,
            Some("snapshot") => {
                if let Some(path) = record["path"].as_str() {
                    process.revision += 1;
                    process.snapshot = Some((
                        PathBuf::from(path),
                        record["frame"].as_u64().unwrap_or_default(),
                    ));
                }
            }
            Some("refused") if process.refused.len() < 32 => {
                process.refused.push(format!(
                    "{}: {}",
                    record["property"].as_str().unwrap_or("?"),
                    record["reason"].as_str().unwrap_or("refused")
                ));
            }
            _ => {}
        }
    }

    pub(super) fn ingest_embed(&self, label: &str, record: &Value) {
        let mut processes = self.lock();
        let process = entry(&mut processes, label);
        if let Some(cursor) = record["cursor"].as_str() {
            process.cursor_locked = cursor == "locked";
        }
        if let Some(text) = record["text"].as_bool() {
            process.text_input = text;
        }
    }

    pub(super) fn cursor_locked(&self, label: &str) -> bool {
        self.lock()
            .get(label)
            .is_some_and(|process| process.cursor_locked)
    }

    pub(super) fn text_input(&self, label: &str) -> bool {
        self.lock()
            .get(label)
            .is_some_and(|process| process.text_input)
    }

    pub(super) fn clocks(&self) -> BTreeMap<String, Value> {
        self.lock()
            .iter()
            .filter(|(_, process)| !process.clock.is_null())
            .map(|(label, process)| {
                let mut clock = process.clock.clone();
                clock["generation"] = json!(process.generation);
                (label.clone(), clock)
            })
            .collect()
    }

    pub(super) fn take_refused(&self) -> Vec<String> {
        self.lock()
            .values_mut()
            .flat_map(|process| std::mem::take(&mut process.refused))
            .collect()
    }

    fn newest(&self, label: &str) -> Option<(PathBuf, (u64, u64))> {
        let processes = self.lock();
        let process = processes.get(label)?;
        let (path, _) = process.snapshot.clone()?;
        Some((path, (process.generation, process.revision)))
    }

    pub(super) fn revision(&self, label: &str) -> (Option<u64>, u64) {
        self.lock().get(label).map_or((None, 0), |process| {
            (Some(process.generation), process.revision)
        })
    }
}

fn entry<'a>(processes: &'a mut BTreeMap<String, LiveProcess>, label: &str) -> &'a mut LiveProcess {
    static GENERATION: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(1);
    processes
        .entry(label.to_owned())
        .or_insert_with(|| LiveProcess {
            generation: GENERATION.fetch_add(1, std::sync::atomic::Ordering::Relaxed),
            ..LiveProcess::default()
        })
}

pub(crate) struct Mirror {
    pub(crate) document: StudioDocument,
    pub(crate) frame: u64,
    pub(crate) revision: u64,
    pub(crate) generation: u64,
}

struct Loading {
    of: (u64, u64),
    answer: std::sync::mpsc::Receiver<Result<(StudioDocument, u64), String>>,
}

#[derive(Default)]
pub(super) struct LiveMirrors {
    mirrors: BTreeMap<String, Mirror>,
    loading: BTreeMap<String, Loading>,
    tried: BTreeMap<String, (u64, u64)>,
}

impl LiveMirrors {
    pub(super) fn clear(&mut self) {
        self.mirrors.clear();
        self.loading.clear();
        self.tried.clear();
    }

    pub(super) fn mirror(&mut self, records: &LiveRecords, label: &str) -> Option<&mut Mirror> {
        self.follow_process(records, label);
        self.collect(label, None);
        self.begin(records, label);
        self.mirrors.get_mut(label)
    }

    fn follow_process(&mut self, records: &LiveRecords, label: &str) {
        let current = records.generation(label);
        if self
            .mirrors
            .get(label)
            .is_some_and(|mirror| Some(mirror.generation) != current)
        {
            self.mirrors.remove(label);
        }
        if self
            .loading
            .get(label)
            .is_some_and(|loading| Some(loading.of.0) != current)
        {
            self.loading.remove(label);
        }
    }

    pub(super) fn wait(
        &mut self,
        records: &LiveRecords,
        label: &str,
        after: (Option<u64>, u64),
        patience: asterune_platform::time::Duration,
    ) -> bool {
        let deadline = asterune_platform::time::Instant::now() + patience;
        loop {
            self.follow_process(records, label);
            self.begin(records, label);
            if self.mirrors.get(label).is_some_and(|mirror| {
                Some(mirror.generation) != after.0 || mirror.revision > after.1
            }) {
                return true;
            }
            let Some(left) =
                deadline.checked_duration_since(asterune_platform::time::Instant::now())
            else {
                return false;
            };
            if self.loading.contains_key(label) {
                self.collect(label, Some(left));
            } else {
                asterune_platform::thread::sleep(
                    left.min(asterune_platform::time::Duration::from_millis(5)),
                );
            }
        }
    }

    fn collect(&mut self, label: &str, patience: Option<asterune_platform::time::Duration>) {
        let Some(loading) = self.loading.get(label) else {
            return;
        };
        let answer = match patience {
            Some(patience) => loading
                .answer
                .recv_timeout(patience)
                .map_err(|error| matches!(error, std::sync::mpsc::RecvTimeoutError::Disconnected)),
            None => loading
                .answer
                .try_recv()
                .map_err(|error| matches!(error, std::sync::mpsc::TryRecvError::Disconnected)),
        };
        let (generation, revision) = loading.of;
        match answer {
            Ok(Ok((document, frame))) => {
                self.loading.remove(label);
                self.mirrors.insert(
                    label.to_owned(),
                    Mirror {
                        document,
                        frame,
                        revision,
                        generation,
                    },
                );
            }
            Ok(Err(error)) => {
                self.loading.remove(label);
                tracing::debug!("Failed to read live snapshot for {label}: {error}");
            }
            Err(false) => {}
            Err(true) => {
                self.loading.remove(label);
            }
        }
    }

    fn begin(&mut self, records: &LiveRecords, label: &str) {
        if self.loading.contains_key(label) {
            return;
        }
        let Some((path, of)) = records.newest(label) else {
            return;
        };
        if self
            .tried
            .get(label)
            .is_some_and(|tried| tried.0 == of.0 && tried.1 >= of.1)
        {
            return;
        }
        self.tried.insert(label.to_owned(), of);
        let (send, answer) = std::sync::mpsc::channel();
        let spawned = asterune_platform::thread::start("live-mirror", move || {
            let _ = send.send(load(&path));
        });
        match spawned {
            Ok(()) => {
                self.loading
                    .insert(label.to_owned(), Loading { of, answer });
            }
            Err(error) => tracing::warn!("Failed to spawn live snapshot loader: {error}"),
        }
    }

    #[cfg(test)]
    pub(super) fn settle(&mut self) {
        let labels: Vec<String> = self.loading.keys().cloned().collect();
        for label in labels {
            self.collect(
                &label,
                Some(asterune_platform::time::Duration::from_secs(10)),
            );
        }
    }
}

fn load(path: &Path) -> Result<(StudioDocument, u64), String> {
    let bytes = asterune_platform::fs::read(path).map_err(|error| error.to_string())?;
    let snapshot = LiveSnapshot::from_bytes(&bytes)?;
    let frame = snapshot.frame;
    let arena = snapshot.arena()?;
    let document = StudioDocument::from_arena(arena).map_err(|error| format!("{error:#}"))?;
    Ok((document, frame))
}

pub(super) fn default_label(labels: &[&str]) -> Option<String> {
    labels
        .iter()
        .find(|label| label.starts_with("Client"))
        .or_else(|| labels.first())
        .map(|label| (*label).to_owned())
}

pub(super) fn state_json(clocks: &BTreeMap<String, Value>, mirrors: &LiveMirrors) -> Value {
    json!({
        "processes": clocks
            .iter()
            .map(|(label, clock)| {
                let mut entry = clock.clone();
                entry["label"] = json!(label);
                let mirror = mirrors.mirrors.get(label);
                entry["mirror"] = json!(mirror.map(|mirror| mirror.frame));
                entry["mirrorRevision"] = json!(mirror.map(|mirror| mirror.revision));
                entry
            })
            .collect::<Vec<_>>(),
    })
}

#[cfg(test)]
mod tests;
