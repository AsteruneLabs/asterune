use std::collections::BTreeMap;

use asterune_version::{Channel, Version};
use serde::{Deserialize, Serialize};

pub const SCHEMA: u32 = 1;

pub const LIFETIME_DAYS: i64 = 14;

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Manifest {
    pub schema: u32,
    pub channel: Channel,
    pub issued: String,
    pub expires: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub latest: Option<Release>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub yanked: Vec<Yank>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub previous: Vec<Release>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Release {
    pub version: Version,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub commit: Option<String>,
    pub released: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub notes_url: Option<String>,
    #[serde(default)]
    pub notes: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub rollout: Option<Rollout>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub minimum_direct: Option<Version>,
    pub targets: BTreeMap<String, Target>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Rollout {
    pub percent: u8,
    pub since: String,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Target {
    pub full: BTreeMap<String, Artifact>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub files: Option<Artifact>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub deltas: Vec<Delta>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Artifact {
    pub url: String,
    pub size: u64,
    pub sha256: String,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Delta {
    pub from: String,
    pub kind: String,
    #[serde(flatten)]
    pub artifact: Artifact,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Yank {
    pub version: Version,
    pub reason: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub offer: Option<Version>,
}

pub struct Format;

impl Format {
    pub const INSTALLER: &'static str = "installer";
    pub const ZIP: &'static str = "zip";
    pub const DMG: &'static str = "dmg";
    pub const APP: &'static str = "app.tar.zst";
    pub const APPIMAGE: &'static str = "appimage";
    pub const TAR_ZST: &'static str = "tar.zst";
    pub const TAR_GZ: &'static str = "tar.gz";
    pub const DEB: &'static str = "deb";
    pub const RPM: &'static str = "rpm";
    pub const FLATPAK: &'static str = "flatpak";
    pub const CLI: &'static str = "cli";
    pub const PLAYER_TEMPLATE: &'static str = "player-template";
    pub const SERVER_TEMPLATE: &'static str = "server-template";
}

#[derive(Debug, PartialEq, Eq)]
pub enum VerifyError {
    Signature(String),
    Unreadable(String),
    Schema(u32),
    Channel { expected: Channel, found: Channel },
    Expired { expires: String },
    Replayed { issued: String },
}

impl std::fmt::Display for VerifyError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            VerifyError::Signature(error) => {
                write!(f, "the manifest's signature is not valid: {error}")
            }
            VerifyError::Unreadable(error) => write!(f, "the manifest cannot be read: {error}"),
            VerifyError::Schema(schema) => write!(
                f,
                "the manifest is schema {schema}, which this build does not read"
            ),
            VerifyError::Channel { expected, found } => {
                write!(f, "the manifest is for the {found} channel, not {expected}")
            }
            VerifyError::Expired { expires } => write!(f, "the manifest expired at {expires}"),
            VerifyError::Replayed { issued } => {
                write!(
                    f,
                    "the manifest (issued {issued}) is older than one already seen"
                )
            }
        }
    }
}

impl std::error::Error for VerifyError {}

pub fn verify(
    bytes: &[u8],
    signature: &str,
    key: &str,
    channel: Channel,
    now: i64,
    last_issued: Option<i64>,
) -> Result<Manifest, VerifyError> {
    verify_signature(bytes, signature, key)?;
    let manifest: Manifest = parse(bytes)?;
    if manifest.channel != channel {
        return Err(VerifyError::Channel {
            expected: channel,
            found: manifest.channel,
        });
    }
    let expires = crate::time::parse(&manifest.expires)
        .ok_or_else(|| VerifyError::Unreadable(format!("expires {:?}", manifest.expires)))?;
    if expires <= now {
        return Err(VerifyError::Expired {
            expires: manifest.expires,
        });
    }
    let issued = manifest.issued_at()?;
    if last_issued.is_some_and(|last| issued < last) {
        return Err(VerifyError::Replayed {
            issued: manifest.issued,
        });
    }
    Ok(manifest)
}

pub fn verify_signature(bytes: &[u8], signature: &str, key: &str) -> Result<(), VerifyError> {
    let key = minisign_verify::PublicKey::from_base64(key.trim())
        .map_err(|error| VerifyError::Signature(format!("bad public key: {error}")))?;
    let signature = minisign_verify::Signature::decode(signature)
        .map_err(|error| VerifyError::Signature(error.to_string()))?;
    key.verify(bytes, &signature, false)
        .map_err(|error| VerifyError::Signature(error.to_string()))
}

pub fn parse(bytes: &[u8]) -> Result<Manifest, VerifyError> {
    #[derive(Deserialize)]
    struct Head {
        schema: u32,
    }
    let head: Head = serde_json::from_slice(bytes)
        .map_err(|error| VerifyError::Unreadable(error.to_string()))?;
    if head.schema != SCHEMA {
        return Err(VerifyError::Schema(head.schema));
    }
    serde_json::from_slice(bytes).map_err(|error| VerifyError::Unreadable(error.to_string()))
}

impl Manifest {
    pub fn empty(channel: Channel, now: i64) -> Self {
        Self {
            schema: SCHEMA,
            channel,
            issued: crate::time::format(now),
            expires: crate::time::format(now + LIFETIME_DAYS * 86400),
            latest: None,
            yanked: Vec::new(),
            previous: Vec::new(),
        }
    }

    pub fn issued_at(&self) -> Result<i64, VerifyError> {
        crate::time::parse(&self.issued)
            .ok_or_else(|| VerifyError::Unreadable(format!("issued {:?}", self.issued)))
    }

    pub fn releases(&self) -> impl Iterator<Item = &Release> {
        self.latest.iter().chain(self.previous.iter())
    }

    pub fn release(&self, version: &Version) -> Option<&Release> {
        self.releases().find(|release| &release.version == version)
    }

    pub fn yank(&self, version: &Version) -> Option<&Yank> {
        self.yanked.iter().find(|yank| &yank.version == version)
    }

    pub fn to_json(&self) -> String {
        let mut json = serde_json::to_string_pretty(self).expect("a manifest serializes");
        json.push('\n');
        json
    }
}

impl Target {
    pub fn delta(&self, from: &Version, kind: &str) -> Option<&Delta> {
        let from = from.to_string();
        self.deltas
            .iter()
            .find(|delta| delta.from == from && delta.kind == kind)
    }
}

impl Release {
    pub fn target(&self, target: &str) -> Option<&Target> {
        self.targets.get(target)
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    pub(crate) fn sample() -> Manifest {
        let at = crate::time::parse("2026-12-06T03:12:00Z").unwrap();
        let mut manifest = Manifest::empty(Channel::Stable, at);
        let artifact = |name: &str| Artifact {
            url: format!("https://example.invalid/{name}"),
            size: 10,
            sha256: "00".repeat(32),
        };
        let target = Target {
            full: BTreeMap::from([
                (Format::TAR_ZST.to_owned(), artifact("a.tar.zst")),
                (Format::APPIMAGE.to_owned(), artifact("a.AppImage")),
            ]),
            files: Some(artifact("files.json")),
            deltas: vec![Delta {
                from: "26.1.2".to_owned(),
                kind: "app".to_owned(),
                artifact: artifact("delta"),
            }],
        };
        manifest.latest = Some(Release {
            version: Version::parse("26.1.3").unwrap(),
            commit: Some("a1b2c3d4e5f6".to_owned()),
            released: "2026-12-06".to_owned(),
            notes_url: None,
            notes: "Fixes.".to_owned(),
            rollout: Some(Rollout {
                percent: 25,
                since: manifest.issued.clone(),
            }),
            minimum_direct: Some(Version::parse("26.1.0").unwrap()),
            targets: BTreeMap::from([("linux-x86_64".to_owned(), target.clone())]),
        });
        manifest.previous = vec![Release {
            version: Version::parse("26.1.1").unwrap(),
            commit: None,
            released: "2026-11-20".to_owned(),
            notes_url: None,
            notes: String::new(),
            rollout: None,
            minimum_direct: None,
            targets: BTreeMap::from([("linux-x86_64".to_owned(), target)]),
        }];
        manifest.yanked = vec![Yank {
            version: Version::parse("26.1.2").unwrap(),
            reason: "corrupts terrain on save".to_owned(),
            offer: Some(Version::parse("26.1.3").unwrap()),
        }];
        manifest
    }

    #[test]
    fn manifest_round_trip() {
        let manifest = sample();
        let json = manifest.to_json();
        assert!(json.contains("\"minimumDirect\": \"26.1.0\""));
        assert_eq!(parse(json.as_bytes()).unwrap(), manifest);
        let other = json.replace("\"schema\": 1", "\"schema\": 2");
        assert_eq!(parse(other.as_bytes()), Err(VerifyError::Schema(2)));
    }
}
