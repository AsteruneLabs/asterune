use asterune_platform::fs::File;
use asterune_platform::time::{Duration, Instant};
use std::path::{Path, PathBuf};

use anyhow::{Context, Result};
use serde::{Deserialize, Serialize};

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Holder {
    pub pid: u32,
    pub root: String,
    pub since: u64,
}

pub struct ProjectLock {
    _file: File,
    request: PathBuf,
    refusal: PathBuf,
}

pub enum Acquire {
    Acquired(ProjectLock),
    Held(Holder),
}

struct Paths {
    lock: PathBuf,
    holder: PathBuf,
    request: PathBuf,
    refusal: PathBuf,
}

fn paths(root: &Path) -> Option<Paths> {
    let directory = super::locks_directory()?;
    let key = super::project_key(root);
    Some(Paths {
        lock: directory.join(format!("{key}.lock")),
        holder: directory.join(format!("{key}.holder")),
        request: directory.join(format!("{key}.takeover")),
        refusal: directory.join(format!("{key}.refused")),
    })
}

pub fn acquire(root: &Path) -> Result<Option<Acquire>> {
    let Some(paths) = paths(root) else {
        return Ok(None);
    };
    if let Some(parent) = paths.lock.parent() {
        asterune_platform::fs::create_dir_all(parent)
            .with_context(|| format!("cannot create {}", parent.display()))?;
    }
    let file = asterune_platform::fs::OpenOptions::new()
        .read(true)
        .write(true)
        .create(true)
        .truncate(false)
        .open(&paths.lock)
        .with_context(|| format!("cannot open {}", paths.lock.display()))?;
    match file.try_lock() {
        Ok(()) => {}
        Err(asterune_platform::fs::TryLockError::WouldBlock) => {
            let text = asterune_platform::fs::read(&paths.holder).unwrap_or_default();
            let holder = serde_json::from_slice(&text).unwrap_or_default();
            return Ok(Some(Acquire::Held(holder)));
        }
        Err(asterune_platform::fs::TryLockError::Error(error)) => {
            return Err(error).with_context(|| format!("cannot lock {}", paths.lock.display()));
        }
    }
    let holder = Holder {
        pid: asterune_platform::process_id(),
        root: root.display().to_string(),
        since: super::now_seconds(),
    };
    asterune_fs::atomic::write(&paths.holder, &serde_json::to_vec(&holder)?)
        .with_context(|| format!("cannot write {}", paths.holder.display()))?;
    let _ = asterune_platform::fs::remove_file(&paths.request);
    let _ = asterune_platform::fs::remove_file(&paths.refusal);
    Ok(Some(Acquire::Acquired(ProjectLock {
        _file: file,
        request: paths.request,
        refusal: paths.refusal,
    })))
}

impl ProjectLock {
    pub fn takeover_requested(&self) -> bool {
        asterune_platform::fs::is_file(&self.request)
    }

    pub fn refuse_takeover(&self) {
        let _ = asterune_platform::fs::remove_file(&self.request);
        let _ = asterune_platform::fs::write(&self.refusal, b"refused");
    }
}

pub enum Takeover {
    Acquired(ProjectLock),
    Refused,
    TimedOut,
}

pub fn take_over(root: &Path, patience: Duration) -> Result<Takeover> {
    let paths =
        paths(root).context("failed to resolve Studio state directory for project locks")?;
    let _ = asterune_platform::fs::remove_file(&paths.refusal);
    asterune_platform::fs::write(&paths.request, asterune_platform::process_id().to_string())
        .with_context(|| format!("cannot write {}", paths.request.display()))?;
    let deadline = Instant::now() + patience;
    loop {
        if let Some(Acquire::Acquired(lock)) = acquire(root)? {
            return Ok(Takeover::Acquired(lock));
        }
        if asterune_platform::fs::is_file(&paths.refusal) {
            let _ = asterune_platform::fs::remove_file(&paths.refusal);
            return Ok(Takeover::Refused);
        }
        if Instant::now() >= deadline {
            let _ = asterune_platform::fs::remove_file(&paths.request);
            return Ok(Takeover::TimedOut);
        }
        asterune_platform::thread::sleep(Duration::from_millis(200));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn project_lock_blocks_second_studio_until_release() {
        let state = asterune_testkit::scratch("lock-state");
        let root = asterune_testkit::scratch("lock-project");
        super::super::pin_state_for_test(Some(state.clone()));
        let Some(Acquire::Acquired(first)) = acquire(&root).unwrap() else {
            panic!("the first Studio takes the lock");
        };
        let Some(Acquire::Held(holder)) = acquire(&root).unwrap() else {
            panic!("the second finds it held");
        };
        assert_eq!(holder.pid, asterune_platform::process_id());
        assert_eq!(holder.root, root.display().to_string());
        assert!(!first.takeover_requested());

        let asking = {
            let root = root.clone();
            let state = state.clone();
            asterune_platform::thread::spawn(move || {
                super::super::pin_state_for_test(Some(state));
                matches!(
                    take_over(&root, Duration::from_secs(10)).unwrap(),
                    Takeover::Refused
                )
            })
        };
        let deadline = Instant::now() + Duration::from_secs(5);
        while !first.takeover_requested() && Instant::now() < deadline {
            asterune_platform::thread::sleep(Duration::from_millis(20));
        }
        assert!(first.takeover_requested());
        first.refuse_takeover();
        assert!(asking.join().unwrap(), "the asker hears the refusal");

        let asking = {
            let root = root.clone();
            let state = state.clone();
            asterune_platform::thread::spawn(move || {
                super::super::pin_state_for_test(Some(state));
                matches!(
                    take_over(&root, Duration::from_secs(10)).unwrap(),
                    Takeover::Acquired(_)
                )
            })
        };
        let deadline = Instant::now() + Duration::from_secs(5);
        while !first.takeover_requested() && Instant::now() < deadline {
            asterune_platform::thread::sleep(Duration::from_millis(20));
        }
        drop(first);
        assert!(asking.join().unwrap(), "the asker takes the lock over");
        super::super::pin_state_for_test(None);
        asterune_platform::fs::remove_dir_all(state).unwrap();
        asterune_platform::fs::remove_dir_all(root).unwrap();
    }
}
