use std::io;
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::time::Duration;

use asterune_platform::fs::{self, File, OpenOptions};
use asterune_platform::time::SystemTime;

use super::BuildError;

#[cfg(sdk_archive)]
const ARCHIVE: Option<(&str, &[u8])> = Some((
    env!("ASTERUNE_SDK_ID"),
    include_bytes!(env!("ASTERUNE_SDK_ARCHIVE")),
));
#[cfg(not(sdk_archive))]
const ARCHIVE: Option<(&str, &[u8])> = None;

const KEEP_OTHER_FOR: Duration = Duration::from_secs(7 * 24 * 60 * 60);

struct InUse {
    sdk: PathBuf,
    _lock: File,
}

pub fn unpacked() -> Result<Option<PathBuf>, BuildError> {
    static IN_USE: Mutex<Option<InUse>> = Mutex::new(None);
    let Some((id, archive)) = ARCHIVE else {
        return Ok(None);
    };
    let mut in_use = IN_USE.lock().unwrap_or_else(|held| held.into_inner());
    if let Some(held) = in_use.as_ref().filter(|held| fs::is_dir(&held.sdk)) {
        return Ok(Some(held.sdk.clone()));
    }
    let cache = asterune_env::cache_root().ok_or_else(|| {
        BuildError::Sdk(format!(
            "there is no cache folder to unpack the Asterune SDK into; set {} to an SDK",
            asterune_env::SDK.name()
        ))
    })?;
    let folder = cache.join("sdk");
    let held = hold(&folder, id, archive).map_err(|error| {
        BuildError::Sdk(format!(
            "could not unpack the Asterune SDK into {}: {error}",
            folder.display()
        ))
    })?;
    let sdk = held.sdk.clone();
    *in_use = Some(held);
    std::thread::spawn(move || prune(&folder, id, SystemTime::now()));
    Ok(Some(sdk))
}

fn open_lock(folder: &Path, id: &str) -> io::Result<File> {
    OpenOptions::new()
        .read(true)
        .write(true)
        .create(true)
        .truncate(false)
        .open(folder.join(format!("{id}.lock")))
}

fn partial(folder: &Path, id: &str) -> PathBuf {
    folder.join(format!("{id}.partial"))
}

fn remove_if_there(folder: &Path) -> io::Result<()> {
    match fs::remove_dir_all(folder) {
        Err(error) if error.kind() != io::ErrorKind::NotFound => Err(error),
        _ => Ok(()),
    }
}

fn hold(folder: &Path, id: &str, archive: &[u8]) -> io::Result<InUse> {
    fs::create_dir_all(folder)?;
    let sdk = folder.join(id);
    let lock = open_lock(folder, id)?;
    loop {
        lock.lock_shared()?;
        if fs::is_dir(&sdk) {
            break;
        }
        lock.unlock()?;
        lock.lock()?;
        if !fs::is_dir(&sdk) {
            unpack(archive, &partial(folder, id), &sdk)?;
        }
        lock.unlock()?;
    }
    lock.set_modified(SystemTime::now())?;
    Ok(InUse { sdk, _lock: lock })
}

fn unpack(archive: &[u8], partial: &Path, sdk: &Path) -> io::Result<()> {
    remove_if_there(partial)?;
    fs::create_dir_all(partial)?;
    let unpacked = tar::Archive::new(zstd::Decoder::new(archive)?)
        .unpack(partial)
        .and_then(|()| fs::rename(partial, sdk));
    if unpacked.is_err() {
        let _ = fs::remove_dir_all(partial);
    }
    unpacked
}

fn prune(folder: &Path, current: &str, now: SystemTime) {
    let Ok(entries) = fs::read_dir(folder) else {
        return;
    };
    let mut others = Vec::new();
    for entry in entries.flatten() {
        let Ok(name) = entry.file_name().into_string() else {
            continue;
        };
        if !fs::is_dir(entry.path()) {
            continue;
        }
        if let Some(id) = name.strip_suffix(".partial") {
            remove_unused(folder, id, false);
        } else if name != current {
            let used = fs::metadata(folder.join(format!("{name}.lock")))
                .and_then(|lock| lock.modified())
                .unwrap_or(SystemTime::UNIX_EPOCH);
            others.push((used, name));
        }
    }
    others.sort();
    let recent = |used: &SystemTime| {
        now.duration_since(*used)
            .map_or(true, |unused| unused <= KEEP_OTHER_FOR)
    };
    if others.last().is_some_and(|(used, _)| recent(used)) {
        others.pop();
    }
    for (_, id) in others {
        remove_unused(folder, &id, true);
    }
}

