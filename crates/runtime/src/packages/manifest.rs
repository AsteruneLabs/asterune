use std::collections::BTreeMap;
use std::fmt;
use std::path::{Path, PathBuf};

use serde_json::Value as Json;

use super::PackageError;

pub const PACKAGE_FILE: &str = "package.json";

pub const ENGINE_SCOPE: &str = "asterune";

#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct PackageName {
    pub scope: String,
    pub name: String,
}

fn valid_part(part: &str) -> bool {
    !part.is_empty()
        && part.len() <= 64
        && part.starts_with(|c: char| c.is_ascii_lowercase())
        && part
            .chars()
            .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-')
        && !part.ends_with('-')
}

impl PackageName {
    pub fn parse(text: &str) -> Result<Self, PackageError> {
        let refused = || {
            PackageError::new(format!(
                "'{text}' is not a package name: @scope/name, in lowercase letters, digits and '-'"
            ))
        };
        let rest = text.strip_prefix('@').ok_or_else(refused)?;
        let (scope, name) = rest.split_once('/').ok_or_else(refused)?;
        if !valid_part(scope) || !valid_part(name) {
            return Err(refused());
        }
        Ok(Self {
            scope: scope.to_owned(),
            name: name.to_owned(),
        })
    }

    pub fn is_engine(&self) -> bool {
        self.scope == ENGINE_SCOPE
    }
}

impl fmt::Display for PackageName {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "@{}/{}", self.scope, self.name)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Role {
    Runtime,
    Editor,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Language {
    Astra,
    Rust,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Permission {
    Http,
    Storage,
    NetworkRemotes,
}

trait Word: Copy + Ord + 'static {
    const ALL: &'static [Self];

    fn key(self) -> &'static str;

    fn from_key(key: &str) -> Option<Self> {
        Self::ALL.iter().copied().find(|value| value.key() == key)
    }
}

macro_rules! words {
    ($ty:ty { $($variant:ident = $word:literal),* $(,)? }) => {
        impl $ty {
            pub const ALL: &'static [$ty] = &[$(<$ty>::$variant),*];

            pub fn key(self) -> &'static str {
                match self { $(<$ty>::$variant => $word),* }
            }
        }

        impl Word for $ty {
            const ALL: &'static [$ty] = <$ty>::ALL;

            fn key(self) -> &'static str {
                <$ty>::key(self)
            }
        }
    };
}

words!(Role { Runtime = "runtime", Editor = "editor" });
words!(Language { Astra = "astra", Rust = "rust" });
words!(Permission { Http = "http", Storage = "storage", NetworkRemotes = "network-remotes" });

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum GitRef {
    Tag(String),
    Rev(String),
    Newest,
}

impl GitRef {
    pub fn pin(&self) -> Option<String> {
        match self {
            Self::Tag(tag) => Some(format!("tag {tag}")),
            Self::Rev(rev) => Some(format!("rev {rev}")),
            Self::Newest => None,
        }
    }

