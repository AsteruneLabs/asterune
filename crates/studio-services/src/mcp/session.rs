use asterune_platform::time::{SystemTime, UNIX_EPOCH};
use std::path::{Path, PathBuf};

use anyhow::{Context, Result};
use serde::{Deserialize, Serialize};

use crate::atomic_file;

const FRESH: u64 = 30;

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Session {
    pub port: u16,
    pub token: String,
    pub project: String,
    pub path: String,
    pub place: Option<String>,
    pub pid: u32,
    pub started: u64,
    pub heartbeat: u64,
    #[serde(skip)]
    pub file: PathBuf,
}

impl Session {
    pub fn fresh(&self) -> bool {
        now().saturating_sub(self.heartbeat) <= FRESH
    }
    pub fn matches(&self, wanted: &str) -> bool {
        let wanted = wanted.trim().to_lowercase();
        if wanted.is_empty() {
            return true;
        }
        self.project.to_lowercase() == wanted
            || self.path.to_lowercase() == wanted
            || Path::new(&self.path)
                .file_name()
                .is_some_and(|name| name.to_string_lossy().to_lowercase() == wanted)
    }
    pub fn label(&self) -> String {
        match &self.place {
            Some(place) => format!("{} ({place}) [{}]", self.project, self.path),
            None => format!("{} [{}]", self.project, self.path),
        }
    }
}

pub fn alive(session: &Session) -> bool {
    #[cfg(any(unix, windows))]
    {
        crate::session::process_alive(session.pid)
    }
    #[cfg(not(any(unix, windows)))]
    {
        session.fresh()
    }
}

pub fn now() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|since| since.as_secs())
        .unwrap_or_default()
}

fn directories() -> Vec<PathBuf> {
    if let Some(pinned) = asterune_env::STUDIO_MCP_DIR.os() {
        let path = PathBuf::from(pinned);
        if !path.as_os_str().is_empty() {
            return vec![path];
        }
    }
    if cfg!(any(test, feature = "test-support")) {
        return vec![asterune_platform::fs::temp_dir().join(format!(
            "asterune-studio-test-{}",
            asterune_platform::process_id()
        ))];
    }
    let mut directories = Vec::new();
    if let Some(runtime) = runtime_directory(std::env::var_os("XDG_RUNTIME_DIR")) {
        directories.push(
            runtime
                .join(
                    asterune_version::BUILD
                        .channel
                        .settings_folder(asterune_version::Os::Linux),
                )
                .join("studio-mcp"),
        );
    }
    directories.extend(crate::settings::config_root().map(|config| config.join("studio-mcp")));
    directories
}

fn runtime_directory(configured: Option<std::ffi::OsString>) -> Option<PathBuf> {
    configured
        .map(PathBuf::from)
        .or_else(platform_runtime_directory)
}

#[cfg(target_os = "linux")]
fn platform_runtime_directory() -> Option<PathBuf> {
    // SAFETY: `geteuid` has no preconditions and does not dereference pointers.
    Some(PathBuf::from(format!("/run/user/{}", unsafe {
        libc::geteuid()
    })))
}

#[cfg(not(target_os = "linux"))]
fn platform_runtime_directory() -> Option<PathBuf> {
    None
}

pub fn live() -> Vec<Session> {
    live_in(&directories())
}

fn live_in(directories: &[PathBuf]) -> Vec<Session> {
    let mut sessions = Vec::new();
    for directory in directories {
        let Ok(entries) = asterune_platform::fs::read_dir(directory) else {
            continue;
        };
        for entry in entries.flatten() {
            let path = entry.path();
            if path.extension().is_none_or(|kind| kind != "json") {
                continue;
            }
            let session = asterune_platform::fs::read(&path)
                .ok()
                .and_then(|bytes| serde_json::from_slice::<Session>(&bytes).ok())
                .map(|session| Session {
                    file: path.clone(),
                    ..session
                });
            match session {
                Some(session) if alive(&session) => sessions.push(session),
                _ => {
                    let _ = asterune_platform::fs::remove_file(&path);
                }
            }
        }
    }
    sessions.sort_by_key(|session| (!session.fresh(), std::cmp::Reverse(session.started)));
    sessions
}

pub struct Registration {
    path: PathBuf,
    session: Session,
}

impl Registration {
    pub fn publish(session: Session) -> Result<Self> {
        Self::publish_in(&directories(), session)
    }

