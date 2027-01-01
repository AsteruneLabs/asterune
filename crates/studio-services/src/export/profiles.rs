use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use anyhow::{Context, Result, bail};
use serde::{Deserialize, Serialize};

use super::{ExportTarget, PlayerProfile};
use crate::i18n::tr;
use crate::project::ApplicationSettings;

pub const PROFILES_FILE: &str = "asterune.export.json";

pub const FORMAT_VERSION: u16 = 1;

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Product {
    #[default]
    Client,
    DedicatedServer,
}

impl Product {
    pub const fn key(self) -> &'static str {
        match self {
            Self::Client => "client",
            Self::DedicatedServer => "dedicated-server",
        }
    }

    pub const fn label(self) -> &'static str {
        match self {
            Self::Client => "Client",
            Self::DedicatedServer => "Dedicated Server",
        }
    }
}

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Cooking {
    #[default]
    All,
    Used,
}

impl Cooking {
    pub const fn key(self) -> &'static str {
        match self {
            Self::All => "all",
            Self::Used => "used",
        }
    }

    pub fn from_key(key: &str) -> Option<Self> {
        match key.trim().to_ascii_lowercase().as_str() {
            "all" => Some(Self::All),
            "used" => Some(Self::Used),
            _ => None,
        }
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, Ord, PartialOrd, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum PackageFormat {
    Zip,
    #[serde(rename = "tar.zst")]
    TarZstd,
}

impl PackageFormat {
    pub const ALL: [PackageFormat; 2] = [PackageFormat::Zip, PackageFormat::TarZstd];

    pub const fn key(self) -> &'static str {
        match self {
            Self::Zip => "zip",
            Self::TarZstd => "tar.zst",
        }
    }

    pub const fn extension(self) -> &'static str {
        match self {
            Self::Zip => "zip",
            Self::TarZstd => "tar.zst",
        }
    }

    pub fn from_key(key: &str) -> Option<Self> {
        match key.trim().to_ascii_lowercase().as_str() {
            "zip" => Some(Self::Zip),
            "tar.zst" | "tarzst" | "tar-zst" | "tar.zstd" => Some(Self::TarZstd),
            _ => None,
        }
    }

    pub const fn usual_for(target: ExportTarget) -> Self {
        match target.os() {
            super::TargetOs::Linux => Self::TarZstd,
            super::TargetOs::Windows | super::TargetOs::MacOs | super::TargetOs::Web => Self::Zip,
        }
    }
}

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Configuration {
    Debug,
    Development,
    #[default]
    Shipping,
}

impl Configuration {
    pub const ALL: [Self; 3] = [Self::Debug, Self::Development, Self::Shipping];

    pub const fn key(self) -> &'static str {
        match self {
            Self::Debug => "debug",
            Self::Development => "development",
            Self::Shipping => "shipping",
        }
    }

    pub const fn label(self) -> &'static str {
        match self {
            Self::Debug => "Debug",
            Self::Development => "Development",
            Self::Shipping => "Shipping",
        }
    }

    pub fn from_key(key: &str) -> Option<Self> {
        match key.trim().to_ascii_lowercase().as_str() {
            "debug" => Some(Self::Debug),
            "development" | "dev" => Some(Self::Development),
            "shipping" | "ship" | "release" => Some(Self::Shipping),
            _ => None,
        }
    }

    pub const fn player(self) -> PlayerProfile {
        match self {
            Self::Debug => PlayerProfile::Debug,
            Self::Development | Self::Shipping => PlayerProfile::Release,
        }
    }

    pub const fn seals(self) -> bool {
        matches!(self, Self::Shipping)
    }

    pub const fn compiles_scripts(self) -> bool {
        !matches!(self, Self::Debug)
    }

    pub const fn keeps_names(self) -> bool {
        !matches!(self, Self::Shipping)
    }

    pub const fn compresses(self) -> bool {
        !matches!(self, Self::Debug)
    }
}

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Layout {
    #[default]
    Volume,
    Loose,
}

impl Layout {
    pub const fn key(self) -> &'static str {
        match self {
            Self::Volume => "volume",
            Self::Loose => "loose",
        }
    }

    pub fn from_key(key: &str) -> Option<Self> {
        match key.trim().to_ascii_lowercase().as_str() {
            "volume" | "astv" => Some(Self::Volume),
            "loose" | "files" => Some(Self::Loose),
            _ => None,
        }
    }
}

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Network {
    #[default]
    Standalone,
    OnlineClient,
}

