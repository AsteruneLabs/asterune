use std::path::{Path, PathBuf};

use asterune_core_types::console_access::ConsoleAccess;
use asterune_core_types::natives::{NativeLibrary, is_inside};
use serde::{Deserialize, Serialize};

pub const MANIFEST_FILE: &str = "asterune.player.json";
pub const GAME_FILE: &str = "game.astg";
pub const PLACE_FILE: &str = "place.astx";
pub const ASSETS_DIRECTORY: &str = "assets";

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ApplicationBlock {
    pub id: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub display_name: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub version: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub vendor: Option<String>,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum VrSupport {
    #[default]
    Off,
    Supported,
    Required,
}

impl VrSupport {
    pub fn is_off(&self) -> bool {
        *self == Self::Off
    }

    pub fn key(self) -> &'static str {
        match self {
            Self::Off => "off",
            Self::Supported => "supported",
            Self::Required => "required",
        }
    }

    pub fn parse(key: &str) -> Option<Self> {
        match key {
            "off" => Some(Self::Off),
            "supported" => Some(Self::Supported),
            "required" => Some(Self::Required),
            _ => None,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PlayerManifest {
    pub format_version: u16,
    pub name: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub app: Option<ApplicationBlock>,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub local_profile: bool,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub local_storage: bool,
    pub game: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub assets: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub icon: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub build_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub start_place: Option<String>,
    #[serde(default)]
    pub engine_version: String,
    #[serde(default, skip_serializing_if = "VrSupport::is_off")]
    pub vr: VrSupport,
    #[serde(default, skip_serializing_if = "ConsoleAccess::is_default")]
    pub console: ConsoleAccess,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub log: Option<String>,
    #[serde(default, skip_serializing_if = "std::collections::BTreeMap::is_empty")]
    pub shaders: std::collections::BTreeMap<String, String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub code_id: Option<String>,
    #[serde(
        default,
        skip_serializing_if = "asterune_core_types::capabilities::Capabilities::is_default"
    )]
    pub capabilities: asterune_core_types::capabilities::Capabilities,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub shipped_scripts: Option<Vec<String>>,
    #[serde(default = "remembers_window", skip_serializing_if = "Clone::clone")]
    pub remember_window: bool,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub natives: Vec<NativeLibrary>,
}

pub fn resources_directory(executable: &Path) -> PathBuf {
    let directory = executable.parent().unwrap_or(Path::new("."));
    if directory.file_name().is_some_and(|name| name == "MacOS")
        && let Some(contents) = directory.parent()
    {
        return contents.join("Resources");
    }
    directory.to_path_buf()
}

fn remembers_window() -> bool {
    true
}

pub const VERBOSE_LOG: &str = "asterune=debug";

impl PlayerManifest {
    pub const FORMAT_VERSION: u16 = 2;
    pub const FORMAT_VERSIONS_READ: &[u16] = &[2, 1];

    pub fn new(name: impl Into<String>, game: impl Into<String>) -> Self {
        Self {
            format_version: Self::FORMAT_VERSION,
            name: name.into(),
            app: None,
            local_profile: false,
            local_storage: false,
            game: game.into(),
            assets: None,
            icon: None,
            build_id: None,
            start_place: None,
            engine_version: asterune_version::VERSION.to_owned(),
            vr: VrSupport::Off,
            console: Default::default(),
            log: None,
            shaders: Default::default(),
            code_id: None,
            capabilities: Default::default(),
            shipped_scripts: None,
            remember_window: true,
            natives: Vec::new(),
        }
    }

    pub fn application(&self) -> crate::ApplicationMetadata {
        self.application_from(Path::new("."))
    }

    pub fn application_from(&self, base: &Path) -> crate::ApplicationMetadata {
        let block = self.app.as_ref();
        crate::ApplicationMetadata {
            icon: self
                .icon
                .as_ref()
                .map(|icon| crate::AppIcon::File(base.join(icon))),
            build_id: self.build_id.clone(),
            application_id: block
                .map(|app| app.id.clone())
                .filter(|id| !id.trim().is_empty())
                .unwrap_or_else(|| derived_application_id(&self.name)),
            display_name: block
                .and_then(|app| app.display_name.clone())
                .filter(|name| !name.trim().is_empty())
                .unwrap_or_else(|| self.name.clone()),
            version: block
                .and_then(|app| app.version.clone())
                .filter(|version| !version.trim().is_empty())
                .unwrap_or_else(|| "1.0.0".to_owned()),
            vendor: block
                .and_then(|app| app.vendor.clone())
                .filter(|vendor| !vendor.trim().is_empty()),
        }
    }

    pub fn read(path: &Path) -> anyhow::Result<Self> {
        let bytes = std::fs::read(path)
            .map_err(|error| anyhow::anyhow!("failed to read {}: {error}", path.display()))?;
        Self::parse(&bytes, path)
    }

    pub fn parse(bytes: &[u8], path: &Path) -> anyhow::Result<Self> {
        let manifest: Self = serde_json::from_slice(bytes).map_err(|error| {
            anyhow::anyhow!("{} is not a player manifest: {error}", path.display())
        })?;
        if !Self::FORMAT_VERSIONS_READ.contains(&manifest.format_version) {
            anyhow::bail!(
                "{} is a player manifest of format {}, and this player reads {:?}",
                path.display(),
                manifest.format_version,
                Self::FORMAT_VERSIONS_READ
            );
        }
        for (what, value) in [
            ("game", Some(manifest.game.as_str())),
            ("assets", manifest.assets.as_deref()),
            ("icon", manifest.icon.as_deref()),
        ] {
            if let Some(value) = value
                && !is_inside(value)
            {
                anyhow::bail!(
                    "{}: \"{what}\" must be a path inside the export, not {value:?}",
                    path.display()
                );
            }
        }
        if let Some(native) = manifest
            .natives
            .iter()
            .find(|native| !is_inside(&native.file))
        {
            anyhow::bail!(
                "{}: native module {:?} must be a file inside the export, not {:?}",
                path.display(),
                native.name,
                native.file
            );
        }
        Ok(manifest)
    }

    pub fn to_json(&self) -> String {
        serde_json::to_string_pretty(self).expect("the manifest is plain JSON")
    }
}

pub fn derived_application_id(name: &str) -> String {
    let mut slug = String::new();
    let mut last_dash = true;
    for character in name.chars() {
        if character.is_ascii_alphanumeric() {
            slug.push(character.to_ascii_lowercase());
            last_dash = false;
        } else if !last_dash {
            slug.push('-');
            last_dash = true;
        }
    }
    let slug = slug.trim_matches('-');
    if slug.is_empty() {
        "game.unnamed".to_owned()
    } else {
        format!("game.{slug}")
    }
}

pub fn volume_candidates(executable: &Path) -> Vec<PathBuf> {
    let mut candidates = vec![executable.to_path_buf()];
    let stem = executable
        .file_stem()
        .map(|stem| stem.to_string_lossy().into_owned())
        .unwrap_or_else(|| "game".to_owned());
    let file = format!("{stem}.{VOLUME_EXTENSION}");
    if let Some(directory) = executable.parent() {
        candidates.push(directory.join(&file));
        if directory.file_name().is_some_and(|name| name == "MacOS")
            && let Some(contents) = directory.parent()
        {
            candidates.push(contents.join("Resources").join(&file));
        }
    }
    candidates
}

pub const VOLUME_EXTENSION: &str = "astv";

pub fn manifest_candidates(executable: &Path) -> Vec<PathBuf> {
    let mut candidates = Vec::new();
    if let Some(directory) = executable.parent() {
        candidates.push(directory.join(MANIFEST_FILE));
        if directory.file_name().is_some_and(|name| name == "MacOS")
            && let Some(contents) = directory.parent()
        {
            candidates.push(contents.join("Resources").join(MANIFEST_FILE));
        }
    }
    candidates
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn native_library_outside_export_refused() {
        let mut manifest = PlayerManifest::new("Natives", GAME_FILE);
        manifest.natives.push(NativeLibrary {
            name: "noise".into(),
            platform: "linux-x86_64".into(),
            file: "../noise.so".into(),
            sha256: "00".into(),
        });
        let error =
            PlayerManifest::parse(manifest.to_json().as_bytes(), Path::new("m.json")).unwrap_err();
        assert!(error.to_string().contains("noise"), "{error}");
        manifest.natives[0].file = "natives/noise.so".into();
        let read =
            PlayerManifest::parse(manifest.to_json().as_bytes(), Path::new("m.json")).unwrap();
        assert_eq!(read.natives, manifest.natives);
    }

    #[test]
    fn resources_directory_is_mac_bundle_resources() {
        assert_eq!(
            resources_directory(Path::new("/g/Game.app/Contents/MacOS/Game")),
            Path::new("/g/Game.app/Contents/Resources")
        );
        assert_eq!(
            resources_directory(Path::new("/g/game/Game")),
            Path::new("/g/game")
        );
    }

    #[test]
    fn player_manifest_round_trips_and_rejects_escape() {
        let mut manifest = PlayerManifest::new("Cold Storage", GAME_FILE);
        manifest.assets = Some(ASSETS_DIRECTORY.into());
        let json = manifest.to_json();
        let read: PlayerManifest = serde_json::from_str(&json).unwrap();
        assert_eq!(read, manifest);
        assert!(json.contains(&format!(
            "\"formatVersion\": {}",
            PlayerManifest::FORMAT_VERSION
        )));
        assert!(
            !json.contains("startPlace"),
            "an absent field is absent: {json}"
        );
        assert!(
            !json.contains("\"icon\""),
            "a game with no icon of its own says nothing about one"
        );

        let dir = asterune_testkit::scratch_path("player-manifest");
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join(MANIFEST_FILE);
        std::fs::write(&path, json).unwrap();
        assert_eq!(PlayerManifest::read(&path).unwrap(), manifest);
        for leaving in ["game", "assets", "icon"] {
            let mut escaping = manifest.clone();
            match leaving {
                "game" => escaping.game = "../elsewhere/game.astg".into(),
                "assets" => escaping.assets = Some("/etc".into()),
                _ => escaping.icon = Some("../../somebody/else/icon.png".into()),
            }
            std::fs::write(&path, escaping.to_json()).unwrap();
            let refusal = PlayerManifest::read(&path).unwrap_err().to_string();
            assert!(
                refusal.contains("inside the export"),
                "{leaving}: {refusal}"
            );
            assert!(refusal.contains(leaving), "{leaving}: {refusal}");
        }

        let older = r#"{"formatVersion":1,"name":"Old","game":"game.astg","assets":"assets"}"#;
        std::fs::write(&path, older).unwrap();
        let read = PlayerManifest::read(&path).unwrap();
        assert_eq!(read.format_version, 1);
        assert!(read.icon.is_none());
        assert!(read.build_id.is_none());
        std::fs::write(
            &path,
            r#"{"formatVersion":99,"name":"New","game":"game.astg"}"#,
        )
        .unwrap();
        let refusal = PlayerManifest::read(&path).unwrap_err().to_string();
        assert!(refusal.contains("format 99"), "{refusal}");
        assert!(refusal.contains("[2, 1]"), "{refusal}");
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn player_manifest_derives_identity() {
        let mut manifest = PlayerManifest::new("Tower Defense", GAME_FILE);
        let application = manifest.application();
        assert_eq!(application.application_id, "game.tower-defense");
        assert_eq!(application.display_name, "Tower Defense");
        assert_eq!(application.version, "1.0.0");
        assert!(
            !application.is_asterune_client(),
            "an exported game is not the Asterune client"
        );
        assert!(!manifest.local_profile);

        manifest.app = Some(ApplicationBlock {
            id: "com.example.tower".into(),
            display_name: Some("Tower!".into()),
            version: Some("2.0.0".into()),
            vendor: Some("Example".into()),
        });
        let application = manifest.application();
        assert_eq!(application.application_id, "com.example.tower");
        assert_eq!(application.display_name, "Tower!");
        assert_eq!(application.version, "2.0.0");
        assert_eq!(application.vendor.as_deref(), Some("Example"));

        assert_ne!(
            derived_application_id("Tower Defense"),
            derived_application_id("Cold Storage")
        );
        assert_eq!(
            derived_application_id("Cold: Storage!"),
            "game.cold-storage"
        );
        assert_eq!(derived_application_id("  "), "game.unnamed");
        assert_ne!(
            derived_application_id("Asterune"),
            "Asterune",
            "never the client's own"
        );

        let plain = PlayerManifest::new("Solo", GAME_FILE);
        assert!(!plain.to_json().contains("\"app\""), "{}", plain.to_json());
        let older: PlayerManifest =
            serde_json::from_str(r#"{"formatVersion":1,"name":"Old","game":"game.astg"}"#).unwrap();
        assert_eq!(older.application().application_id, "game.old");
        assert!(!older.local_profile);
    }

    #[test]
    fn player_icon_resolved_against_manifest() {
        let mut manifest = PlayerManifest::new("Tower", GAME_FILE);
        assert!(
            manifest
                .application_from(Path::new("/games/tower"))
                .icon
                .is_none()
        );
        manifest.icon = Some("icon.png".into());
        assert_eq!(
            manifest.application_from(Path::new("/games/tower")).icon,
            Some(crate::AppIcon::File(PathBuf::from("/games/tower/icon.png")))
        );
        manifest.build_id = Some("0123456789abcdef".into());
        assert_eq!(
            manifest
                .application_from(Path::new("/games/tower"))
                .build_id
                .as_deref(),
            Some("0123456789abcdef")
        );
    }

    #[test]
    fn manifest_candidates_include_app_bundle_resources() {
        let candidates = manifest_candidates(Path::new("/x/Game.app/Contents/MacOS/Game"));
        assert_eq!(
            candidates,
            vec![
                PathBuf::from("/x/Game.app/Contents/MacOS/asterune.player.json"),
                PathBuf::from("/x/Game.app/Contents/Resources/asterune.player.json"),
            ]
        );
        assert_eq!(
            manifest_candidates(Path::new("/x/game/Game")),
            vec![PathBuf::from("/x/game/asterune.player.json")]
        );
    }
}
