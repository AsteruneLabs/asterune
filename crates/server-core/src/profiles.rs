use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use anyhow::{Context, Result, bail};
#[cfg(not(target_family = "wasm"))]
use asterune_game_core::{game, instance::InstanceComponent, serialize};
use serde::{Deserialize, Serialize};

pub const PROFILES_FILE: &str = "asterune.server.json";

pub const FORMAT_VERSION: u16 = 1;

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Lifecycle {
    #[default]
    Persistent,
    Session,
}

impl Lifecycle {
    pub const fn key(self) -> &'static str {
        match self {
            Self::Persistent => "persistent",
            Self::Session => "session",
        }
    }
}

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum JoinPolicyKind {
    #[default]
    Public,
    Reserved,
}

impl JoinPolicyKind {
    pub const fn key(self) -> &'static str {
        match self {
            Self::Public => "public",
            Self::Reserved => "reserved",
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ServerProfile {
    pub id: String,
    pub label: String,
    pub places: Vec<String>,
    pub place_tags: Vec<String>,
    pub max_players: usize,
    pub lifecycle: Lifecycle,
    pub join_policy: JoinPolicyKind,
    pub idle_shutdown_seconds: Option<u64>,
    pub http: bool,
    pub http_private_networks: bool,
    pub http_hosts: Vec<String>,
    pub builtin: bool,
}

impl ServerProfile {
    pub fn admits(&self, place: &str, tags: &[String]) -> bool {
        if self.places.is_empty() && self.place_tags.is_empty() {
            return true;
        }
        self.places.iter().any(|named| named == place)
            || self
                .place_tags
                .iter()
                .any(|wanted| tags.iter().any(|tag| tag == wanted))
    }

    pub fn default_place(&self) -> Option<&str> {
        self.places.first().map(String::as_str)
    }
}

pub const DEFAULT: &str = "default";

pub fn builtin() -> ServerProfile {
    ServerProfile {
        id: DEFAULT.to_owned(),
        label: "Default".to_owned(),
        places: Vec::new(),
        place_tags: Vec::new(),
        max_players: 16,
        lifecycle: Lifecycle::Persistent,
        join_policy: JoinPolicyKind::Public,
        idle_shutdown_seconds: None,
        http: true,
        http_private_networks: false,
        http_hosts: Vec::new(),
        builtin: true,
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct ProfileEntry {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub label: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub places: Option<Vec<String>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub place_tags: Option<Vec<String>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub max_players: Option<usize>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub lifecycle: Option<Lifecycle>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub join_policy: Option<JoinPolicyKind>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub idle_shutdown_seconds: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub http: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub http_private_networks: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub http_hosts: Option<Vec<String>>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct ProfileFile {
    pub format_version: u16,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub profiles: BTreeMap<String, ProfileEntry>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ServerSettings {
    pub profiles: Vec<ServerProfile>,
    pub written: bool,
}

impl Default for ServerSettings {
    fn default() -> Self {
        Self {
            profiles: vec![builtin()],
            written: false,
        }
    }
}

impl ServerSettings {
    pub fn get(&self, id: &str) -> Option<&ServerProfile> {
        self.profiles.iter().find(|profile| profile.id == id)
    }

    pub fn default_profile(&self) -> &ServerProfile {
        self.get(DEFAULT)
            .or_else(|| self.profiles.first())
            .expect("there is always at least the built-in")
    }
}

pub fn read(root: &Path) -> Result<ServerSettings> {
    let path = root.join(PROFILES_FILE);
    let Ok(bytes) = std::fs::read(&path) else {
        return Ok(ServerSettings::default());
    };
    let file: ProfileFile = serde_json::from_slice(&bytes)
        .with_context(|| format!("{} is not a server profile file", path.display()))?;
    if file.format_version != FORMAT_VERSION {
        bail!(
            "{} is format {} and this build reads format {FORMAT_VERSION}",
            path.display(),
            file.format_version
        );
    }
    Ok(merge(file))
}

pub fn merge(file: ProfileFile) -> ServerSettings {
    let mut profiles = vec![builtin()];
    for (id, entry) in file.profiles {
        let base = profiles
            .iter()
            .find(|profile| profile.id == id)
            .cloned()
            .unwrap_or_else(|| ServerProfile {
                id: id.clone(),
                label: id.clone(),
                builtin: false,
                ..builtin()
            });
        let resolved = ServerProfile {
            id: id.clone(),
            label: entry
                .label
                .map(|label| label.trim().to_owned())
                .filter(|label| !label.is_empty())
                .unwrap_or(base.label),
            places: entry.places.unwrap_or(base.places),
            place_tags: entry.place_tags.unwrap_or(base.place_tags),
            max_players: entry.max_players.unwrap_or(base.max_players).clamp(1, 1024),
            lifecycle: entry.lifecycle.unwrap_or(base.lifecycle),
            join_policy: entry.join_policy.unwrap_or(base.join_policy),
            idle_shutdown_seconds: entry.idle_shutdown_seconds.or(base.idle_shutdown_seconds),
            http: entry.http.unwrap_or(base.http),
            http_private_networks: entry
                .http_private_networks
                .unwrap_or(base.http_private_networks),
            http_hosts: entry.http_hosts.unwrap_or(base.http_hosts),
            builtin: false,
        };
        match profiles.iter_mut().find(|profile| profile.id == id) {
            Some(existing) => *existing = resolved,
            None => profiles.push(resolved),
        }
    }
    ServerSettings {
        profiles,
        written: true,
    }
}

pub fn write(root: &Path, file: &ProfileFile) -> Result<PathBuf> {
    let path = root.join(PROFILES_FILE);
    let json = serde_json::to_string_pretty(file).expect("the profiles are plain JSON");
    std::fs::write(&path, format!("{json}\n"))
        .with_context(|| format!("failed to write {}", path.display()))?;
    Ok(path)
}

pub fn starter() -> ProfileFile {
    let mut profiles = BTreeMap::new();
    profiles.insert(
        "lobby".to_owned(),
        ProfileEntry {
            label: Some("Lobby".to_owned()),
            places: Some(vec!["menu".to_owned()]),
            max_players: Some(32),
            lifecycle: Some(Lifecycle::Persistent),
            join_policy: Some(JoinPolicyKind::Public),
            ..ProfileEntry::default()
        },
    );
    profiles.insert(
        "match".to_owned(),
        ProfileEntry {
            label: Some("Match".to_owned()),
            place_tags: Some(vec!["match-map".to_owned()]),
            max_players: Some(8),
            lifecycle: Some(Lifecycle::Session),
            join_policy: Some(JoinPolicyKind::Reserved),
            idle_shutdown_seconds: Some(45),
            ..ProfileEntry::default()
        },
    );
    ProfileFile {
        format_version: FORMAT_VERSION,
        profiles,
    }
}

#[cfg(not(target_family = "wasm"))]
pub fn game_name(place: &crate::PlaceSource) -> Option<String> {
    let bytes = place.read_bundle()?.ok()?;
    let bundle = game::load_bundle(&bytes).ok()?;
    let name = bundle.manifest.name.trim().to_owned();
    (!name.is_empty()).then_some(name)
}

#[cfg(not(target_family = "wasm"))]
pub fn network_settings(
    place: &crate::PlaceSource,
) -> asterune_game_core::instance::NetworkSettingsComponent {
    use asterune_game_core::instance::NetworkSettingsComponent;
    if let Some(bytes) = place.read_bundle() {
        let resolved = bytes
            .ok()
            .and_then(|bytes| game::load_bundle(&bytes).ok())
            .map(|bundle| {
                bundle
                    .settings
                    .resolve(asterune_game_core::project_settings::Platform::Server)
            })
            .unwrap_or_default();
        return NetworkSettingsComponent::from_settings(&resolved);
    }
    let astx = place
        .place_path
        .as_ref()
        .and_then(|path| std::fs::read(path).ok());
    let Some(astx) = astx else {
        return NetworkSettingsComponent::default();
    };
    let Ok(arena) = serialize::load_astx(&astx) else {
        return NetworkSettingsComponent::default();
    };
    arena
        .iter()
        .find_map(|node| match &node.component {
            InstanceComponent::NetworkSettings(settings) => Some(*settings),
            _ => None,
        })
        .unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn scratch(tag: &str) -> PathBuf {
        asterune_testkit::scratch(&format!("server-profiles-{tag}"))
    }

    #[test]
    fn missing_profiles_file_uses_default() {
        let root = scratch("builtin");
        let settings = read(&root).unwrap();
        assert!(!settings.written);
        assert_eq!(settings.profiles.len(), 1);
        let default = settings.default_profile();
        assert_eq!(default.id, DEFAULT);
        assert!(
            default.admits("anything", &[]),
            "a profile that names no place takes any place"
        );
        assert_eq!(default.lifecycle, Lifecycle::Persistent);
        assert_eq!(default.idle_shutdown_seconds, None);
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn profiles_file_overrides_fields() {
        let root = scratch("file");
        std::fs::write(
            root.join(PROFILES_FILE),
            r#"{
              "formatVersion": 1,
              "profiles": {
                "lobby": {
                  "places": ["menu"],
                  "maxPlayers": 32,
                  "lifecycle": "persistent",
                  "joinPolicy": "public"
                },
                "zombies": {
                  "placeTags": ["zombies-map"],
                  "maxPlayers": 8,
                  "lifecycle": "session",
                  "joinPolicy": "reserved",
                  "idleShutdownSeconds": 45
                },
                "default": { "maxPlayers": 4 }
              }
            }"#,
        )
        .unwrap();
        let settings = read(&root).unwrap();
        assert!(settings.written);

        let lobby = settings.get("lobby").unwrap();
        assert_eq!(lobby.places, vec!["menu"]);
        assert_eq!(lobby.max_players, 32);
        assert!(lobby.admits("menu", &[]));
        assert!(
            !lobby.admits("arena", &[]),
            "a profile that names places takes only those"
        );
        assert_eq!(lobby.default_place(), Some("menu"));

        let zombies = settings.get("zombies").unwrap();
        assert_eq!(zombies.lifecycle, Lifecycle::Session);
        assert_eq!(zombies.join_policy, JoinPolicyKind::Reserved);
        assert_eq!(zombies.idle_shutdown_seconds, Some(45));
        assert!(
            zombies.admits("city", &["zombies-map".to_owned()]),
            "a tag is how a map opts in"
        );
        assert!(!zombies.admits("menu", &[]));
        assert_eq!(
            zombies.default_place(),
            None,
            "a tagged profile is told which place to open"
        );

        let default = settings.get(DEFAULT).unwrap();
        assert_eq!(default.max_players, 4);
        assert!(default.http, "the built-in's other answers survived");
        assert!(
            !default.builtin,
            "a profile the project wrote is not one of ours"
        );
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn unreadable_profiles_file_returns_error() {
        let root = scratch("broken");
        std::fs::write(root.join(PROFILES_FILE), "{ not json").unwrap();
        assert!(
            read(&root)
                .unwrap_err()
                .to_string()
                .contains("server profile file")
        );
        std::fs::write(root.join(PROFILES_FILE), r#"{"formatVersion": 9}"#).unwrap();
        assert!(read(&root).unwrap_err().to_string().contains("format 9"));
        std::fs::write(
            root.join(PROFILES_FILE),
            r#"{"formatVersion": 1, "profiles": {"x": {"maxplayers": 8}}}"#,
        )
        .unwrap();
        assert!(read(&root).is_err(), "an unknown field was accepted");
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn starter_profiles_round_trip_and_clamp() {
        let root = scratch("starter");
        write(&root, &starter()).unwrap();
        let settings = read(&root).unwrap();
        assert_eq!(settings.get("lobby").unwrap().max_players, 32);
        assert_eq!(
            settings.get("match").unwrap().idle_shutdown_seconds,
            Some(45)
        );

        std::fs::write(
            root.join(PROFILES_FILE),
            r#"{"formatVersion": 1, "profiles": {"huge": {"maxPlayers": 100000}, "none": {"maxPlayers": 0}}}"#,
        )
        .unwrap();
        let settings = read(&root).unwrap();
        assert_eq!(settings.get("huge").unwrap().max_players, 1024);
        assert_eq!(settings.get("none").unwrap().max_players, 1);
        std::fs::remove_dir_all(root).unwrap();
    }
}
