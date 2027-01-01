use std::io;
use std::path::{Path, PathBuf};

use asterune_version::Version;
use serde::{Deserialize, Serialize};

pub const STATE_FILE: &str = "state.json";
const LOCKS: &str = "locks";
pub const GIVE_UP: u32 = 3;

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct State {
    pub current: Version,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub previous: Option<Version>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub staged: Option<Version>,
    #[serde(default = "yes")]
    pub healthy: bool,
    #[serde(default)]
    pub attempts: u32,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub rolled_back_from: Option<Version>,
}

fn yes() -> bool {
    true
}

pub fn app_dir(root: &Path, version: &Version) -> PathBuf {
    root.join(format!("app-{version}"))
}

pub fn partial_dir(root: &Path, version: &Version) -> PathBuf {
    root.join(format!("app-{version}.partial"))
}

pub fn install_of(executable: &Path) -> Option<(PathBuf, Version)> {
    executable.ancestors().skip(1).find_map(|directory| {
        let version =
            Version::parse(directory.file_name()?.to_str()?.strip_prefix("app-")?).ok()?;
        let root = directory.parent()?;
        asterune_platform::fs::is_file(root.join(STATE_FILE)).then(|| (root.to_path_buf(), version))
    })
}

pub fn read(root: &Path) -> io::Result<State> {
    let bytes = asterune_platform::fs::read(root.join(STATE_FILE))?;
    serde_json::from_slice(&bytes)
        .map_err(|error| io::Error::new(io::ErrorKind::InvalidData, error))
}

