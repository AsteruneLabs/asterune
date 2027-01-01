use std::path::Path;

use anyhow::Result;
use asterune_update::manifest::Format;
use asterune_version::Version;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    Installer,
    Zip,
    Dmg,
    App,
    AppImage,
    TarZst,
    TarGz,
    Deb,
    Rpm,
    Flatpak,
    Cli,
    PlayerTemplate,
    ServerTemplate,
    Symbols,
    Files,
    Pack,
    AppImagePatch,
}

impl Kind {
    pub fn format(self) -> &'static str {
        match self {
            Kind::Installer => Format::INSTALLER,
            Kind::Zip => Format::ZIP,
            Kind::Dmg => Format::DMG,
            Kind::App => Format::APP,
            Kind::AppImage => Format::APPIMAGE,
            Kind::TarZst => Format::TAR_ZST,
            Kind::TarGz => Format::TAR_GZ,
            Kind::Deb => Format::DEB,
            Kind::Rpm => Format::RPM,
            Kind::Flatpak => Format::FLATPAK,
            Kind::Cli => Format::CLI,
            Kind::PlayerTemplate => Format::PLAYER_TEMPLATE,
            Kind::ServerTemplate => Format::SERVER_TEMPLATE,
            Kind::Symbols => "symbols",
            Kind::Files => "files",
            Kind::Pack => "pack",
            Kind::AppImagePatch => "appimage-patch",
        }
    }

    pub fn id(self) -> &'static str {
        self.format()
    }

    pub fn is_app_source(self) -> bool {
        matches!(self, Kind::Zip | Kind::TarZst | Kind::App | Kind::AppImage)
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Asset {
    pub name: String,
    pub version: Version,
    pub target: String,
    pub kind: Kind,
    pub from: Option<Version>,
}

const TARGETS: [&str; 5] = [
    "windows-x86_64",
    "linux-x86_64",
    "linux-aarch64",
    "macos-aarch64",
    "macos-x86_64",
];

fn split(rest: &str) -> Option<(Version, &'static str, &str)> {
    TARGETS.iter().find_map(|target| {
        let at = rest.find(&format!("-{target}"))?;
        let version = Version::parse(&rest[..at]).ok()?;
        Some((version, *target, &rest[at + 1 + target.len()..]))
    })
}

pub fn parse(name: &str) -> Option<Asset> {
    let asset = |version, target: &str, kind, from| Asset {
        name: name.to_owned(),
        version,
        target: target.to_owned(),
        kind,
        from,
    };
    if let Some(rest) = name.strip_prefix("Asterune-Studio-") {
        let (version, target, suffix) = split(rest)?;
        let kind = match suffix {
            "-setup.exe" => Kind::Installer,
            ".zip" => Kind::Zip,
            ".dmg" => Kind::Dmg,
            ".app.tar.zst" => Kind::App,
            ".AppImage" => Kind::AppImage,
            ".tar.zst" => Kind::TarZst,
            ".tar.gz" => Kind::TarGz,
            ".deb" => Kind::Deb,
            ".rpm" => Kind::Rpm,
            ".flatpak" => Kind::Flatpak,
            _ => return None,
        };
        return Some(asset(version, target, kind, None));
    }
    for (prefix, kind) in [
        ("asterune-cli-", Kind::Cli),
        ("asterune-player-template-", Kind::PlayerTemplate),
        ("asterune-server-template-", Kind::ServerTemplate),
        ("asterune-symbols-", Kind::Symbols),
    ] {
        if let Some(rest) = name.strip_prefix(prefix) {
            let (version, target, suffix) = split(rest)?;
            return matches!(suffix, ".tar.zst" | ".zip")
                .then(|| asset(version, target, kind, None));
        }
    }
    if let Some(rest) = name.strip_prefix("files-") {
        let (version, target, suffix) = split(rest)?;
        return (suffix == ".json").then(|| asset(version, target, Kind::Files, None));
    }
    if let Some(rest) = name.strip_prefix("delta-") {
        let (from, rest) = rest.split_once("-to-")?;
        let from = Version::parse(from).ok()?;
        let (version, target, suffix) = split(rest)?;
        let kind = match suffix {
            ".pack" => Kind::Pack,
            ".AppImage.patch" => Kind::AppImagePatch,
            _ => return None,
        };
        return Some(asset(version, target, kind, Some(from)));
    }
    None
}

pub fn scan(dir: &Path) -> Result<Vec<Asset>> {
    let mut assets: Vec<Asset> = std::fs::read_dir(dir)?
        .filter_map(Result::ok)
        .filter_map(|entry| parse(&entry.file_name().into_string().ok()?))
        .collect();
    assets.sort_by(|a, b| a.name.cmp(&b.name));
    Ok(assets)
}
