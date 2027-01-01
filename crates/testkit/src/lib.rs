use std::path::{Path, PathBuf};
use std::sync::Once;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

const STALE_AFTER: Duration = Duration::from_secs(60 * 60);

pub fn scratch_root() -> PathBuf {
    let temporary = std::env::temp_dir();
    #[cfg(target_os = "macos")]
    let temporary = temporary.canonicalize().unwrap_or(temporary);
    temporary.join("asterune-tests")
}

pub fn scratch(tag: &str) -> PathBuf {
    let path = scratch_path(tag);
    std::fs::create_dir_all(&path)
        .unwrap_or_else(|error| panic!("create {}: {error}", path.display()));
    path
}

#[cfg(unix)]
pub fn socket_fixture(path: &Path) -> std::io::Result<std::os::unix::net::UnixListener> {
    use std::io::{Error, ErrorKind};
    use std::os::unix::net::UnixListener;
    static SERIAL: AtomicU64 = AtomicU64::new(0);
    for _ in 0..128 {
        let serial = SERIAL.fetch_add(1, Ordering::Relaxed);
        let temporary =
            std::env::temp_dir().join(format!(".as-sock-{}-{serial}", std::process::id()));
        let listener = match UnixListener::bind(&temporary) {
            Err(error) if error.kind() == ErrorKind::AddrInUse => continue,
            result => result?,
        };
        if let Err(error) = std::fs::rename(&temporary, path) {
            let _ = std::fs::remove_file(&temporary);
            return Err(error);
        }
        return Ok(listener);
    }
    Err(Error::new(
        ErrorKind::AddrInUse,
        "no unused socket fixture name",
    ))
}

pub fn scratch_path(tag: &str) -> PathBuf {
    static SWEEP: Once = Once::new();
    static SERIAL: AtomicU64 = AtomicU64::new(0);
    let root = scratch_root();
    SWEEP.call_once(|| sweep(&root));
    let _ = std::fs::create_dir_all(&root);
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |elapsed| elapsed.as_nanos());
    let serial = SERIAL.fetch_add(1, Ordering::Relaxed);
    root.join(format!(
        "{}-{}-{nanos}-{serial}",
        sanitized(tag),
        std::process::id()
    ))
}

fn sanitized(tag: &str) -> String {
    tag.chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || c == '-' {
                c
            } else {
                '_'
            }
        })
        .collect()
}

fn sweep(root: &Path) {
    let Ok(entries) = std::fs::read_dir(root) else {
        return;
    };
    let now = SystemTime::now();
    for entry in entries.flatten() {
        let stale = entry
            .metadata()
            .and_then(|metadata| metadata.modified())
            .is_ok_and(|modified| {
                now.duration_since(modified)
                    .is_ok_and(|age| age > STALE_AFTER)
            });
        if stale {
            let path = entry.path();
            let _ = if path.is_dir() {
                std::fs::remove_dir_all(&path)
            } else {
                std::fs::remove_file(&path)
            };
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[cfg(unix)]
    #[test]
    fn socket_fixture_can_live_under_long_scratch_path() {
        use std::os::unix::fs::FileTypeExt;
        let root = scratch("socket-path");
        let directory = root.join("long".repeat(32));
        std::fs::create_dir(&directory).unwrap();
        let path = directory.join("socket.png");
        let _listener = socket_fixture(&path).unwrap();
        assert!(
            std::fs::symlink_metadata(&path)
                .unwrap()
                .file_type()
                .is_socket()
        );
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn scratch_calls_create_distinct_empty_directories() {
        let first = scratch("same tag");
        let second = scratch("same tag");
        assert_ne!(first, second);
        assert!(first.is_dir() && second.is_dir());
        assert!(first.starts_with(scratch_root()));
        assert_eq!(std::fs::read_dir(&first).unwrap().count(), 0);
        assert!(!scratch_path("later").exists());
    }
}