pub fn write(root: &Path, state: &State) -> io::Result<()> {
    let path = root.join(STATE_FILE);
    let temporary = root.join(format!("{STATE_FILE}.tmp"));
    let mut json = serde_json::to_vec_pretty(state).map_err(io::Error::other)?;
    json.push(b'\n');
    asterune_platform::fs::write(&temporary, json)?;
    asterune_platform::fs::rename(temporary, path)
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Launch {
    Current(Version),
    Switched { from: Version, to: Version },
    RolledBack { from: Version, to: Version },
}

pub fn prepare(root: &Path) -> io::Result<(Launch, State)> {
    let mut state = match read(root) {
        Ok(state) => state,
        Err(error) if error.kind() == io::ErrorKind::NotFound => adopt(root)?,
        Err(error) => return Err(error),
    };
    let mut launch = Launch::Current(state.current);
    if let Some(staged) = state.staged.take()
        && asterune_platform::fs::is_dir(app_dir(root, &staged))
        && staged != state.current
    {
        launch = Launch::Switched {
            from: state.current,
            to: staged,
        };
        state.previous = Some(state.current);
        state.current = staged;
        state.healthy = false;
        state.attempts = 0;
        state.rolled_back_from = None;
    }
    if !state.healthy
        && state.attempts >= GIVE_UP
        && let Some(previous) = state
            .previous
            .filter(|previous| asterune_platform::fs::is_dir(app_dir(root, previous)))
    {
        launch = Launch::RolledBack {
            from: state.current,
            to: previous,
        };
        state.rolled_back_from = Some(state.current);
        state.previous = None;
        state.current = previous;
        state.healthy = true;
        state.attempts = 0;
    }
    write(root, &state)?;
    prune(root, &state);
    Ok((launch, state))
}

fn adopt(root: &Path) -> io::Result<State> {
    let current = asterune_platform::fs::read_dir(root)?
        .filter_map(Result::ok)
        .filter_map(|entry| {
            let name = entry.file_name().into_string().ok()?;
            Version::parse(name.strip_prefix("app-")?).ok()
        })
        .max()
        .ok_or_else(|| io::Error::new(io::ErrorKind::NotFound, "no app-<version> folder here"))?;
    Ok(State {
        current,
        previous: None,
        staged: None,
        healthy: true,
        attempts: 0,
        rolled_back_from: None,
    })
}

pub fn prune(root: &Path, state: &State) {
    let Ok(entries) = asterune_platform::fs::read_dir(root) else {
        return;
    };
    let keep = [Some(state.current), state.previous, state.staged];
    for entry in entries.filter_map(Result::ok) {
        let Some(name) = entry.file_name().into_string().ok() else {
            continue;
        };
        let Some(rest) = name.strip_prefix("app-") else {
            continue;
        };
        let stale = match Version::parse(rest) {
            Ok(version) => !keep.contains(&Some(version)),
            Err(_) => {
                rest.ends_with(".partial")
                    && !keep
                        .iter()
                        .flatten()
                        .any(|version| rest == format!("{version}.partial"))
            }
        };
        if stale && !in_use(root, &name) {
            let _ = asterune_platform::fs::remove_dir_all(entry.path());
            let _ = asterune_platform::fs::remove_file(lock_path(root, &name));
        }
    }
}

fn lock_path(root: &Path, folder: &str) -> PathBuf {
    root.join(LOCKS).join(format!("{folder}.lock"))
}

pub fn hold(root: &Path, folder: &str) -> io::Result<asterune_platform::fs::File> {
    let path = lock_path(root, folder);
    asterune_platform::fs::create_dir_all(root.join(LOCKS))?;
    let file = asterune_platform::fs::OpenOptions::new()
        .read(true)
        .write(true)
        .create(true)
        .truncate(false)
        .open(path)?;
    file.lock_shared()?;
    Ok(file)
}

fn in_use(root: &Path, folder: &str) -> bool {
    let Ok(file) = asterune_platform::fs::OpenOptions::new()
        .read(true)
        .write(true)
        .open(lock_path(root, folder))
    else {
        return false;
    };
    matches!(
        file.try_lock(),
        Err(asterune_platform::fs::TryLockError::WouldBlock)
    )
}

pub fn count_start(root: &Path, version: Version) -> io::Result<()> {
    let mut state = read(root)?;
    if state.current != version || state.healthy {
        return Ok(());
    }
    state.attempts += 1;
    write(root, &state)
}

pub fn mark_healthy(root: &Path, version: Version) -> io::Result<()> {
    let mut state = read(root)?;
    if state.current != version || (state.healthy && state.attempts == 0) {
        return Ok(());
    }
    state.healthy = true;
    state.attempts = 0;
    write(root, &state)
}

pub fn take_rolled_back(root: &Path) -> io::Result<Option<Version>> {
    let mut state = read(root)?;
    let Some(from) = state.rolled_back_from.take() else {
        return Ok(None);
    };
    write(root, &state)?;
    Ok(Some(from))
}

pub fn stage(root: &Path, version: Version) -> io::Result<()> {
    let mut state = read(root)?;
    state.staged = Some(version);
    write(root, &state)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn v(text: &str) -> Version {
        Version::parse(text).unwrap()
    }

    fn scratch(name: &str) -> PathBuf {
        let root = asterune_platform::fs::temp_dir().join(format!(
            "asterune-layout-{name}-{}",
            asterune_platform::process_id()
        ));
        let _ = asterune_platform::fs::remove_dir_all(&root);
        asterune_platform::fs::create_dir_all(&root).unwrap();
        root
    }

    #[test]
    fn launcher_switches_to_staged_build_and_prunes_old_ones() {
        let root = scratch("switch");
        for version in ["26.1.0", "26.1.1", "26.1.2"] {
            asterune_platform::fs::create_dir_all(app_dir(&root, &v(version))).unwrap();
        }
        asterune_platform::fs::create_dir_all(root.join("app-26.1.9.partial")).unwrap();
        write(
            &root,
            &State {
                current: v("26.1.1"),
                previous: Some(v("26.1.0")),
                staged: Some(v("26.1.2")),
                healthy: true,
                attempts: 0,
                rolled_back_from: None,
            },
        )
        .unwrap();
        let (launch, state) = prepare(&root).unwrap();
        assert_eq!(
            launch,
            Launch::Switched {
                from: v("26.1.1"),
                to: v("26.1.2")
            }
        );
        assert_eq!(
            (state.current, state.previous, state.healthy, state.attempts),
            (v("26.1.2"), Some(v("26.1.1")), false, 0)
        );
        assert!(!app_dir(&root, &v("26.1.0")).exists());
        assert!(!root.join("app-26.1.9.partial").exists());
        let executable = app_dir(&root, &v("26.1.2")).join("asterune-studio");
        assert_eq!(install_of(&executable), Some((root.clone(), v("26.1.2"))));
        let _ = asterune_platform::fs::remove_dir_all(&root);
    }

    #[test]
    fn build_in_use_is_not_pruned() {
        let root = scratch("in-use");
        for version in ["26.1.0", "26.1.1", "26.1.2"] {
            asterune_platform::fs::create_dir_all(app_dir(&root, &v(version))).unwrap();
        }
        let state = State {
            current: v("26.1.2"),
            previous: Some(v("26.1.1")),
            staged: None,
            healthy: true,
            attempts: 0,
            rolled_back_from: None,
        };
        let held = hold(&root, "app-26.1.0").unwrap();
        prune(&root, &state);
        assert!(app_dir(&root, &v("26.1.0")).is_dir());
        drop(held);
        prune(&root, &state);
        assert!(!app_dir(&root, &v("26.1.0")).exists());
        let _ = asterune_platform::fs::remove_dir_all(&root);
    }

    #[test]
    fn startup_failure_rolls_back_build() {
        let root = scratch("rollback");
        for version in ["26.1.1", "26.1.2"] {
            asterune_platform::fs::create_dir_all(app_dir(&root, &v(version))).unwrap();
        }
        write(
            &root,
            &State {
                current: v("26.1.1"),
                previous: None,
                staged: Some(v("26.1.2")),
                healthy: true,
                attempts: 0,
                rolled_back_from: None,
            },
        )
        .unwrap();
        for _ in 0..GIVE_UP {
            let (_, state) = prepare(&root).unwrap();
            assert_eq!(state.current, v("26.1.2"));
            count_start(&root, v("26.1.2")).unwrap();
        }
        let (launch, state) = prepare(&root).unwrap();
        assert_eq!(
            launch,
            Launch::RolledBack {
                from: v("26.1.2"),
                to: v("26.1.1")
            }
        );
        assert_eq!(
            (state.healthy, state.rolled_back_from),
            (true, Some(v("26.1.2")))
        );
        assert!(!app_dir(&root, &v("26.1.2")).exists());
        asterune_platform::fs::create_dir_all(app_dir(&root, &v("26.1.2"))).unwrap();
        assert_eq!(take_rolled_back(&root).unwrap(), Some(v("26.1.2")));
        assert_eq!(take_rolled_back(&root).unwrap(), None);
        stage(&root, v("26.1.2")).unwrap();
        prepare(&root).unwrap();
        count_start(&root, v("26.1.2")).unwrap();
        mark_healthy(&root, v("26.1.1")).unwrap();
        assert!(!read(&root).unwrap().healthy);
        mark_healthy(&root, v("26.1.2")).unwrap();
        let (launch, state) = prepare(&root).unwrap();
        assert_eq!(launch, Launch::Current(v("26.1.2")));
        assert_eq!(state.attempts, 0);
        let _ = asterune_platform::fs::remove_dir_all(&root);
    }
}