fn remove_unused(folder: &Path, id: &str, sdk: bool) {
    let Ok(lock) = open_lock(folder, id) else {
        return;
    };
    if lock.try_lock().is_err() {
        return;
    }
    let partial = partial(folder, id);
    let removed = remove_if_there(&partial).and_then(|()| {
        if sdk {
            // An interrupted removal must not leave a folder that looks whole.
            fs::rename(folder.join(id), &partial)?;
            remove_if_there(&partial)?;
        }
        Ok(())
    });
    if let Err(error) = removed {
        eprintln!("could not remove the unused Asterune SDK {id}: {error}");
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const DAY: Duration = Duration::from_secs(24 * 60 * 60);

    fn archive(files: &[(&str, &str)]) -> Vec<u8> {
        let mut tar = tar::Builder::new(zstd::Encoder::new(Vec::new(), 1).unwrap());
        for (path, text) in files {
            let mut header = tar::Header::new_gnu();
            header.set_size(text.len() as u64);
            header.set_mode(0o644);
            tar.append_data(&mut header, path, text.as_bytes()).unwrap();
        }
        tar.into_inner().unwrap().finish().unwrap()
    }

    fn folders(folder: &Path) -> Vec<String> {
        let mut names: Vec<String> = std::fs::read_dir(folder)
            .unwrap()
            .map(|entry| entry.unwrap())
            .filter(|entry| entry.path().is_dir())
            .map(|entry| entry.file_name().into_string().unwrap())
            .collect();
        names.sort();
        names
    }

    fn used(folder: &Path, id: &str, at: SystemTime) {
        let held = hold(folder, id, &archive(&[("Cargo.lock", id)])).unwrap();
        held._lock.set_modified(at).unwrap();
    }

    #[test]
    fn unpack_reuses_an_sdk_and_its_build_cache() {
        let folder = tempfile::tempdir().unwrap();
        let folder = folder.path().join("sdk");
        let first = hold(&folder, "one", &archive(&[("crates/a.rs", "first")])).unwrap();
        std::fs::create_dir(first.sdk.join("target")).unwrap();

        let again = hold(&folder, "one", &archive(&[("crates/a.rs", "changed")])).unwrap();

        assert_eq!(again.sdk, first.sdk);
        assert!(again.sdk.join("target").is_dir());
        assert_eq!(
            std::fs::read_to_string(again.sdk.join("crates/a.rs")).unwrap(),
            "first"
        );
    }

    #[test]
    fn damaged_archive_leaves_no_sdk() {
        let folder = tempfile::tempdir().unwrap();
        let text = "x".repeat(300_000);
        let mut bytes = archive(&[("Cargo.lock", "lock"), ("crates/a.rs", &text)]);
        bytes.truncate(bytes.len() / 2);

        assert!(hold(folder.path(), "one", &bytes).is_err());
        assert!(folders(folder.path()).is_empty());
    }

    #[test]
    fn prune_keeps_the_current_sdk_and_one_recent_other() {
        let folder = tempfile::tempdir().unwrap();
        let now = SystemTime::now();
        used(folder.path(), "current", now - 30 * DAY);
        used(folder.path(), "recent", now - DAY);
        used(folder.path(), "older", now - 2 * DAY);

        prune(folder.path(), "current", now);
        assert_eq!(folders(folder.path()), ["current", "recent"]);

        prune(folder.path(), "current", now + 7 * DAY);
        assert_eq!(folders(folder.path()), ["current"]);
    }

    #[test]
    fn prune_skips_an_sdk_in_use() {
        let folder = tempfile::tempdir().unwrap();
        let now = SystemTime::now();
        let held = hold(folder.path(), "held", &archive(&[("Cargo.lock", "")])).unwrap();

        prune(folder.path(), "current", now + 30 * DAY);
        assert_eq!(folders(folder.path()), ["held"]);

        drop(held);
        prune(folder.path(), "current", now + 30 * DAY);
        assert!(folders(folder.path()).is_empty());
    }

    #[test]
    fn prune_finishes_an_interrupted_removal() {
        let folder = tempfile::tempdir().unwrap();
        let now = SystemTime::now();
        used(folder.path(), "current", now);
        std::fs::create_dir_all(folder.path().join("old.partial/target")).unwrap();

        prune(folder.path(), "current", now);
        assert_eq!(folders(folder.path()), ["current"]);
    }
}
