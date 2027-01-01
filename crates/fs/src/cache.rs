use std::path::{Path, PathBuf};

pub fn dir(name: &str) -> PathBuf {
    let set = |var: &str| {
        std::env::var_os(var)
            .filter(|value| !value.is_empty())
            .map(PathBuf::from)
    };
    let base = if cfg!(windows) {
        set("LOCALAPPDATA")
    } else if cfg!(target_os = "macos") {
        set("HOME").map(|home| home.join("Library").join("Caches"))
    } else {
        set("XDG_CACHE_HOME").or_else(|| set("HOME").map(|home| home.join(".cache")))
    };
    match base {
        Some(base) => base.join("asterune").join(name),
        None => asterune_platform::fs::temp_dir().join(format!("asterune-{name}")),
    }
}

pub fn executable_key() -> Option<u64> {
    use std::hash::{Hash, Hasher};

    let path = std::env::current_exe().ok()?;
    let meta = if cfg!(target_os = "linux") {
        asterune_platform::fs::metadata("/proc/self/exe").ok()?
    } else {
        asterune_platform::fs::metadata(&path).ok()?
    };
    let modified = meta.modified().ok()?;
    #[cfg(target_os = "macos")]
    if started().is_none_or(|started| modified > started) {
        return None;
    }
    let mut hasher = std::hash::DefaultHasher::new();
    path.hash(&mut hasher);
    meta.len().hash(&mut hasher);
    modified.hash(&mut hasher);
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        (meta.dev(), meta.ino()).hash(&mut hasher);
    }
    Some(hasher.finish())
}

#[cfg(target_os = "macos")]
fn started() -> Option<asterune_platform::time::SystemTime> {
    let mut info: libc::proc_bsdinfo = unsafe { std::mem::zeroed() };
    let size = std::mem::size_of::<libc::proc_bsdinfo>() as libc::c_int;
    // SAFETY: `info` is a writable `proc_bsdinfo` of `size` bytes.
    let written = unsafe {
        libc::proc_pidinfo(
            asterune_platform::process_id() as libc::c_int,
            libc::PROC_PIDTBSDINFO,
            0,
            (&raw mut info).cast(),
            size,
        )
    };
    (written == size).then(|| {
        asterune_platform::time::UNIX_EPOCH
            + asterune_platform::time::Duration::new(
                info.pbi_start_tvsec,
                info.pbi_start_tvusec as u32 * 1000,
            )
    })
}

pub fn prune(dir: &Path, keep: &Path, limit: usize) {
    let Ok(entries) = asterune_platform::fs::read_dir(dir) else {
        return;
    };
    let mut old: Vec<(asterune_platform::time::SystemTime, PathBuf)> = entries
        .flatten()
        .filter(|entry| entry.path() != keep)
        .filter_map(|entry| Some((entry.metadata().ok()?.modified().ok()?, entry.path())))
        .collect();
    if old.len() < limit {
        return;
    }
    old.sort();
    for (_, path) in &old[..old.len() + 1 - limit] {
        let _ = if asterune_platform::fs::is_dir(path) {
            asterune_platform::fs::remove_dir_all(path)
        } else {
            asterune_platform::fs::remove_file(path)
        };
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn executable_key_is_stable_within_run() {
        let key = executable_key();
        assert!(key.is_some());
        assert_eq!(key, executable_key());
    }

    #[test]
    fn prune_preserves_newest_and_pinned_entries() {
        let dir = asterune_testkit::scratch("fs-cache-prune");
        let at = |secs: u64| {
            asterune_platform::time::SystemTime::UNIX_EPOCH
                + asterune_platform::time::Duration::from_secs(secs)
        };
        for (name, secs) in [("a", 1), ("b", 2), ("c", 3), ("d", 4)] {
            let path = dir.join(name);
            asterune_platform::fs::write(&path, name).unwrap();
            asterune_platform::fs::File::options()
                .write(true)
                .open(&path)
                .unwrap()
                .set_modified(at(secs))
                .unwrap();
        }
        prune(&dir, &dir.join("a"), 3);
        let mut left: Vec<String> = asterune_platform::fs::read_dir(&dir)
            .unwrap()
            .map(|entry| entry.unwrap().file_name().into_string().unwrap())
            .collect();
        left.sort();
        assert_eq!(left, ["a", "c", "d"]);
    }
}
