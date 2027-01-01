use asterune_platform::time::{Duration, Instant, SystemTime};
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use crate::World;
use crate::settings;

const LOOK_EVERY: Duration = Duration::from_millis(200);
const HEARTBEAT: Duration = Duration::from_secs(2);
const GONE_AFTER: Duration = Duration::from_secs(10);

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct SessionInfo {
    pub pid: u32,
    pub role: String,
    pub project: Option<PathBuf>,
    pub place: String,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "command", rename_all = "camelCase")]
pub enum Command {
    Get { id: String },
    Set { id: String, value: String },
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Reply {
    pub value: Option<String>,
    pub error: Option<String>,
}

pub fn sessions_folder() -> PathBuf {
    std::env::var_os("XDG_RUNTIME_DIR")
        .filter(|dir| !dir.is_empty())
        .map(PathBuf::from)
        .unwrap_or_else(asterune_platform::fs::temp_dir)
        .join("asterune-sessions")
}

pub struct SessionChannel {
    dir: PathBuf,
    info: SessionInfo,
    looked_at: Instant,
    touched_at: Instant,
}

impl SessionChannel {
    pub fn open(info: SessionInfo) -> Option<Self> {
        Self::open_in(&sessions_folder(), info)
    }

    pub fn open_in(root: &Path, info: SessionInfo) -> Option<Self> {
        let dir = root.join(info.pid.to_string());
        asterune_platform::fs::create_dir_all(dir.join("commands")).ok()?;
        let channel = Self {
            dir,
            info,
            looked_at: Instant::now(),
            touched_at: Instant::now(),
        };
        channel.write_info().ok()?;
        Some(channel)
    }

    fn write_info(&self) -> std::io::Result<()> {
        let text = serde_json::to_string_pretty(&self.info).map_err(std::io::Error::other)?;
        asterune_platform::fs::write(self.dir.join("session.json"), text)
    }

    pub fn set_place(&mut self, place: &str) {
        if self.info.place != place {
            self.info.place = place.to_owned();
            let _ = self.write_info();
        }
    }

