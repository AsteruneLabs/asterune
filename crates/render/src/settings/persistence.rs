use std::collections::BTreeMap;
use std::path::PathBuf;
use std::sync::{Arc, Condvar, Mutex};

use serde_json::Value;

#[derive(Default)]
struct Pending {
    snapshot: Option<(PathBuf, BTreeMap<String, Value>)>,
    writing: bool,
    stop: bool,
}

pub(super) struct SettingsWriter {
    pending: Arc<(Mutex<Pending>, Condvar)>,
    thread: Option<asterune_platform::thread::JoinHandle<()>>,
}

impl SettingsWriter {
    pub(super) fn new() -> Self {
        let pending = Arc::new((Mutex::new(Pending::default()), Condvar::new()));
        let worker = Arc::clone(&pending);
        let thread = asterune_platform::thread::Builder::new()
            .name("client-preferences".into())
            .spawn(move || {
                let (lock, wake) = &*worker;
                let mut pending = lock.lock().unwrap_or_else(|p| p.into_inner());
                loop {
                    while pending.snapshot.is_none() && !pending.stop {
                        pending = wake.wait(pending).unwrap_or_else(|p| p.into_inner());
                    }
                    let Some((path, snapshot)) = pending.snapshot.take() else {
                        break;
                    };
                    pending.writing = true;
                    drop(pending);
                    super::write_store_at(&path, &snapshot);
                    pending = lock.lock().unwrap_or_else(|p| p.into_inner());
                    pending.writing = false;
                    wake.notify_all();
                }
            });
        assert!(
            !asterune_platform::HAS_THREADS || thread.is_ok(),
            "no thread for the client preferences"
        );
        Self {
            pending,
            thread: thread.ok(),
        }
    }

    pub(super) fn queue(&self, path: PathBuf, snapshot: BTreeMap<String, Value>) {
        if self.thread.is_none() {
            super::write_store_at(&path, &snapshot);
            return;
        }
        let (lock, wake) = &*self.pending;
        lock.lock().unwrap_or_else(|p| p.into_inner()).snapshot = Some((path, snapshot));
        wake.notify_one();
    }

    pub(super) fn flush(&self) {
        let (lock, wake) = &*self.pending;
        let mut pending = lock.lock().unwrap_or_else(|p| p.into_inner());
        while pending.snapshot.is_some() || pending.writing {
            pending = wake.wait(pending).unwrap_or_else(|p| p.into_inner());
        }
    }
}

impl Drop for SettingsWriter {
    fn drop(&mut self) {
        let (lock, wake) = &*self.pending;
        lock.lock().unwrap_or_else(|p| p.into_inner()).stop = true;
        wake.notify_one();
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    #[test]
    fn deferred_client_preferences_flush_latest_on_drop() {
        let path = asterune_testkit::scratch_path("client-writer").with_extension("json");
        let writer = SettingsWriter::new();
        for index in 0..100 {
            writer.queue(
                path.clone(),
                BTreeMap::from([("volume".into(), json!(index))]),
            );
        }
        writer.flush();
        let read = || {
            serde_json::from_slice::<Value>(&asterune_platform::fs::read(&path).unwrap()).unwrap()
        };
        assert_eq!(read()["volume"], json!(99));
        writer.queue(
            path.clone(),
            BTreeMap::from([("volume".into(), json!(0.5))]),
        );
        drop(writer);
        assert_eq!(read()["volume"], json!(0.5));
        asterune_platform::fs::remove_file(path).unwrap();
    }
}