impl Network {
    pub const fn key(self) -> &'static str {
        match self {
            Self::Standalone => "standalone",
            Self::OnlineClient => "online-client",
        }
    }

    pub fn from_key(key: &str) -> Option<Self> {
        match key.trim().to_ascii_lowercase().as_str() {
            "standalone" | "offline" => Some(Self::Standalone),
            "online-client" | "online" | "client" => Some(Self::OnlineClient),
            _ => None,
        }
    }
}

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum TextureCompression {
    #[default]
    Auto,
    Off,
}

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum MaterialDetail {
    #[default]
    Full,
    Baked,
}

impl MaterialDetail {
    pub const fn key(self) -> &'static str {
        match self {
            Self::Full => "full",
            Self::Baked => "baked",
        }
    }

    pub fn from_key(key: &str) -> Option<Self> {
        match key.trim().to_ascii_lowercase().as_str() {
            "full" => Some(Self::Full),
            "baked" => Some(Self::Baked),
            _ => None,
        }
    }
}

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum AudioCompression {
    #[default]
    Auto,
    Off,
}

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum ServerAssets {
    #[default]
    Simulation,
    All,
}

impl ServerAssets {
    pub const fn key(self) -> &'static str {
        match self {
            Self::Simulation => "simulation",
            Self::All => "all",
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct ExportProfile {
    pub id: String,
    pub label: String,
    pub product: Product,
    pub targets: Vec<ExportTarget>,
    pub player: PlayerProfile,
    pub output: Option<String>,
    pub package: Vec<PackageFormat>,
    pub application: ApplicationSettings,
    pub icon: Option<String>,
    pub cooking: Cooking,
    pub server_assets: ServerAssets,
    pub features: Vec<String>,
    pub signing: Option<String>,
    pub builtin: bool,
    pub configuration: Configuration,
    pub layout: Layout,
    pub encrypt: bool,
    pub embed: bool,
    pub network: Network,
    pub textures: TextureCompression,
    pub materials: MaterialDetail,
    pub audio: AudioCompression,
    pub audio_quality: f32,
}

pub const DEFAULT_AUDIO_QUALITY: f32 = 0.6;

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Overrides {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub configuration: Option<Configuration>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub layout: Option<Layout>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub encrypt: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub embed: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub network: Option<Network>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub textures: Option<TextureCompression>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub materials: Option<MaterialDetail>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub audio: Option<AudioCompression>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cooking: Option<Cooking>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub package: Option<Vec<PackageFormat>>,
}

impl Overrides {
    pub fn is_empty(&self) -> bool {
        *self == Self::default()
    }

    pub fn apply(&self, mut profile: ExportProfile) -> ExportProfile {
        if let Some(configuration) = self.configuration {
            profile = profile.configured(configuration);
        }
        if let Some(layout) = self.layout {
            profile.layout = layout;
        }
        if let Some(encrypt) = self.encrypt {
            profile.encrypt = encrypt;
        }
        if let Some(embed) = self.embed {
            profile.embed = embed;
        }
        if let Some(network) = self.network {
            profile.network = network;
        }
        if let Some(textures) = self.textures {
            profile.textures = textures;
        }
        if let Some(materials) = self.materials {
            profile.materials = materials;
        }
        if let Some(audio) = self.audio {
            profile.audio = audio;
        }
        if let Some(cooking) = self.cooking {
            profile.cooking = cooking;
        }
        if let Some(package) = &self.package {
            profile.package = package.clone();
        }
        profile
    }

    pub fn merge(&mut self, changes: &serde_json::Value) -> std::result::Result<(), String> {
        let Some(changes) = changes.as_object() else {
            return Err("Export options must be a JSON object".to_owned());
        };
        let mut current = serde_json::to_value(&*self).map_err(|error| error.to_string())?;
        let object = current
            .as_object_mut()
            .expect("overrides serialize to an object");
        for (key, value) in changes {
            if value.is_null() {
                object.remove(key);
            } else {
                object.insert(key.clone(), value.clone());
            }
        }
        *self = serde_json::from_value(current).map_err(|error| error.to_string())?;
        Ok(())
    }
}

impl Eq for ExportProfile {}

pub const AD_HOC: &str = "ad-hoc";

impl ExportProfile {
    pub fn configured(mut self, configuration: Configuration) -> Self {
        self.configuration = configuration;
        self.player = configuration.player();
        self.encrypt = configuration.seals();
        let compress = configuration.compresses();
        self.textures = if compress {
            TextureCompression::Auto
        } else {
            TextureCompression::Off
        };
        self.audio = if compress {
            AudioCompression::Auto
        } else {
            AudioCompression::Off
        };
        if configuration == Configuration::Shipping {
            self.layout = Layout::Volume;
        }
        self
    }

    pub fn sealed(&self) -> bool {
        self.encrypt && self.layout == Layout::Volume && self.product == Product::Client
    }

    pub fn locks_player(&self) -> bool {
        self.configuration == Configuration::Shipping
            && self.layout == Layout::Volume
            && self.product == Product::Client
    }

    pub fn needs_key(&self) -> bool {
        self.sealed() || self.locks_player()
    }

    pub fn embeds(&self, target: ExportTarget) -> bool {
        self.embed
            && self.layout == Layout::Volume
            && self.product == Product::Client
            && !matches!(target.os(), super::TargetOs::MacOs | super::TargetOs::Web)
    }

    pub fn cook_settings(&self) -> super::cook::CookSettings {
        let volume = self.layout == Layout::Volume && self.product == Product::Client;
        super::cook::CookSettings {
            textures: self.textures == TextureCompression::Auto,
            audio: self.audio == AudioCompression::Auto,
            audio_quality: self.audio_quality,
            materials: volume && self.configuration != Configuration::Debug,
            tidy: volume,
        }
    }

    pub fn is_ad_hoc(&self) -> bool {
        self.id == AD_HOC
    }

    pub fn output_directory(&self, project_root: &Path) -> Option<PathBuf> {
        let named = self.output.as_deref()?.trim();
        if named.is_empty() {
            return None;
        }
        let path = PathBuf::from(named);
        Some(if path.is_absolute() {
            path
        } else {
            project_root.join(path)
        })
    }
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct ProfileEntry {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub label: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub product: Option<Product>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub targets: Option<Vec<String>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub player: Option<PlayerProfile>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub output: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub package: Option<Vec<PackageFormat>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub application: Option<ApplicationSettings>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub icon: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cooking: Option<Cooking>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub server_assets: Option<ServerAssets>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub features: Option<Vec<String>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub signing: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub configuration: Option<Configuration>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub layout: Option<Layout>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub encrypt: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub embed: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub network: Option<Network>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub textures: Option<TextureCompression>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub materials: Option<MaterialDetail>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub audio: Option<AudioCompression>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub audio_quality: Option<f32>,
}

impl Eq for ProfileEntry {}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct SigningStep {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub label: Option<String>,
    pub command: String,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub arguments: Vec<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub requires: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub timeout_seconds: Option<u64>,
    #[serde(default = "yes", skip_serializing_if = "is_yes")]
    pub required: bool,
}

fn yes() -> bool {
    true
}

fn is_yes(value: &bool) -> bool {
    *value
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct SigningEntry {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub label: Option<String>,
    pub steps: Vec<SigningStep>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct ProfileFile {
    pub format_version: u16,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub profiles: BTreeMap<String, ProfileEntry>,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub signing: BTreeMap<String, SigningEntry>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ExportSettings {
    pub profiles: Vec<ExportProfile>,
    pub signing: BTreeMap<String, SigningEntry>,
    pub warnings: Vec<String>,
    pub written: bool,
}

impl ExportSettings {
    pub fn get(&self, id: &str) -> Option<&ExportProfile> {
        self.profiles.iter().find(|profile| profile.id == id)
    }

    pub fn default_profile(&self) -> Option<&ExportProfile> {
        self.get(DESKTOP_RELEASE).or_else(|| self.profiles.first())
    }
}

pub const DESKTOP_RELEASE: &str = "desktop-release";

pub const WEB_RELEASE: &str = "web-release";

pub fn builtin() -> Vec<ExportProfile> {
    let release = |id: &str,
                   label: &str,
                   targets: Vec<ExportTarget>,
                   package: Vec<PackageFormat>| ExportProfile {
        id: id.to_owned(),
        label: label.to_owned(),
        targets,
        package,
        builtin: true,
        ..blank(id)
    };
    vec![
        ExportProfile {
            label: "Debug".to_owned(),
            ..release("debug", "Debug", Vec::new(), Vec::new())
        }
        .configured(Configuration::Debug),
        ExportProfile {
            label: "Development".to_owned(),
            ..release("development", "Development", Vec::new(), Vec::new())
        }
        .configured(Configuration::Development),
        release(
            DESKTOP_RELEASE,
            "Desktop Release",
            ExportTarget::DESKTOP.to_vec(),
            Vec::new(),
        ),
        release(
            "windows-release",
            "Windows Release",
            vec![ExportTarget::WindowsX86_64],
            vec![PackageFormat::Zip],
        ),
        release(
            "linux-release",
            "Linux Release",
            vec![ExportTarget::LinuxX86_64],
            vec![PackageFormat::TarZstd],
        ),
        release(
            "macos-apple-silicon-release",
            "macOS Apple Silicon Release",
            vec![ExportTarget::MacOsAarch64],
            vec![PackageFormat::Zip],
        ),
        release(
            "macos-intel-release",
            "macOS Intel Release",
            vec![ExportTarget::MacOsX86_64],
            vec![PackageFormat::Zip],
        ),
        release(
            WEB_RELEASE,
            "Web Release",
            vec![ExportTarget::Web],
            vec![PackageFormat::Zip],
        ),
        ExportProfile {
            product: Product::DedicatedServer,
            ..release(
                "dedicated-server-linux",
                "Dedicated Server Linux",
                vec![ExportTarget::LinuxX86_64],
                vec![PackageFormat::TarZstd],
            )
        },
        ExportProfile {
            product: Product::DedicatedServer,
            ..release(
                "dedicated-server-windows",
                "Dedicated Server Windows",
                vec![ExportTarget::WindowsX86_64],
                vec![PackageFormat::Zip],
            )
        },
    ]
}

pub fn read(root: &Path) -> Result<ExportSettings> {
    let path = root.join(PROFILES_FILE);
    let Ok(bytes) = asterune_platform::fs::read(&path) else {
        return Ok(ExportSettings {
            profiles: builtin(),
            ..ExportSettings::default()
        });
    };
    let file: ProfileFile = serde_json::from_slice(&bytes).with_context(|| {
        tr!(
            "export.errors.path_not_export_profile_file",
            path = path.display().to_string()
        )
    })?;
    if file.format_version != FORMAT_VERSION {
        bail!(
            "{}",
            tr!(
                "export.messages.format_version_mismatch_path_file_format_version",
                path = path.display().to_string(),
                format_version = file.format_version,
                FORMAT_VERSION = FORMAT_VERSION
            )
        );
    }
    Ok(merge(file, &path))
}

pub fn merge(file: ProfileFile, whence: &Path) -> ExportSettings {
    let mut warnings = Vec::new();
    let mut profiles = builtin();
    for (id, entry) in file.profiles {
        let resolved = apply(
            &id,
            entry,
            profiles.iter().find(|profile| profile.id == id),
            whence,
            &mut warnings,
        );
        match profiles.iter_mut().find(|profile| profile.id == id) {
            Some(existing) => *existing = resolved,
            None => profiles.push(resolved),
        }
    }
    ExportSettings {
        profiles,
        signing: file.signing,
        warnings,
        written: true,
    }
}

fn apply(
    id: &str,
    entry: ProfileEntry,
    over: Option<&ExportProfile>,
    whence: &Path,
    warnings: &mut Vec<String>,
) -> ExportProfile {
    let mut base = over.cloned().unwrap_or_else(|| blank(id));
    let configuration = match (entry.configuration, entry.player) {
        (Some(configuration), _) => Some(configuration),
        (None, Some(PlayerProfile::Debug)) => Some(Configuration::Debug),
        (None, Some(PlayerProfile::Release)) if base.configuration == Configuration::Debug => {
            Some(Configuration::Development)
        }
        (None, _) => None,
    };
    if let Some(configuration) = configuration {
        base = base.configured(configuration);
    }
    let targets = match entry.targets {
        Some(keys) => {
            let mut chosen = Vec::new();
            for key in keys {
                match ExportTarget::from_key(&key) {
                    Some(target) => chosen.push(target),
                    None => warnings.push(tr!(
                        "export.messages.unsupported_target_value_profile_id_whence",
                        whence = whence
                            .file_name()
                            .map(|name| name.to_string_lossy().into_owned())
                            .unwrap_or_else(|| whence.display().to_string()),
                        id = format!("{:?}", id),
                        value = ExportTarget::unknown_key(&key)
                    )),
                }
            }
            chosen.sort();
            chosen.dedup();
            chosen
        }
        None => base.targets,
    };
    ExportProfile {
        id: id.to_owned(),
        label: entry
            .label
            .map(|label| label.trim().to_owned())
            .filter(|label| !label.is_empty())
            .unwrap_or(base.label),
        product: entry.product.unwrap_or(base.product),
        targets,
        player: base.configuration.player(),
        output: entry.output.or(base.output),
        package: entry.package.unwrap_or(base.package),
        application: entry.application.unwrap_or(base.application),
        icon: entry.icon.or(base.icon),
        cooking: entry.cooking.unwrap_or(base.cooking),
        server_assets: entry.server_assets.unwrap_or(base.server_assets),
        features: entry.features.unwrap_or(base.features),
        signing: entry.signing.or(base.signing),
        builtin: false,
        configuration: base.configuration,
        layout: entry.layout.unwrap_or(base.layout),
        encrypt: entry.encrypt.unwrap_or(base.encrypt),
        embed: entry.embed.unwrap_or(base.embed),
        network: entry.network.unwrap_or(base.network),
        textures: entry.textures.unwrap_or(base.textures),
        materials: entry.materials.unwrap_or(base.materials),
        audio: entry.audio.unwrap_or(base.audio),
        audio_quality: entry
            .audio_quality
            .filter(|quality| quality.is_finite())
            .map(|quality| quality.clamp(-0.1, 1.0))
            .unwrap_or(base.audio_quality),
    }
}

pub fn blank(id: &str) -> ExportProfile {
    ExportProfile {
        id: id.to_owned(),
        label: id.to_owned(),
        product: Product::Client,
        targets: Vec::new(),
        player: PlayerProfile::Release,
        output: None,
        package: Vec::new(),
        application: ApplicationSettings::default(),
        icon: None,
        cooking: Cooking::All,
        server_assets: ServerAssets::Simulation,
        features: Vec::new(),
        signing: None,
        builtin: false,
        configuration: Configuration::Shipping,
        layout: Layout::Volume,
        encrypt: true,
        embed: false,
        network: Network::Standalone,
        textures: TextureCompression::Auto,
        materials: MaterialDetail::Full,
        audio: AudioCompression::Auto,
        audio_quality: DEFAULT_AUDIO_QUALITY,
    }
}

pub fn write(root: &Path, file: &ProfileFile) -> Result<PathBuf> {
    let path = root.join(PROFILES_FILE);
    let json = serde_json::to_string_pretty(file).expect("the profiles are plain JSON");
    asterune_platform::fs::write(&path, format!("{json}\n")).with_context(|| {
        tr!(
            "export.errors.failed_write_path",
            path = path.display().to_string()
        )
    })?;
    Ok(path)
}

pub fn starter() -> ProfileFile {
    let mut profiles = BTreeMap::new();
    for profile in builtin() {
        profiles.insert(
            profile.id.clone(),
            ProfileEntry {
                label: Some(profile.label.clone()),
                product: Some(profile.product),
                targets: Some(
                    profile
                        .targets
                        .iter()
                        .map(|target| target.key().to_owned())
                        .collect(),
                ),
                player: None,
                output: None,
                package: Some(profile.package.clone()),
                application: None,
                icon: None,
                cooking: Some(profile.cooking),
                server_assets: None,
                features: None,
                signing: None,
                configuration: Some(profile.configuration),
                ..ProfileEntry::default()
            },
        );
    }
    ProfileFile {
        format_version: FORMAT_VERSION,
        profiles,
        signing: BTreeMap::new(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn scratch(tag: &str) -> PathBuf {
        asterune_testkit::scratch(&format!("export-profiles-{tag}"))
    }

    #[test]
    fn missing_export_profiles_uses_builtins() {
        let root = scratch("builtin");
        let settings = read(&root).unwrap();
        assert!(!settings.written);
        assert_eq!(
            settings
                .default_profile()
                .map(|profile| profile.id.as_str()),
            Some(DESKTOP_RELEASE)
        );
        for profile in &settings.profiles {
            assert!(
                profile.builtin,
                "{} is not marked as one of ours",
                profile.id
            );
            if profile.id != "debug" {
                assert_eq!(
                    profile.player,
                    PlayerProfile::Release,
                    "{} ships a debug player",
                    profile.id
                );
            }
        }
        let debug = settings.get("debug").unwrap();
        assert_eq!(debug.player, PlayerProfile::Debug);
        assert!(
            debug.targets.is_empty(),
            "a debug build cross-ships to other machines"
        );
        assert_eq!(
            settings.get("linux-release").unwrap().package,
            vec![PackageFormat::TarZstd]
        );
        assert_eq!(
            settings.get("dedicated-server-linux").unwrap().product,
            Product::DedicatedServer
        );
        asterune_platform::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn export_profiles_override_fields() {
        let root = scratch("override");
        asterune_platform::fs::write(
            root.join(PROFILES_FILE),
            r#"{
              "formatVersion": 1,
              "profiles": {
                "linux-release": { "output": "build/linux", "signing": "linux" },
                "itch": { "label": "itch.io", "targets": ["windows-x86_64", "linux-x86_64"], "package": ["zip"] }
              },
              "signing": {
                "linux": { "steps": [{ "command": "true", "requires": ["LINUX_SIGNING_KEY"] }] }
              }
            }"#,
        )
        .unwrap();
        let settings = read(&root).unwrap();
        assert!(settings.written);
        let linux = settings.get("linux-release").unwrap();
        assert_eq!(linux.output.as_deref(), Some("build/linux"));
        assert_eq!(
            linux.targets,
            vec![ExportTarget::LinuxX86_64],
            "the built-in target was lost"
        );
        assert_eq!(linux.label, "Linux Release", "the built-in label was lost");
        assert_eq!(
            linux.package,
            vec![PackageFormat::TarZstd],
            "the built-in package was lost"
        );
        assert_eq!(linux.signing.as_deref(), Some("linux"));
        assert_eq!(
            linux.output_directory(&root),
            Some(root.join("build/linux"))
        );

        let itch = settings.get("itch").unwrap();
        assert!(!itch.builtin);
        assert_eq!(itch.label, "itch.io");
        assert_eq!(
            itch.targets,
            vec![ExportTarget::WindowsX86_64, ExportTarget::LinuxX86_64]
        );
        assert_eq!(
            settings.signing["linux"].steps[0].requires,
            vec!["LINUX_SIGNING_KEY"]
        );
        assert!(
            settings.signing["linux"].steps[0].required,
            "a signing step is required unless it says otherwise"
        );
        assert!(settings.warnings.is_empty(), "{:?}", settings.warnings);
        asterune_platform::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn unreadable_export_profiles_returns_error() {
        let root = scratch("unreadable");
        asterune_platform::fs::write(root.join(PROFILES_FILE), "{ not json").unwrap();
        assert!(
            read(&root)
                .unwrap_err()
                .to_string()
                .contains("export profile file")
        );
        asterune_platform::fs::write(root.join(PROFILES_FILE), r#"{"formatVersion": 9}"#).unwrap();
        assert!(read(&root).unwrap_err().to_string().contains("file 9"));
        asterune_platform::fs::write(
            root.join(PROFILES_FILE),
            r#"{"formatVersion": 1, "profiles": {"x": {"targests": ["linux-x86_64"]}}}"#,
        )
        .unwrap();
        assert!(read(&root).is_err(), "an unknown field was accepted");
        asterune_platform::fs::write(
            root.join(PROFILES_FILE),
            r#"{"formatVersion": 1, "profiles": {"x": {"targets": ["macos"]}}}"#,
        )
        .unwrap();
        let settings = read(&root).unwrap();
        assert!(settings.get("x").unwrap().targets.is_empty());
        assert_eq!(settings.warnings.len(), 1);
        assert!(
            settings.warnings[0].contains("macos-aarch64"),
            "{:?}",
            settings.warnings
        );
        asterune_platform::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn starter_export_profiles_match_builtins() {
        let root = scratch("starter");
        write(&root, &starter()).unwrap();
        let settings = read(&root).unwrap();
        let plain = ExportSettings {
            profiles: builtin(),
            ..ExportSettings::default()
        };
        for expected in &plain.profiles {
            let actual = settings.get(&expected.id).expect(&expected.id);
            assert_eq!(actual.targets, expected.targets, "{}", expected.id);
            assert_eq!(actual.player, expected.player, "{}", expected.id);
            assert_eq!(actual.package, expected.package, "{}", expected.id);
            assert_eq!(actual.product, expected.product, "{}", expected.id);
        }
        asterune_platform::fs::remove_dir_all(root).unwrap();
    }
}