    pub fn admits(&self, commit: &str, pin: Option<&str>) -> bool {
        match self {
            Self::Newest => true,
            Self::Rev(rev) if commit.starts_with(rev.as_str()) => true,
            _ => self.pin().as_deref() == pin,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Source {
    Bundled,
    Path(PathBuf),
    Git { url: String, reference: GitRef },
}

impl Source {
    pub fn describe(&self) -> String {
        match self {
            Self::Bundled => "the engine".into(),
            Self::Path(path) => format!("the folder {}", path.display()),
            Self::Git { url, .. } => format!("the repository {url}"),
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Dependency {
    pub source: Source,
    pub range: Option<semver::VersionReq>,
    pub off: Vec<String>,
}

pub fn is_piece_path(path: &str) -> bool {
    let mut parts = path.split('/');
    parts
        .next()
        .is_some_and(|root| crate::layout::GAME_ROOTS.contains(&root))
        && path.contains('/')
        && path
            .split('/')
            .all(|part| !part.is_empty() && part != ".." && !part.starts_with('.'))
}

fn version_req(text: &str, at: &str) -> Result<semver::VersionReq, PackageError> {
    semver::VersionReq::parse(text).map_err(|error| {
        PackageError::new(format!("{at}: '{text}' is not a version range ({error})"))
    })
}

impl Dependency {
    pub fn from_json(name: &PackageName, json: &Json, at: &str) -> Result<Self, PackageError> {
        match json {
            Json::String(range) => {
                if !name.is_engine() {
                    return Err(PackageError::new(format!(
                        "{at}: {name} needs a source: {{ \"path\": … }} or {{ \"git\": …, \"tag\": … }} \
                         (a bare version range names one of the engine's @asterune packages)"
                    )));
                }
                Ok(Self {
                    source: Source::Bundled,
                    range: Some(version_req(range, at)?),
                    off: Vec::new(),
                })
            }
            Json::Object(fields) => {
                for key in fields.keys() {
                    if !["path", "git", "tag", "rev", "version", "off"].contains(&key.as_str()) {
                        return Err(PackageError::new(format!(
                            "{at}: \"{key}\" is not read (a source is path, or git with tag, rev or version; \"off\" lists pieces turned off)"
                        )));
                    }
                }
                let text = |key: &str| fields.get(key).and_then(Json::as_str);
                let range = text("version")
                    .map(|range| version_req(range, at))
                    .transpose()?;
                let mut off = Vec::new();
                if let Some(list) = fields.get("off") {
                    let list = list.as_array().ok_or_else(|| {
                        PackageError::new(format!(
                            "{at}: \"off\" is a list of paths in the package"
                        ))
                    })?;
                    for item in list {
                        let path = item.as_str().unwrap_or_default();
                        if !is_piece_path(path) {
                            return Err(PackageError::new(format!(
                                "{at}: '{path}' is not a piece of the package (Client/Name, Server/Name, Shared/Name)"
                            )));
                        }
                        if !off.iter().any(|known| known == path) {
                            off.push(path.to_owned());
                        }
                    }
                    off.sort();
                }
                if name.is_engine() && (fields.contains_key("path") || fields.contains_key("git")) {
                    return Err(PackageError::new(format!(
                        "{at}: the @{ENGINE_SCOPE} scope is the engine's own: {name} comes with the engine, from no folder or repository"
                    )));
                }
                let source = match (text("path"), text("git")) {
                    (None, None) if name.is_engine() => Source::Bundled,
                    (Some(path), None) => Source::Path(PathBuf::from(path)),
                    (None, Some(url)) => Source::Git {
                        url: url.to_owned(),
                        reference: match (text("tag"), text("rev")) {
                            (Some(tag), None) => GitRef::Tag(tag.to_owned()),
                            (None, Some(rev)) => GitRef::Rev(rev.to_owned()),
                            (None, None) if range.is_some() => GitRef::Newest,
                            _ => {
                                return Err(PackageError::new(format!(
                                    "{at}: a git source names a \"tag\", a \"rev\", or a \"version\" range"
                                )));
                            }
                        },
                    },
                    _ => {
                        return Err(PackageError::new(format!(
                            "{at}: a source is {{ \"path\": … }} or {{ \"git\": … }}"
                        )));
                    }
                };
                Ok(Self { source, range, off })
            }
            _ => Err(PackageError::new(format!(
                "{at}: a dependency is a version range or a source object"
            ))),
        }
    }

    pub fn to_json(&self) -> Json {
        let range = self.range.as_ref().map(ToString::to_string);
        let mut out = match &self.source {
            Source::Bundled if self.off.is_empty() => {
                return Json::String(range.unwrap_or_else(|| "*".into()));
            }
            Source::Bundled => {
                serde_json::json!({ "version": range.unwrap_or_else(|| "*".into()) })
            }
            Source::Path(path) => {
                let mut out =
                    serde_json::json!({ "path": path.to_string_lossy().replace('\\', "/") });
                if let Some(range) = range {
                    out["version"] = Json::String(range);
                }
                out
            }
            Source::Git { url, reference } => {
                let mut out = serde_json::json!({ "git": url });
                match reference {
                    GitRef::Tag(tag) => out["tag"] = Json::String(tag.clone()),
                    GitRef::Rev(rev) => out["rev"] = Json::String(rev.clone()),
                    GitRef::Newest => {}
                }
                if let Some(range) = range {
                    out["version"] = Json::String(range);
                }
                out
            }
        };
        if !self.off.is_empty() {
            out["off"] = Json::from(self.off.clone());
        }
        out
    }
}

pub fn dependencies_from_json(
    json: Option<&Json>,
    at: &str,
) -> Result<BTreeMap<PackageName, Dependency>, PackageError> {
    let mut out = BTreeMap::new();
    let Some(json) = json else {
        return Ok(out);
    };
    let table = json
        .as_object()
        .ok_or_else(|| PackageError::new(format!("{at}: packages are an object of names")))?;
    for (name, value) in table {
        let package = PackageName::parse(name)
            .map_err(|error| PackageError::new(format!("{at}: {error}")))?;
        let dependency = Dependency::from_json(&package, value, &format!("{at}: {name}"))?;
        out.insert(package, dependency);
    }
    Ok(out)
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct FeatureSpec {
    pub description: String,
    pub ui: Vec<String>,
    pub slots: Vec<String>,
}

pub fn feature_id(package: &PackageName, feature: &str) -> String {
    format!("{package}:{feature}")
}

pub fn is_feature_name(name: &str) -> bool {
    valid_part(name)
}

#[derive(Clone, Debug, PartialEq)]
pub struct PackageManifest {
    pub name: PackageName,
    pub version: semver::Version,
    pub engine: semver::VersionReq,
    pub description: String,
    pub authors: Vec<String>,
    pub homepage: Option<String>,
    pub dependencies: BTreeMap<PackageName, Dependency>,
    pub roles: Vec<Role>,
    pub languages: Vec<Language>,
    pub permissions: Vec<Permission>,
    pub features: BTreeMap<String, FeatureSpec>,
    pub native: BTreeMap<String, String>,
    pub astra: Option<Json>,
    pub editor: Option<Json>,
}

pub const KEYS: &[&str] = &[
    "name",
    "version",
    "asterune",
    "description",
    "authors",
    "homepage",
    "astra",
    "editor",
    "dependencies",
    "roles",
    "languages",
    "permissions",
    "features",
    "native",
];

fn native_from_json(
    json: Option<&Json>,
    at: &str,
) -> Result<BTreeMap<String, String>, PackageError> {
    let mut out = BTreeMap::new();
    let Some(json) = json else {
        return Ok(out);
    };
    let table = json.as_object().ok_or_else(|| {
        PackageError::new(format!(
            "{at}: \"native\" maps paths in the package to native scripts"
        ))
    })?;
    for (path, id) in table {
        if !is_piece_path(path) {
            return Err(PackageError::new(format!(
                "{at}: native: '{path}' is not a piece of the package (Client/Name, Server/Name, Shared/Name)"
            )));
        }
        let id = id.as_str().filter(|id| !id.is_empty()).ok_or_else(|| {
            PackageError::new(format!(
                "{at}: native: {path} names a native script by its id (character/Animate)"
            ))
        })?;
        out.insert(path.clone(), id.to_owned());
    }
    Ok(out)
}

fn features_from_json(
    json: Option<&Json>,
    at: &str,
) -> Result<BTreeMap<String, FeatureSpec>, PackageError> {
    let mut out = BTreeMap::new();
    let Some(json) = json else {
        return Ok(out);
    };
    let table = json
        .as_object()
        .ok_or_else(|| PackageError::new(format!("{at}: \"features\" is an object of features")))?;
    for (name, spec) in table {
        if !is_feature_name(name) {
            return Err(PackageError::new(format!(
                "{at}: '{name}' is not a feature name (lowercase letters, digits and '-')"
            )));
        }
        let fields = spec
            .as_object()
            .ok_or_else(|| PackageError::new(format!("{at}: feature {name} is an object")))?;
        for key in fields.keys() {
            if !["description", "ui", "slots"].contains(&key.as_str()) {
                return Err(PackageError::new(format!(
                    "{at}: feature {name}: \"{key}\" is not read (description, ui, slots)"
                )));
            }
        }
        let list = |key: &str| -> Vec<String> {
            fields
                .get(key)
                .and_then(Json::as_array)
                .into_iter()
                .flatten()
                .filter_map(|item| item.as_str().map(str::to_owned))
                .collect()
        };
        out.insert(
            name.clone(),
            FeatureSpec {
                description: fields
                    .get("description")
                    .and_then(Json::as_str)
                    .unwrap_or_default()
                    .to_owned(),
                ui: list("ui"),
                slots: list("slots"),
            },
        );
    }
    Ok(out)
}

fn words<T: Word>(json: Option<&Json>, key: &str, at: &str) -> Result<Vec<T>, PackageError> {
    let Some(json) = json else {
        return Ok(Vec::new());
    };
    let list = json
        .as_array()
        .ok_or_else(|| PackageError::new(format!("{at}: \"{key}\" is a list")))?;
    let mut out = Vec::new();
    for item in list {
        let word = item.as_str().unwrap_or_default();
        let value = T::from_key(word).ok_or_else(|| {
            PackageError::new(format!(
                "{at}: '{word}' is not one of the {key} ({})",
                T::ALL
                    .iter()
                    .map(|value| value.key())
                    .collect::<Vec<_>>()
                    .join(", ")
            ))
        })?;
        if !out.contains(&value) {
            out.push(value);
        }
    }
    out.sort();
    Ok(out)
}

pub const BUILT_IN: &[&str] = &[
    "@asterune/astrux",
    "@asterune/console",
    "@asterune/core",
    "@asterune/devtools",
    "@asterune/game-ui",
    "@asterune/hooks",
    "@asterune/runtime",
    "@asterune/shell",
    "@asterune/studio",
    "@asterune/studio-api",
    "@asterune/ui",
];

pub fn is_built_in(name: &PackageName) -> bool {
    BUILT_IN.contains(&name.to_string().as_str())
}

pub const STUDIO_API_VERSION: u64 = 2;

pub fn built_in_version(name: &PackageName) -> semver::Version {
    if name.to_string() == "@asterune/studio-api" {
        semver::Version::new(STUDIO_API_VERSION, 0, 0)
    } else {
        engine_version()
    }
}

pub fn engine_version() -> semver::Version {
    let number = |text: &str| text.parse().expect("the engine's version is a version");
    semver::Version::new(
        number(env!("CARGO_PKG_VERSION_MAJOR")),
        number(env!("CARGO_PKG_VERSION_MINOR")),
        number(env!("CARGO_PKG_VERSION_PATCH")),
    )
}

pub fn this_engine() -> semver::VersionReq {
    let range = format!(
        "^{}.{}",
        env!("CARGO_PKG_VERSION_MAJOR"),
        env!("CARGO_PKG_VERSION_MINOR")
    );
    semver::VersionReq::parse(&range).expect("the engine's version is a version")
}

impl PackageManifest {
    pub fn new(name: PackageName, roles: Vec<Role>, languages: Vec<Language>) -> Self {
        Self {
            name,
            version: semver::Version::new(0, 1, 0),
            engine: this_engine(),
            description: String::new(),
            authors: Vec::new(),
            homepage: None,
            dependencies: Default::default(),
            roles,
            languages,
            permissions: Vec::new(),
            features: Default::default(),
            native: Default::default(),
            astra: None,
            editor: None,
        }
    }

    pub fn from_json_text(text: &str, at: &str) -> Result<Self, PackageError> {
        let json: Json = serde_json::from_str(text)
            .map_err(|error| PackageError::new(format!("{at}: {error}")))?;
        let object = json
            .as_object()
            .ok_or_else(|| PackageError::new(format!("{at} is not a JSON object")))?;
        for key in object.keys() {
            if !KEYS.contains(&key.as_str()) {
                return Err(PackageError::new(format!(
                    "{at}: \"{key}\" is not read; a package states {}",
                    KEYS.join(", ")
                )));
            }
        }
        let text = |key: &str| object.get(key).and_then(Json::as_str);
        let name = PackageName::parse(
            text("name").ok_or_else(|| PackageError::new(format!("{at} has no \"name\"")))?,
        )?;
        let version = text("version")
            .ok_or_else(|| PackageError::new(format!("{at} has no \"version\"")))
            .and_then(|version| {
                semver::Version::parse(version).map_err(|error| {
                    PackageError::new(format!("{at}: '{version}' is not a version ({error})"))
                })
            })?;
        let engine = text(asterune_astra_project::manifest::ENGINE_FIELD)
            .ok_or_else(|| {
                PackageError::new(format!(
                    "{at} has no \"asterune\": the engine versions the package is made for, like \"^26.1\""
                ))
            })
            .and_then(|range| version_req(range, &format!("{at}: \"asterune\"")))?;
        let astra = object
            .get(asterune_astra_project::manifest::ASTRA_FIELD)
            .cloned();
        if let Some(block) = &astra {
            let parsed = asterune_astra_project::manifest::Astra::parse(block)
                .map_err(|error| PackageError::new(format!("{at}: {error}")))?;
            if !parsed.roots.is_empty() && !name.is_engine() {
                return Err(PackageError::new(format!(
                    "{at}: \"astra.roots\" lays out the engine's own packages; a game's package keeps its code in Shared/, Server/ and Client/"
                )));
            }
        }
        let editor = object.get("editor").cloned();
        if editor.as_ref().is_some_and(|editor| !editor.is_object()) {
            return Err(PackageError::new(format!(
                "{at}: \"editor\" is an object (the Studio plugin's manifest)"
            )));
        }
        let authors = match object.get("authors") {
            None => Vec::new(),
            Some(list) => list
                .as_array()
                .filter(|list| list.iter().all(Json::is_string))
                .ok_or_else(|| PackageError::new(format!("{at}: \"authors\" is a list of names")))?
                .iter()
                .filter_map(|author| author.as_str().map(str::to_owned))
                .collect(),
        };
        let mut roles: Vec<Role> = words(object.get("roles"), "roles", at)?;
        if roles.is_empty() {
            roles.push(Role::Runtime);
        }
        let mut languages: Vec<Language> = words(object.get("languages"), "languages", at)?;
        if languages.is_empty() {
            languages.push(Language::Astra);
        }
        Ok(Self {
            features: features_from_json(object.get("features"), at)?,
            native: native_from_json(object.get("native"), at)?,
            dependencies: dependencies_from_json(object.get("dependencies"), at)?,
            permissions: words(object.get("permissions"), "permissions", at)?,
            description: text("description").unwrap_or_default().to_owned(),
            homepage: text("homepage").map(str::to_owned),
            name,
            version,
            engine,
            authors,
            roles,
            languages,
            astra,
            editor,
        })
    }

    pub fn read(root: &Path) -> Result<Self, PackageError> {
        let path = root.join(PACKAGE_FILE);
        let text = asterune_platform::fs::read_to_string(&path)
            .map_err(|error| PackageError::new(format!("{}: {error}", path.display())))?;
        Self::from_json_text(&text, &path.display().to_string())
    }

    pub fn to_json(&self) -> Json {
        let mut out = serde_json::Map::new();
        out.insert("name".into(), Json::String(self.name.to_string()));
        out.insert("version".into(), Json::String(self.version.to_string()));
        out.insert("asterune".into(), Json::String(self.engine.to_string()));
        if !self.description.is_empty() {
            out.insert("description".into(), Json::String(self.description.clone()));
        }
        if !self.authors.is_empty() {
            out.insert("authors".into(), Json::from(self.authors.clone()));
        }
        if let Some(homepage) = &self.homepage {
            out.insert("homepage".into(), Json::String(homepage.clone()));
        }
        if !self.dependencies.is_empty() {
            out.insert(
                "dependencies".into(),
                Json::Object(
                    self.dependencies
                        .iter()
                        .map(|(name, dependency)| (name.to_string(), dependency.to_json()))
                        .collect(),
                ),
            );
        }
        let list =
            |items: Vec<&'static str>| Json::Array(items.into_iter().map(Json::from).collect());
        out.insert(
            "roles".into(),
            list(self.roles.iter().map(|role| role.key()).collect()),
        );
        out.insert(
            "languages".into(),
            list(
                self.languages
                    .iter()
                    .map(|language| language.key())
                    .collect(),
            ),
        );
        if !self.permissions.is_empty() {
            out.insert(
                "permissions".into(),
                list(
                    self.permissions
                        .iter()
                        .map(|permission| permission.key())
                        .collect(),
                ),
            );
        }
        if !self.features.is_empty() {
            out.insert(
                "features".into(),
                Json::Object(
                    self.features
                        .iter()
                        .map(|(name, spec)| {
                            let mut fields = serde_json::Map::new();
                            if !spec.description.is_empty() {
                                fields.insert(
                                    "description".into(),
                                    Json::String(spec.description.clone()),
                                );
                            }
                            if !spec.ui.is_empty() {
                                fields.insert("ui".into(), Json::from(spec.ui.clone()));
                            }
                            if !spec.slots.is_empty() {
                                fields.insert("slots".into(), Json::from(spec.slots.clone()));
                            }
                            (name.clone(), Json::Object(fields))
                        })
                        .collect(),
                ),
            );
        }
        if !self.native.is_empty() {
            out.insert(
                "native".into(),
                Json::Object(
                    self.native
                        .iter()
                        .map(|(path, id)| (path.clone(), Json::String(id.clone())))
                        .collect(),
                ),
            );
        }
        if let Some(astra) = &self.astra {
            out.insert("astra".into(), astra.clone());
        }
        if let Some(editor) = &self.editor {
            out.insert("editor".into(), editor.clone());
        }
        Json::Object(out)
    }

    pub fn ships(&self, language: Language) -> bool {
        self.languages.contains(&language)
    }
}
