use std::collections::BTreeSet;

use serde::{Deserialize, Serialize};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Tier {
    Game,
    Shipped,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum Capability {
    Window,
    Saves,
    FilePickers,
    ClipboardWrite,
    OpenUrl,
    ClientHttp,
    RawFiles,
    ClipboardRead,
    Sockets,
    Process,
    NativeModules,
    GamePlatform,
}

impl Capability {
    pub const ALL: [Self; 12] = [
        Self::Window,
        Self::Saves,
        Self::FilePickers,
        Self::ClipboardWrite,
        Self::OpenUrl,
        Self::ClientHttp,
        Self::RawFiles,
        Self::ClipboardRead,
        Self::Sockets,
        Self::Process,
        Self::NativeModules,
        Self::GamePlatform,
    ];

    pub const DEFAULTS: [Self; 7] = [
        Self::Window,
        Self::Saves,
        Self::FilePickers,
        Self::ClipboardWrite,
        Self::OpenUrl,
        Self::RawFiles,
        Self::GamePlatform,
    ];

    pub fn name(self) -> &'static str {
        match self {
            Self::Window => "Window",
            Self::Saves => "Saves",
            Self::FilePickers => "FilePickers",
            Self::ClipboardWrite => "ClipboardWrite",
            Self::OpenUrl => "OpenUrl",
            Self::ClientHttp => "ClientHttp",
            Self::RawFiles => "RawFiles",
            Self::ClipboardRead => "ClipboardRead",
            Self::Sockets => "Sockets",
            Self::Process => "Process",
            Self::NativeModules => "NativeModules",
            Self::GamePlatform => "GamePlatform",
        }
    }

    pub fn key(self) -> &'static str {
        match self {
            Self::Window => "window",
            Self::Saves => "saves",
            Self::FilePickers => "filePickers",
            Self::ClipboardWrite => "clipboardWrite",
            Self::OpenUrl => "openUrl",
            Self::ClientHttp => "clientHttp",
            Self::RawFiles => "rawFiles",
            Self::ClipboardRead => "clipboardRead",
            Self::Sockets => "sockets",
            Self::Process => "process",
            Self::NativeModules => "nativeModules",
            Self::GamePlatform => "gamePlatform",
        }
    }

    pub fn parse(text: &str) -> Option<Self> {
        Self::ALL
            .into_iter()
            .find(|capability| capability.key() == text || capability.name() == text)
    }

    pub fn tier(self) -> Tier {
        match self {
            Self::Window
            | Self::Saves
            | Self::FilePickers
            | Self::ClipboardWrite
            | Self::OpenUrl
            | Self::ClientHttp => Tier::Game,
            Self::RawFiles
            | Self::ClipboardRead
            | Self::Sockets
            | Self::Process
            | Self::NativeModules
            | Self::GamePlatform => Tier::Shipped,
        }
    }

    pub fn summary(self) -> &'static str {
        match self {
            Self::Window => "Change the window: title, mode, size, position.",
            Self::Saves => "Keep files in the game's own save and cache folders.",
            Self::FilePickers => "Open and save files the player picks.",
            Self::ClipboardWrite => "Copy text to the clipboard.",
            Self::OpenUrl => "Open web links (the player confirms each).",
            Self::ClientHttp => "Make HTTP requests from the player's machine.",
            Self::RawFiles => "Read and write any file by its path.",
            Self::ClipboardRead => "Read the clipboard.",
            Self::Sockets => "Open UDP and TCP connections.",
            Self::Process => "Start other programs.",
            Self::NativeModules => "Run the project's own Rust code from Astra.",
            Self::GamePlatform => {
                "Unlock achievements, set rich presence and open the store's overlay."
            }
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Capabilities {
    pub allowed: BTreeSet<Capability>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub allowed_hosts: Vec<String>,
    #[serde(default = "default_quota", skip_serializing_if = "is_default_quota")]
    pub file_quota: u64,
}

pub const DEFAULT_FILE_QUOTA: u64 = 1 << 30;

fn default_quota() -> u64 {
    DEFAULT_FILE_QUOTA
}

fn is_default_quota(quota: &u64) -> bool {
    *quota == DEFAULT_FILE_QUOTA
}

impl Default for Capabilities {
    fn default() -> Self {
        Self {
            allowed: Capability::DEFAULTS.into_iter().collect(),
            allowed_hosts: Vec::new(),
            file_quota: DEFAULT_FILE_QUOTA,
        }
    }
}

impl Capabilities {
    pub fn none() -> Self {
        Self {
            allowed: BTreeSet::new(),
            ..Self::default()
        }
    }

    pub fn all() -> Self {
        Self {
            allowed: Capability::ALL.into_iter().collect(),
            ..Self::default()
        }
    }

    pub fn with(mut self, capability: Capability) -> Self {
        self.allowed.insert(capability);
        self
    }

    pub fn without(mut self, capability: Capability) -> Self {
        self.allowed.remove(&capability);
        self
    }

    pub fn with_hosts<I: IntoIterator<Item = S>, S: Into<String>>(mut self, hosts: I) -> Self {
        self.allowed_hosts = hosts.into_iter().map(Into::into).collect();
        self
    }

    pub fn with_quota(mut self, bytes: u64) -> Self {
        self.file_quota = bytes;
        self
    }

    pub fn is_default(&self) -> bool {
        *self == Self::default()
    }

    pub fn allows(&self, capability: Capability) -> bool {
        self.allowed.contains(&capability)
    }

    pub fn host_allowed(&self, host: &str) -> bool {
        let host = host.trim_end_matches('.').to_ascii_lowercase();
        self.allowed_hosts.iter().any(|allowed| {
            let allowed = allowed.trim().trim_end_matches('.').to_ascii_lowercase();
            match allowed.strip_prefix("*.") {
                Some(domain) => {
                    host == domain
                        || host
                            .strip_suffix(domain)
                            .is_some_and(|head| head.ends_with('.'))
                }
                None => host == allowed,
            }
        })
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub enum ShippedScripts {
    #[default]
    All,
    Exported,
    Hashes(std::sync::Arc<BTreeSet<String>>),
    Untrusted,
}

impl ShippedScripts {
    pub fn hashes(hashes: impl IntoIterator<Item = String>) -> Self {
        Self::Hashes(std::sync::Arc::new(hashes.into_iter().collect()))
    }

    pub fn of_export(listed: Option<&[String]>, own_server: bool) -> Self {
        match listed {
            Some(hashes) => Self::hashes(hashes.iter().cloned()),
            None if own_server => Self::Exported,
            None => Self::All,
        }
    }

    pub fn contains(&self, hash: &str) -> bool {
        match self {
            Self::All | Self::Exported => true,
            Self::Hashes(hashes) => hashes.contains(hash),
            Self::Untrusted => false,
        }
    }

    pub fn runs_compiled(&self, source: &str) -> bool {
        match self {
            Self::Exported => true,
            Self::Hashes(hashes) => hashes.contains(&script_hash(source.as_bytes())),
            Self::All | Self::Untrusted => false,
        }
    }
}

pub fn script_hash(code: &[u8]) -> String {
    use sha2::Digest;
    let digest = sha2::Sha256::digest(code);
    let mut text = String::with_capacity(64);
    for byte in digest {
        text.push_str(&format!("{byte:02x}"));
    }
    text
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn defaults_add_raw_files_and_game_platform_as_only_shipped_tier() {
        let defaults = Capabilities::default();
        assert_eq!(
            defaults.allowed.iter().map(|c| c.key()).collect::<Vec<_>>(),
            [
                "window",
                "saves",
                "filePickers",
                "clipboardWrite",
                "openUrl",
                "rawFiles",
                "gamePlatform"
            ]
        );
        let shipped: Vec<_> = defaults
            .allowed
            .iter()
            .filter(|c| c.tier() == Tier::Shipped)
            .collect();
        assert_eq!(shipped, [&Capability::RawFiles, &Capability::GamePlatform]);
    }

    #[test]
    fn parse_accepts_key_or_name() {
        for capability in Capability::ALL {
            assert_eq!(Capability::parse(capability.key()), Some(capability));
            assert_eq!(Capability::parse(capability.name()), Some(capability));
        }
        assert_eq!(Capability::parse("everything"), None);
    }

    #[test]
    fn host_wildcard_matches_subdomains_only() {
        let capabilities = Capabilities::none().with_hosts(["*.example.com", "API.test"]);
        assert!(capabilities.host_allowed("example.com"));
        assert!(capabilities.host_allowed("a.b.example.com"));
        assert!(capabilities.host_allowed("api.test."));
        assert!(!capabilities.host_allowed("badexample.com"));
        assert!(!capabilities.host_allowed("example.com.evil"));
        assert!(!capabilities.host_allowed("other.test"));
    }

    #[test]
    fn json_keys_are_camel_case() {
        let capabilities = Capabilities::none()
            .with(Capability::ClientHttp)
            .with_hosts(["api.test"]);
        let json = serde_json::to_value(&capabilities).unwrap();
        assert_eq!(
            json,
            serde_json::json!({ "allowed": ["clientHttp"], "allowedHosts": ["api.test"] })
        );
        assert_eq!(
            serde_json::from_value::<Capabilities>(json).unwrap(),
            capabilities
        );
    }

    #[test]
    fn script_hash_is_sha256_hex() {
        assert_eq!(
            script_hash(b"abc"),
            "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"
        );
    }
}
