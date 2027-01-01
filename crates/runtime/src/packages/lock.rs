use std::path::Path;

use serde_json::Value as Json;

use super::PackageError;
use super::manifest::PackageName;

pub const LOCK_FILE: &str = "asterune.lock";
const FORMAT: u64 = 1;

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum LockedSource {
    Bundled,
    Path(String),
    Git {
        url: String,
        commit: String,
        pin: Option<String>,
    },
}

impl std::fmt::Display for LockedSource {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Bundled => f.write_str("the engine"),
            Self::Path(path) => write!(f, "path {path}"),
            Self::Git { url, commit, .. } => {
                write!(f, "git {url} @ {}", &commit[..commit.len().min(10)])
            }
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LockedPackage {
    pub name: PackageName,
    pub version: semver::Version,
    pub source: LockedSource,
    pub hash: String,
    pub dependencies: Vec<PackageName>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Lock {
    pub packages: Vec<LockedPackage>,
}

impl Lock {
    pub fn get(&self, name: &PackageName) -> Option<&LockedPackage> {
        self.packages.iter().find(|package| &package.name == name)
    }

    pub fn read(root: &Path) -> Result<Option<Self>, PackageError> {
        let path = root.join(LOCK_FILE);
        let Ok(text) = asterune_platform::fs::read_to_string(&path) else {
            return Ok(None);
        };
        Self::from_json_text(&text, &path.display().to_string()).map(Some)
    }

    pub fn from_json_text(text: &str, at: &str) -> Result<Self, PackageError> {
        let refused = |what: &str| PackageError::new(format!("{at}: {what}"));
        let json: Json = serde_json::from_str(text).map_err(|error| refused(&error.to_string()))?;
        if json.get("format").and_then(Json::as_u64) != Some(FORMAT) {
            return Err(refused(&format!("needs \"format\": {FORMAT}")));
        }
        let mut packages = Vec::new();
        for entry in json
            .get("packages")
            .and_then(Json::as_array)
            .into_iter()
            .flatten()
        {
            let text = |key: &str| entry.get(key).and_then(Json::as_str).unwrap_or_default();
            let name = PackageName::parse(text("name"))?;
            let version = semver::Version::parse(text("version"))
                .map_err(|error| refused(&format!("{name}: {error}")))?;
            let source = match entry.get("source") {
                Some(Json::String(word)) if word == "bundled" => LockedSource::Bundled,
                Some(Json::Object(fields)) => {
                    let field =
                        |key: &str| fields.get(key).and_then(Json::as_str).map(str::to_owned);
                    match (field("path"), field("git"), field("commit")) {
                        (Some(path), None, None) => LockedSource::Path(path),
                        (None, Some(url), Some(commit)) => LockedSource::Git {
                            url,
                            commit,
                            pin: field("pin"),
                        },
                        _ => return Err(refused(&format!("{name}: an unreadable source"))),
                    }
                }
                _ => return Err(refused(&format!("{name}: an unreadable source"))),
            };
            let dependencies = entry
                .get("dependencies")
                .and_then(Json::as_array)
                .into_iter()
                .flatten()
                .map(|dependency| PackageName::parse(dependency.as_str().unwrap_or_default()))
                .collect::<Result<Vec<_>, _>>()?;
            packages.push(LockedPackage {
                name,
                version,
                source,
                hash: text("hash").to_owned(),
                dependencies,
            });
        }
        packages.sort_by(|a, b| a.name.cmp(&b.name));
        Ok(Self { packages })
    }

    pub fn to_json_text(&self) -> String {
        let mut packages: Vec<&LockedPackage> = self.packages.iter().collect();
        packages.sort_by(|a, b| a.name.cmp(&b.name));
        let entries: Vec<Json> = packages
            .into_iter()
            .map(|package| {
                let mut dependencies: Vec<String> = package.dependencies.iter().map(ToString::to_string).collect();
                dependencies.sort();
                serde_json::json!({
                    "name": package.name.to_string(),
                    "version": package.version.to_string(),
                    "source": match &package.source {
                        LockedSource::Bundled => Json::from("bundled"),
                        LockedSource::Path(path) => serde_json::json!({ "path": path }),
                        LockedSource::Git { url, commit, pin: None } => serde_json::json!({ "git": url, "commit": commit }),
                        LockedSource::Git { url, commit, pin: Some(pin) } => {
                            serde_json::json!({ "git": url, "commit": commit, "pin": pin })
                        }
                    },
                    "hash": package.hash,
                    "dependencies": dependencies,
                })
            })
            .collect();
        let mut text = serde_json::to_string_pretty(
            &serde_json::json!({ "format": FORMAT, "packages": entries }),
        )
        .unwrap_or_default();
        text.push('\n');
        text
    }

    pub fn write(&self, root: &Path) -> Result<(), PackageError> {
        let path = root.join(LOCK_FILE);
        asterune_fs::atomic::write(&path, self.to_json_text().as_bytes())
            .map_err(|error| PackageError::new(format!("{}: {error}", path.display())))
    }
}