    pub fn poll(&mut self, world: &mut World) {
        if self.touched_at.elapsed() >= HEARTBEAT {
            self.touched_at = Instant::now();
            let _ = self.write_info();
        }
        if self.looked_at.elapsed() < LOOK_EVERY {
            return;
        }
        self.looked_at = Instant::now();
        let Ok(entries) = asterune_platform::fs::read_dir(self.dir.join("commands")) else {
            return;
        };
        let mut commands: Vec<PathBuf> = entries
            .filter_map(|entry| entry.ok().map(|entry| entry.path()))
            .filter(|path| path.extension().is_some_and(|ext| ext == "json"))
            .collect();
        commands.sort();
        for path in commands {
            let reply = match asterune_platform::fs::read_to_string(&path)
                .ok()
                .and_then(|text| serde_json::from_str::<Command>(&text).ok())
            {
                Some(command) => answer(world, command),
                None => Reply {
                    value: None,
                    error: Some("the command could not be read".to_owned()),
                },
            };
            let _ = asterune_platform::fs::remove_file(&path);
            if let Ok(text) = serde_json::to_string(&reply) {
                let _ = asterune_platform::fs::write(path.with_extension("reply"), text);
            }
        }
    }
}

impl Drop for SessionChannel {
    fn drop(&mut self) {
        let _ = asterune_platform::fs::remove_dir_all(&self.dir);
    }
}

pub fn answer(world: &mut World, command: Command) -> Reply {
    let failed = |error: String| Reply {
        value: None,
        error: Some(error),
    };
    let (id, value) = match command {
        Command::Get { id } => (id, None),
        Command::Set { id, value } => (id, Some(value)),
    };
    let Some((_, spec)) = crate::project_settings::find(&id) else {
        return failed(format!(
            "no setting is named {id} (asterune config list shows them)"
        ));
    };
    if let Some(text) = value {
        if spec.user {
            return failed(format!(
                "{id} is the player's own: the player changes it in the game's settings"
            ));
        }
        let current = match world.setting(&id) {
            Ok(current) => current,
            Err(error) => return failed(error.to_string()),
        };
        let Some(parsed) = settings::parse_text(&text, &current) else {
            return failed(format!("{text:?} is not a value {id} takes"));
        };
        if let Err(error) = world.set_setting(&id, parsed) {
            return failed(error.to_string());
        }
    }
    match world.setting(&id) {
        Ok(value) => Reply {
            value: Some(settings::shown(&value)),
            error: None,
        },
        Err(error) => failed(error.to_string()),
    }
}

pub fn sessions() -> Vec<SessionInfo> {
    sessions_in(&sessions_folder())
}

pub fn sessions_in(root: &Path) -> Vec<SessionInfo> {
    let Ok(entries) = asterune_platform::fs::read_dir(root) else {
        return Vec::new();
    };
    let mut found: Vec<(SystemTime, SessionInfo)> = Vec::new();
    for entry in entries.filter_map(Result::ok) {
        let info_path = entry.path().join("session.json");
        let touched = asterune_platform::fs::metadata(&info_path)
            .and_then(|meta| meta.modified())
            .ok();
        let alive = touched.is_some_and(|at| at.elapsed().is_ok_and(|age| age < GONE_AFTER));
        let info = asterune_platform::fs::read_to_string(&info_path)
            .ok()
            .and_then(|text| serde_json::from_str::<SessionInfo>(&text).ok());
        match (alive, info) {
            (true, Some(info)) => found.push((touched.unwrap_or(SystemTime::UNIX_EPOCH), info)),
            _ => {
                let _ = asterune_platform::fs::remove_dir_all(entry.path());
            }
        }
    }
    found.sort_by_key(|entry| std::cmp::Reverse(entry.0));
    found.into_iter().map(|(_, info)| info).collect()
}

pub fn send(pid: u32, command: &Command, patience: Duration) -> Result<Reply, String> {
    send_in(&sessions_folder(), pid, command, patience)
}

pub fn send_in(
    root: &Path,
    pid: u32,
    command: &Command,
    patience: Duration,
) -> Result<Reply, String> {
    let commands = root.join(pid.to_string()).join("commands");
    if !asterune_platform::fs::is_dir(&commands) {
        return Err(format!("no session {pid} is running"));
    }
    let stamp = SystemTime::now()
        .duration_since(SystemTime::UNIX_EPOCH)
        .unwrap_or_default()
        .as_nanos();
    let path = commands.join(format!("{stamp}-{}.json", asterune_platform::process_id()));
    let partial = path.with_extension("partial");
    let text = serde_json::to_string(command).map_err(|error| error.to_string())?;
    asterune_platform::fs::write(&partial, text).map_err(|error| error.to_string())?;
    asterune_platform::fs::rename(&partial, &path).map_err(|error| error.to_string())?;
    let reply = path.with_extension("reply");
    let started = Instant::now();
    while started.elapsed() < patience {
        if let Ok(text) = asterune_platform::fs::read_to_string(&reply) {
            let _ = asterune_platform::fs::remove_file(&reply);
            return serde_json::from_str(&text).map_err(|error| error.to_string());
        }
        asterune_platform::thread::sleep(Duration::from_millis(20));
    }
    let _ = asterune_platform::fs::remove_file(&path);
    Err(format!(
        "session {pid} did not answer (is it paused at a breakpoint?)"
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn session_answers_commands_through_folder() {
        let root = asterune_testkit::scratch_path("live-settings");
        let info = SessionInfo {
            pid: 4242,
            role: "offline".into(),
            project: Some(PathBuf::from("/games/spin")),
            place: "start".into(),
        };
        let mut channel = SessionChannel::open_in(&root, info.clone()).unwrap();
        assert_eq!(sessions_in(&root), [info]);
        let mut world = World::new();
        let session = asterune_platform::thread::scope(|scope| {
            let asking = scope.spawn(|| {
                send_in(
                    &root,
                    4242,
                    &Command::Set {
                        id: "Physics.Gravity".into(),
                        value: "30".into(),
                    },
                    Duration::from_secs(5),
                )
            });
            while !asking.is_finished() {
                channel.looked_at = Instant::now() - LOOK_EVERY;
                channel.poll(&mut world);
                asterune_platform::thread::sleep(Duration::from_millis(10));
            }
            asking.join().unwrap()
        });
        let reply = session.unwrap();
        assert_eq!(reply.error, None);
        assert_eq!(reply.value.as_deref(), Some("30"));
        assert_eq!(
            settings::shown(&world.setting("Physics.Gravity").unwrap()),
            "30"
        );

        let refused = answer(
            &mut world,
            Command::Set {
                id: "runtime.preset".into(),
                value: "headless".into(),
            },
        );
        assert!(refused.error.unwrap().contains("no setting is named"));
        assert!(
            send_in(
                &root,
                7,
                &Command::Get {
                    id: "Physics.Gravity".into()
                },
                Duration::from_millis(10)
            )
            .is_err()
        );
        drop(channel);
        assert!(sessions_in(&root).is_empty(), "its folder went with it");
        let _ = asterune_platform::fs::remove_dir_all(root);
    }
}
