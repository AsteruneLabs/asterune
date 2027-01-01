use std::path::PathBuf;

use serde::{Deserialize, Serialize};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Mode {
    Off,
    Notify,
    Auto,
}

impl Mode {
    pub fn parse(text: &str) -> Option<Self> {
        match text.trim().to_ascii_lowercase().as_str() {
            "off" | "0" | "false" | "no" => Some(Mode::Off),
            "notify" | "on" | "1" | "true" | "yes" => Some(Mode::Notify),
            "auto" | "download" => Some(Mode::Auto),
            _ => None,
        }
    }

    pub const fn id(self) -> &'static str {
        match self {
            Mode::Off => "off",
            Mode::Notify => "notify",
            Mode::Auto => "auto",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Source {
    Settings,
    Environment,
    Machine,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Policy {
    pub mode: Mode,
    pub source: Source,
}

#[derive(Debug, Default, Deserialize)]
struct MachinePolicy {
    updates: Option<String>,
}

pub fn machine_policy_file() -> Option<PathBuf> {
    if cfg!(target_os = "windows") {
        Some(
            PathBuf::from(std::env::var_os("ProgramData")?)
                .join("Asterune")
                .join("policy.json"),
        )
    } else if cfg!(target_os = "macos") {
        Some(PathBuf::from(
            "/Library/Application Support/Asterune/policy.json",
        ))
    } else {
        Some(PathBuf::from("/etc/asterune/policy.json"))
    }
}

pub fn resolve(check: bool, download: bool) -> Policy {
    let machine = machine_policy_file()
        .and_then(|path| asterune_platform::fs::read(path).ok())
        .and_then(|bytes| serde_json::from_slice::<MachinePolicy>(&bytes).ok())
        .and_then(|policy| policy.updates);
    let environment = asterune_env::UPDATES.string();
    resolve_from(check, download, environment.as_deref(), machine.as_deref())
}

pub fn resolve_from(
    check: bool,
    download: bool,
    environment: Option<&str>,
    machine: Option<&str>,
) -> Policy {
    if let Some(mode) = machine.and_then(Mode::parse) {
        return Policy {
            mode,
            source: Source::Machine,
        };
    }
    if let Some(mode) = environment.and_then(Mode::parse) {
        return Policy {
            mode,
            source: Source::Environment,
        };
    }
    Policy {
        mode: match (check, download) {
            (false, _) => Mode::Off,
            (true, false) => Mode::Notify,
            (true, true) => Mode::Auto,
        },
        source: Source::Settings,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn machine_policy_precedes_environment_and_user_settings() {
        assert_eq!(resolve_from(true, false, None, None).mode, Mode::Notify);
        assert_eq!(resolve_from(true, true, None, None).mode, Mode::Auto);
        assert_eq!(resolve_from(false, true, None, None).mode, Mode::Off);
        assert_eq!(
            resolve_from(true, true, Some("off"), None),
            Policy {
                mode: Mode::Off,
                source: Source::Environment
            }
        );
        assert_eq!(
            resolve_from(false, false, Some("auto"), Some("notify")),
            Policy {
                mode: Mode::Notify,
                source: Source::Machine
            }
        );
        assert_eq!(
            resolve_from(true, false, Some("nonsense"), Some("")).source,
            Source::Settings
        );
    }
}
