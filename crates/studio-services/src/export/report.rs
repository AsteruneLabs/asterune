use std::path::{Path, PathBuf};

use asterune_game_core::game::BUNDLE_VERSION;
use asterune_player_meta::player::PlayerManifest;
use serde::{Deserialize, Serialize};

use super::preflight::Finding;
use super::profiles::{Cooking, ExportProfile, PackageFormat, Product};
use super::{ExportTarget, PlayerProfile, Template, sha256_hex};
use crate::i18n::tr;
use crate::project::ApplicationSettings;

pub const FORMAT_VERSION: u16 = 1;

pub const BUILD_INFO: &str = "BuildInfo";

pub fn report_path(
    directory: &Path,
    name: &str,
    target: ExportTarget,
    product: super::Product,
) -> PathBuf {
    let suffix = match product {
        super::Product::Client => "",
        super::Product::DedicatedServer => "-server",
    };
    directory
        .join(BUILD_INFO)
        .join(format!("{name}-{}{suffix}.build.json", target.key()))
}

pub fn product_of_report(path: &Path) -> Option<PathBuf> {
    let name = path.file_name()?.to_str()?.strip_suffix(".build.json")?;
    let folder = path.parent()?;
    let base = if folder
        .file_name()
        .is_some_and(|folder| folder == BUILD_INFO)
    {
        folder.parent()?
    } else {
        folder
    };
    Some(base.join(name))
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct VolumeStamp {
    pub file: String,
    pub embedded: bool,
    pub volumes: usize,
    pub entries: usize,
    pub raw_bytes: u64,
    pub stored_bytes: u64,
    pub sealed: bool,
    #[serde(default, skip_serializing_if = "is_zero")]
    pub deduplicated: usize,
    #[serde(default, skip_serializing_if = "std::collections::BTreeMap::is_empty")]
    pub breakdown: std::collections::BTreeMap<String, u64>,
}

fn is_zero(value: &usize) -> bool {
    *value == 0
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct EngineStamp {
    pub version: String,
    pub commit: String,
    pub abi: u32,
}

impl EngineStamp {
    pub fn here() -> Self {
        Self {
            version: asterune_version::VERSION.to_owned(),
            commit: asterune_version::COMMIT.to_owned(),
            abi: asterune_player_meta::ENGINE_ABI,
        }
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ProjectStamp {
    pub id: String,
    pub name: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub start_place: Option<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub places: Vec<String>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ProfileStamp {
    pub id: String,
    pub label: String,
    pub product: Product,
    pub player: PlayerProfile,
    pub builtin: bool,
    #[serde(default)]
    pub configuration: super::Configuration,
    #[serde(default)]
    pub layout: super::Layout,
    #[serde(default)]
    pub network: super::Network,
}

impl ProfileStamp {
    pub fn of(profile: &ExportProfile) -> Self {
        Self {
            id: profile.id.clone(),
            label: profile.label.clone(),
            product: profile.product,
            player: profile.player,
            builtin: profile.builtin,
            configuration: profile.configuration,
            layout: profile.layout,
            network: profile.network,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct FormatStamp {
    pub player_manifest: u16,
    pub game_bundle: u32,
    pub template_schema: u16,
    pub report: u16,
}

impl FormatStamp {
    pub fn here() -> Self {
        Self {
            player_manifest: PlayerManifest::FORMAT_VERSION,
            game_bundle: BUNDLE_VERSION,
            template_schema: super::TemplateDescriptor::SCHEMA_VERSION,
            report: FORMAT_VERSION,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TemplateStamp {
    pub path: String,
    pub source: String,
    pub engine_version: String,
    pub engine_abi: u32,
    pub profile: PlayerProfile,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub features: Vec<String>,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub sha256: String,
}

impl TemplateStamp {
    pub fn of(template: &Template) -> Self {
        Self {
            path: template.player.display().to_string(),
            source: match template.source {
                super::TemplateSource::Staged => "staged",
                super::TemplateSource::LocalBuild => "developer build",
                super::TemplateSource::NativeBuild => "the game's own build",
            }
            .to_owned(),
            engine_version: template.descriptor.engine_version.clone(),
            engine_abi: template.descriptor.engine_abi,
            profile: template.descriptor.profile,
            features: template.descriptor.features.clone(),
            sha256: template.descriptor.sha256.clone(),
        }
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AssetStamp {
    pub cooking: Cooking,
    #[serde(default)]
    pub partition: super::content::Partition,
    pub included: usize,
    pub sha256: String,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub excluded: Vec<String>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ContentStamp {
    pub game_file: String,
    pub game_bytes: u64,
    pub game_sha256: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub assets: Option<AssetStamp>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub icon: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub volume: Option<VolumeStamp>,
    #[serde(default)]
    pub protection: super::protect::ProtectionStamp,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cooking: Option<super::cook::CookStamp>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SigningStamp {
    pub step: String,
    pub command: String,
    pub arguments: Vec<String>,
    pub status: SigningStatus,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub exit_code: Option<i32>,
    pub seconds: f64,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub output: String,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum SigningStatus {
    Signed,
    Failed,
    NotRequested,
    Skipped,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PackageStamp {
    pub format: PackageFormat,
    pub path: String,
    pub bytes: u64,
    pub sha256: String,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct OutputFile {
    pub path: String,
    pub bytes: u64,
    pub sha256: String,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct BuildReport {
    pub format_version: u16,
    pub build_id: String,
    pub built_at: String,
    pub target: String,
    pub engine: EngineStamp,
    pub project: ProjectStamp,
    pub profile: ProfileStamp,
    pub application: ApplicationStamp,
    pub formats: FormatStamp,
    pub template: TemplateStamp,
    pub content: ContentStamp,
    pub signing: Vec<SigningStamp>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub packages: Vec<PackageStamp>,
    pub outputs: Vec<OutputFile>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub warnings: Vec<Finding>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ApplicationStamp {
    pub id: String,
    pub display_name: String,
    pub version: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub vendor: Option<String>,
    pub local_profile: bool,
    pub local_storage: bool,
}

impl ApplicationStamp {
    pub fn of(settings: &ApplicationSettings, display_name: &str) -> Self {
        Self {
            id: settings.id.clone().unwrap_or_default(),
            display_name: settings
                .display_name
                .clone()
                .unwrap_or_else(|| display_name.to_owned()),
            version: settings
                .version
                .clone()
                .unwrap_or_else(|| "1.0.0".to_owned()),
            vendor: settings.vendor.clone(),
            local_profile: settings.local_profile,
            local_storage: settings.local_storage,
        }
    }
}

impl BuildReport {
    pub fn to_json(&self) -> String {
        serde_json::to_string_pretty(self).expect("the report is plain JSON")
    }

    pub fn read(path: &Path) -> anyhow::Result<Self> {
        let bytes = asterune_platform::fs::read(path).map_err(|error| {
            anyhow::anyhow!(
                "{}",
                tr!(
                    "export.errors.failed_read_path_error",
                    path = path.display().to_string(),
                    error = error.to_string()
                )
            )
        })?;
        serde_json::from_slice(&bytes).map_err(|error| {
            anyhow::anyhow!(
                "{}",
                tr!(
                    "export.errors.path_not_build_report_error",
                    path = path.display().to_string(),
                    error = error.to_string()
                )
            )
        })
    }

    pub fn verify(&self, product: &Path) -> Vec<String> {
        let mut wrong = Vec::new();
        for file in &self.outputs {
            let path = file
                .path
                .split('/')
                .fold(product.to_path_buf(), |at, part| at.join(part));
            match asterune_platform::fs::read(&path) {
                Err(error) => wrong.push(format!("{}: {error}", file.path)),
                Ok(bytes) => {
                    if bytes.len() as u64 != file.bytes {
                        wrong.push(format!(
                            "{}: {} bytes (report expects {})",
                            file.path,
                            bytes.len(),
                            file.bytes
                        ));
                    } else if sha256_hex(&bytes) != file.sha256 {
                        wrong.push(format!("{}: contents differ from the report", file.path));
                    }
                }
            }
        }
        wrong
    }
}

pub struct BuildInputs<'a> {
    pub project_id: &'a str,
    pub target: ExportTarget,
    pub profile: &'a ExportProfile,
    pub engine: &'a EngineStamp,
    pub template_sha256: &'a str,
    pub game_sha256: &'a str,
    pub assets_sha256: &'a str,
    pub icon_sha256: &'a str,
    pub application: &'a ApplicationStamp,
    pub start_place: Option<&'a str>,
}

pub fn build_id(inputs: &BuildInputs<'_>) -> String {
    use sha2::{Digest, Sha256};
    let mut hasher = Sha256::new();
    let mut field = |value: &str| {
        hasher.update((value.len() as u64).to_le_bytes());
        hasher.update(value.as_bytes());
    };
    field("asterune-build-1");
    field(inputs.project_id);
    field(inputs.target.key());
    field(&inputs.profile.id);
    field(inputs.profile.player.key());
    field(inputs.profile.product.key());
    field(inputs.profile.cooking.key());
    field(inputs.profile.configuration.key());
    field(inputs.profile.layout.key());
    field(inputs.profile.network.key());
    field(if inputs.profile.sealed() {
        "sealed"
    } else {
        "open"
    });
    field(&inputs.engine.version);
    field(&inputs.engine.commit);
    field(&inputs.engine.abi.to_string());
    field(inputs.template_sha256);
    field(inputs.game_sha256);
    field(inputs.assets_sha256);
    field(inputs.icon_sha256);
    field(&inputs.application.id);
    field(&inputs.application.version);
    field(&inputs.application.display_name);
    field(inputs.start_place.unwrap_or(""));
    let digest = hasher.finalize();
    digest
        .iter()
        .take(8)
        .map(|byte| format!("{byte:02x}"))
        .collect()
}

pub fn output_files(product: &Path) -> anyhow::Result<Vec<OutputFile>> {
    use asterune_fs::tree::{Kind, Walk};
    let mut files = Vec::new();
    for entry in Walk::new(product) {
        let entry = entry.map_err(|error| {
            anyhow::anyhow!(
                "{}",
                tr!(
                    "export.errors.failed_read_error",
                    at = error.path().display().to_string(),
                    error = error.to_string()
                )
            )
        })?;
        let path = entry.path();
        if entry.kind() == Kind::Symlink {
            anyhow::bail!(
                "{}",
                tr!(
                    "export.errors.cannot_export_symlink_path",
                    path = path.display().to_string()
                )
            );
        }
        if entry.kind() == Kind::File {
            let bytes = asterune_platform::fs::read(path).map_err(|error| {
                anyhow::anyhow!(
                    "{}",
                    tr!(
                        "export.errors.failed_read_path_error",
                        path = path.display().to_string(),
                        error = error.to_string()
                    )
                )
            })?;
            files.push(OutputFile {
                path: relative_slashed(product, path),
                bytes: bytes.len() as u64,
                sha256: sha256_hex(&bytes),
            });
        }
    }
    files.sort_by(|left, right| left.path.cmp(&right.path));
    Ok(files)
}

pub fn relative_slashed(root: &Path, path: &Path) -> String {
    path.strip_prefix(root)
        .unwrap_or(path)
        .components()
        .map(|part| part.as_os_str().to_string_lossy().into_owned())
        .collect::<Vec<_>>()
        .join("/")
}

pub fn timestamp() -> String {
    let seconds = asterune_platform::time::SystemTime::now()
        .duration_since(asterune_platform::time::UNIX_EPOCH)
        .map(|elapsed| elapsed.as_secs())
        .unwrap_or_default();
    let stamp = asterune_player_meta::utc_stamp(seconds);
    format!(
        "{}-{}-{}T{}:{}:{}Z",
        &stamp[0..4],
        &stamp[5..7],
        &stamp[8..10],
        &stamp[11..13],
        &stamp[13..15],
        &stamp[15..17]
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    fn stamps() -> (EngineStamp, ApplicationStamp) {
        (
            EngineStamp {
                version: "26.1.0-beta.1".into(),
                commit: "abc123".into(),
                abi: 1,
            },
            ApplicationStamp {
                id: "com.example.tower".into(),
                display_name: "Tower".into(),
                version: "1.0.0".into(),
                ..ApplicationStamp::default()
            },
        )
    }

    #[test]
    fn build_id_is_input_hash() {
        let profiles = super::super::profiles::builtin();
        let profile = profiles
            .iter()
            .find(|profile| profile.id == "linux-release")
            .unwrap();
        let (engine, application) = stamps();
        let inputs = BuildInputs {
            project_id: "project-1",
            target: ExportTarget::LinuxX86_64,
            profile,
            engine: &engine,
            template_sha256: "tttt",
            game_sha256: "gggg",
            assets_sha256: "aaaa",
            icon_sha256: "iiii",
            application: &application,
            start_place: Some("lobby"),
        };
        let first = build_id(&inputs);
        assert_eq!(first.len(), 16, "{first}");
        assert_eq!(
            first,
            build_id(&inputs),
            "two runs of one build are two builds"
        );

        let other_target = BuildInputs {
            target: ExportTarget::WindowsX86_64,
            ..copy(&inputs, profile, &engine, &application)
        };
        assert_ne!(first, build_id(&other_target));
        let other_game = BuildInputs {
            game_sha256: "gggh",
            ..copy(&inputs, profile, &engine, &application)
        };
        assert_ne!(first, build_id(&other_game));
        let other_icon = BuildInputs {
            icon_sha256: "iiij",
            ..copy(&inputs, profile, &engine, &application)
        };
        assert_ne!(
            first,
            build_id(&other_icon),
            "a game with a different picture on it is the same build"
        );
        let other_commit = EngineStamp {
            commit: "def456".into(),
            ..engine.clone()
        };
        assert_ne!(
            first,
            build_id(&BuildInputs {
                engine: &other_commit,
                ..copy(&inputs, profile, &engine, &application)
            })
        );

        let left = ApplicationStamp {
            id: "ab".into(),
            version: "c".into(),
            ..application.clone()
        };
        let right = ApplicationStamp {
            id: "a".into(),
            version: "bc".into(),
            ..application.clone()
        };
        assert_ne!(
            build_id(&BuildInputs {
                application: &left,
                ..copy(&inputs, profile, &engine, &application)
            }),
            build_id(&BuildInputs {
                application: &right,
                ..copy(&inputs, profile, &engine, &application)
            })
        );
    }

    fn copy<'a>(
        from: &BuildInputs<'a>,
        profile: &'a ExportProfile,
        engine: &'a EngineStamp,
        application: &'a ApplicationStamp,
    ) -> BuildInputs<'a> {
        BuildInputs {
            project_id: from.project_id,
            target: from.target,
            profile,
            engine,
            template_sha256: from.template_sha256,
            game_sha256: from.game_sha256,
            assets_sha256: from.assets_sha256,
            icon_sha256: from.icon_sha256,
            application,
            start_place: from.start_place,
        }
    }

    #[test]
    fn output_listing_sorted_and_relative() {
        let root = asterune_testkit::scratch_path("report");
        let _ = asterune_platform::fs::remove_dir_all(&root);
        asterune_platform::fs::create_dir_all(root.join("assets").join("images")).unwrap();
        asterune_platform::fs::write(root.join("zebra.txt"), b"z").unwrap();
        asterune_platform::fs::write(root.join("apple.txt"), b"a").unwrap();
        asterune_platform::fs::write(root.join("assets").join("images").join("logo.png"), b"p")
            .unwrap();
        let files = output_files(&root).unwrap();
        assert_eq!(
            files
                .iter()
                .map(|file| file.path.as_str())
                .collect::<Vec<_>>(),
            vec!["apple.txt", "assets/images/logo.png", "zebra.txt"]
        );
        assert_eq!(files[0].bytes, 1);
        assert_eq!(files[0].sha256, sha256_hex(b"a"));

        let report = BuildReport {
            format_version: FORMAT_VERSION,
            build_id: "x".into(),
            built_at: timestamp(),
            target: ExportTarget::LinuxX86_64.key().to_owned(),
            engine: EngineStamp::here(),
            project: ProjectStamp::default(),
            profile: ProfileStamp::of(&super::super::profiles::builtin()[0]),
            application: ApplicationStamp::default(),
            formats: FormatStamp::here(),
            template: TemplateStamp {
                path: String::new(),
                source: "packaged".into(),
                engine_version: "26.1.0-beta.1".into(),
                engine_abi: 1,
                profile: PlayerProfile::Release,
                features: Vec::new(),
                sha256: String::new(),
            },
            content: ContentStamp::default(),
            signing: Vec::new(),
            packages: Vec::new(),
            outputs: files,
            warnings: Vec::new(),
        };
        assert!(report.verify(&root).is_empty());
        asterune_platform::fs::write(root.join("apple.txt"), b"b").unwrap();
        assert_eq!(report.verify(&root).len(), 1);
        asterune_platform::fs::remove_file(root.join("zebra.txt")).unwrap();
        assert_eq!(report.verify(&root).len(), 2);

        let json = report.to_json();
        let path = root.join("r.json");
        asterune_platform::fs::write(&path, &json).unwrap();
        assert_eq!(BuildReport::read(&path).unwrap().build_id, "x");
        assert!(json.contains("\"formatVersion\""), "{json}");
        asterune_platform::fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    fn timestamp_is_utc() {
        let now = timestamp();
        assert_eq!(now.len(), 20, "{now}");
        assert!(now.ends_with('Z'), "{now}");
        assert!(now.starts_with("20"), "{now}");
    }
}