    fn publish_in(directories: &[PathBuf], session: Session) -> Result<Self> {
        let mut last = None;
        for directory in directories {
            match write_in(directory, &session) {
                Ok(path) => {
                    return Ok(Self { path, session });
                }
                Err(error) => last = Some(error),
            }
        }
        Err(last.unwrap_or_else(|| {
            anyhow::anyhow!("Cannot locate a user directory for MCP session discovery")
        }))
        .context("Failed to register this Studio session for MCP discovery")
    }
    pub fn path(&self) -> &Path {
        &self.path
    }
    pub fn touch(&mut self) {
        self.session.heartbeat = now();
        let _ = write_file(&self.path, &self.session);
    }
}

impl Drop for Registration {
    fn drop(&mut self) {
        let _ = asterune_platform::fs::remove_file(&self.path);
    }
}

fn write_in(directory: &Path, session: &Session) -> Result<PathBuf> {
    asterune_platform::fs::create_dir_all(directory)
        .with_context(|| format!("could not create {}", directory.display()))?;
    restrict(directory, 0o700);
    let path = directory.join(format!("{}.json", session.pid));
    write_file(&path, session)?;
    Ok(path)
}

fn write_file(path: &Path, session: &Session) -> Result<()> {
    let contents = serde_json::to_vec_pretty(session)?;
    atomic_file::write_private(path, &contents)
        .with_context(|| format!("could not write {}", path.display()))
}

#[cfg(unix)]
fn restrict(path: &Path, mode: u32) {
    use std::os::unix::fs::PermissionsExt;
    let _ = asterune_platform::fs::set_permissions(
        path,
        asterune_platform::fs::Permissions::from_mode(mode),
    );
}
#[cfg(not(unix))]
fn restrict(_path: &Path, _mode: u32) {}

pub fn token() -> String {
    use rand::RngExt;
    let bytes: [u8; 32] = rand::rng().random();
    bytes.iter().map(|byte| format!("{byte:02x}")).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample(pid: u32, started: u64) -> Session {
        Session {
            port: 40_000 + (pid % 1_000) as u16,
            token: token(),
            project: format!("Project {pid}"),
            path: format!("/tmp/project-{pid}"),
            place: None,
            pid,
            started,
            heartbeat: now(),
            file: PathBuf::new(),
        }
    }

    #[test]
    fn session_discovery_order() {
        let directory = tempdir("discovery");
        let directories = [directory.clone()];
        let mine = asterune_platform::process_id();
        let older = Registration::publish_in(
            &directories,
            Session {
                pid: mine,
                ..sample(mine, now() - 60)
            },
        )
        .unwrap();
        let phantom = u32::MAX;
        Registration::publish_in(
            &directories,
            Session {
                heartbeat: now() - 300,
                ..sample(phantom, now())
            },
        )
        .unwrap();

        let live = live_in(&directories);
        assert_eq!(live.len(), 1, "a dead editor's file is not offered");
        assert_eq!(live[0].pid, mine);
        assert!(!live[0].matches("some other project"));
        assert!(live[0].matches(&format!("Project {mine}")));
        assert!(live[0].matches(&format!("/tmp/project-{mine}")));
        assert!(live[0].matches(""), "no filter matches anything");
        assert!(
            !asterune_platform::fs::read_dir(&directory)
                .unwrap()
                .any(|entry| {
                    entry.unwrap().file_name().to_string_lossy() == format!("{phantom}.json")
                })
        );

        let path = older.path().to_path_buf();
        drop(older);
        assert!(!path.exists(), "closing an editor withdraws its session");
        let _ = asterune_platform::fs::remove_dir_all(&directory);
    }

    #[test]
    fn tokens_are_random_and_valid() {
        let (first, second) = (token(), token());
        assert_ne!(first, second);
        assert_eq!(first.len(), 64);
        assert!(super::super::BridgeConfig::new(0, first).is_ok());
    }

    #[test]
    fn configured_runtime_directory_precedence() {
        let configured = std::ffi::OsString::from("/explicit/runtime");
        assert_eq!(
            runtime_directory(Some(configured)),
            Some(PathBuf::from("/explicit/runtime"))
        );
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn runtime_directory_without_xdg() {
        let directory = runtime_directory(None).expect("Linux has a per-user runtime path");
        // SAFETY: `geteuid` has no preconditions and does not dereference pointers.
        let expected = PathBuf::from(format!("/run/user/{}", unsafe { libc::geteuid() }));
        assert_eq!(directory, expected);
    }

    fn tempdir(name: &str) -> PathBuf {
        let path = asterune_testkit::scratch_path(&format!("session-{name}"));
        let _ = asterune_platform::fs::remove_dir_all(&path);
        path
    }
}
