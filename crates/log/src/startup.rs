use std::io::Write;
use std::sync::{Mutex, OnceLock};

static TRACE: OnceLock<Option<Mutex<asterune_platform::fs::File>>> = OnceLock::new();

pub fn mark(step: &str) {
    let Some(file) = TRACE.get_or_init(open) else {
        return;
    };
    let at = asterune_platform::time::SystemTime::now()
        .duration_since(asterune_platform::time::UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs_f64();
    let line =
        serde_json::json!({ "at": at, "pid": asterune_platform::process_id(), "step": step });
    if let Ok(mut file) = file.lock() {
        let _ = file.write_all(format!("{line}\n").as_bytes());
    }
}

pub fn mark_once(step: &'static str) {
    static SEEN: Mutex<Vec<&'static str>> = Mutex::new(Vec::new());
    if TRACE.get_or_init(open).is_none() {
        return;
    }
    let Ok(mut seen) = SEEN.lock() else { return };
    if !seen.contains(&step) {
        seen.push(step);
        drop(seen);
        mark(step);
    }
}

fn open() -> Option<Mutex<asterune_platform::fs::File>> {
    let path = asterune_env::STARTUP_TRACE.path()?;
    let file = asterune_platform::fs::File::options()
        .create(true)
        .append(true)
        .open(path)
        .ok()?;
    Some(Mutex::new(file))
}
