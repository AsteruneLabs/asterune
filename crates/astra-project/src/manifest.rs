use std::fmt;
use std::path::{Path, PathBuf};

use serde_json::Value as Json;

pub const GAME_FILE: &str = "asterune.json";
pub const PACKAGE_FILE: &str = "package.json";
pub const ENGINE_FIELD: &str = "asterune";
pub const ASTRA_FIELD: &str = "astra";

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Error {
    pub file: PathBuf,
    pub message: String,
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}: {}", self.file.display(), self.message)
    }
}

impl std::error::Error for Error {}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Mode {
    Strict,
    Nonstrict,
    Nocheck,
}

impl Mode {
    pub fn parse(word: &str) -> Option<Self> {
        Some(match word {
            "strict" => Self::Strict,
            "nonstrict" => Self::Nonstrict,
            "nocheck" => Self::Nocheck,
            _ => return None,
        })
    }

    pub fn word(self) -> &'static str {
        match self {
            Self::Strict => "strict",
            Self::Nonstrict => "nonstrict",
            Self::Nocheck => "nocheck",
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Segment {
    pub name: String,
    pub class: String,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Root {
    pub folder: String,
    pub at: Vec<Segment>,
}

impl Root {
    pub fn parse_path(text: &str) -> Result<Vec<Segment>, String> {
        let mut at = Vec::new();
        for (index, step) in text.split('/').enumerate() {
            let (name, class) = match step.split_once(':') {
                Some((name, class)) => (name, class.to_owned()),
                None if index == 0 => (step, step.to_owned()),
                None => (step, "Folder".to_owned()),
            };
            if name.is_empty() || class.is_empty() {
                return Err(format!(
                    "'{text}' is not an instance path: Service/Name[:Class]/…"
                ));
            }
            at.push(Segment {
                name: name.to_owned(),
                class,
            });
        }
        Ok(at)
    }

    pub fn path_text(&self) -> String {
        self.at
            .iter()
            .map(|segment| segment.name.as_str())
            .collect::<Vec<_>>()
            .join("/")
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Astra {
    pub mode: Option<Mode>,
    pub roots: Vec<Root>,
    pub alias: Option<String>,
    pub aliases: Vec<(String, String)>,
    pub implicit: bool,
}

const ASTRA_KEYS: [&str; 5] = ["mode", "roots", "alias", "aliases", "implicit"];

impl Astra {
    pub fn parse(value: &Json) -> Result<Self, String> {
        let Some(object) = value.as_object() else {
            return Err("\"astra\" is an object".to_owned());
        };
        for key in object.keys() {
            if !ASTRA_KEYS.contains(&key.as_str()) {
                return Err(format!(
                    "\"astra\" has no key \"{key}\" (it has {})",
                    ASTRA_KEYS.join(", ")
                ));
            }
        }
        let mut astra = Self::default();
        if let Some(mode) = object.get("mode") {
            let word = mode.as_str().unwrap_or_default();
            astra.mode = Some(Mode::parse(word).ok_or_else(|| {
                format!("\"astra.mode\" is strict, nonstrict or nocheck, not {mode}")
            })?);
        }
        if let Some(roots) = object.get("roots") {
            let Some(roots) = roots.as_object() else {
                return Err("\"astra.roots\" maps folders to instance paths".to_owned());
            };
            for (folder, at) in roots {
                let at = at
                    .as_str()
                    .ok_or_else(|| format!("\"astra.roots.{folder}\" is an instance path"))?;
                if folder != "."
                    && (folder.is_empty()
                        || folder.starts_with(['.', '/'])
                        || folder.contains('\\'))
                {
                    return Err(format!(
                        "\"astra.roots\": '{folder}' is not a folder of the package"
                    ));
                }
                astra.roots.push(Root {
                    folder: folder.clone(),
                    at: Root::parse_path(at)?,
                });
            }
        }
        if let Some(alias) = object.get("alias") {
            let alias = alias.as_str().filter(|alias| is_alias(alias));
            astra.alias = Some(
                alias
                    .ok_or("\"astra.alias\" is a name starting with @")?
                    .to_owned(),
            );
        }
        if let Some(aliases) = object.get("aliases") {
            let Some(aliases) = aliases.as_object() else {
                return Err("\"astra.aliases\" maps names to packages".to_owned());
            };
            for (alias, target) in aliases {
                let target = target.as_str().filter(|target| target.starts_with('@'));
                match target {
                    Some(target) if is_alias(alias) => {
                        astra.aliases.push((alias.clone(), target.to_owned()))
                    }
                    _ => {
                        return Err(format!(
                            "\"astra.aliases\": '{alias}' names a package (\"@scope/name\")"
                        ));
                    }
                }
            }
        }
        if let Some(implicit) = object.get("implicit") {
            astra.implicit = implicit
                .as_bool()
                .ok_or("\"astra.implicit\" is true or false")?;
        }
        Ok(astra)
    }
}

fn is_alias(text: &str) -> bool {
    text.len() > 1 && text.starts_with('@') && !text.ends_with('/')
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    Game,
    Package,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Dependency {
    pub name: String,
    pub path: Option<PathBuf>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Manifest {
    pub kind: Kind,
    pub dir: PathBuf,
    pub name: String,
    pub roles: Vec<String>,
    pub dependencies: Vec<Dependency>,
    pub start: Option<String>,
    pub astra: Astra,
}

impl Manifest {
    pub fn file(&self) -> PathBuf {
        self.dir.join(match self.kind {
            Kind::Game => GAME_FILE,
            Kind::Package => PACKAGE_FILE,
        })
    }

    pub fn has_role(&self, role: &str) -> bool {
        self.roles.iter().any(|candidate| candidate == role)
    }
}

pub fn read(dir: &Path) -> Result<Option<Manifest>, Error> {
    for (kind, file) in [(Kind::Game, GAME_FILE), (Kind::Package, PACKAGE_FILE)] {
        let path = dir.join(file);
        let Ok(text) = asterune_platform::fs::read_to_string(&path) else {
            continue;
        };
        let error = |message: String| Error {
            file: path.clone(),
            message,
        };
        let value: Json = serde_json::from_str(&text).map_err(|parse| error(parse.to_string()))?;
        if kind == Kind::Package && value.get(ENGINE_FIELD).is_none() {
            continue;
        }
        return parse(kind, dir, &value).map(Some).map_err(error);
    }
    Ok(None)
}

pub fn parse(kind: Kind, dir: &Path, value: &Json) -> Result<Manifest, String> {
    let string = |key: &str| value.get(key).and_then(Json::as_str).map(str::to_owned);
    let name = string("name").ok_or("the manifest names no \"name\"")?;
    let dependencies_key = match kind {
        Kind::Game => "packages",
        Kind::Package => "dependencies",
    };
    let mut dependencies = Vec::new();
    if let Some(listed) = value.get(dependencies_key).and_then(Json::as_object) {
        for (name, source) in listed {
            let path = source.get("path").and_then(Json::as_str).map(PathBuf::from);
            dependencies.push(Dependency {
                name: name.clone(),
                path,
            });
        }
    }
    let roles = value
        .get("roles")
        .and_then(Json::as_array)
        .map(|roles| {
            roles
                .iter()
                .filter_map(Json::as_str)
                .map(str::to_owned)
                .collect()
        })
        .unwrap_or_default();
    let astra = match value.get(ASTRA_FIELD) {
        Some(block) => Astra::parse(block)?,
        None => Astra::default(),
    };
    Ok(Manifest {
        kind,
        dir: dir.to_path_buf(),
        name,
        roles,
        dependencies,
        start: string("start"),
        astra,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn astra_block_reads_roots_aliases_and_mode() {
        let astra = Astra::parse(&json!({
            "mode": "strict",
            "roots": { "CoreScripts": "EngineUI/CoreScripts", "AstGui": "EngineUI/AstGui:ScreenGui" },
            "alias": "@studio-internal",
            "aliases": { "@studio": "@asterune/studio-api" }
        }))
        .unwrap();
        assert_eq!(astra.mode, Some(Mode::Strict));
        assert_eq!(astra.roots[0].folder, "AstGui", "roots in name order");
        assert_eq!(
            astra.roots[0].at,
            [
                Segment {
                    name: "EngineUI".into(),
                    class: "EngineUI".into()
                },
                Segment {
                    name: "AstGui".into(),
                    class: "ScreenGui".into()
                },
            ]
        );
        assert_eq!(astra.roots[1].at[1].class, "Folder");
        assert_eq!(astra.alias.as_deref(), Some("@studio-internal"));
        assert_eq!(
            astra.aliases,
            [("@studio".to_owned(), "@asterune/studio-api".to_owned())]
        );
    }

    #[test]
    fn astra_block_rejects_unknown_keys_and_bad_values() {
        for bad in [
            json!({ "root": {} }),
            json!({ "mode": "loose" }),
            json!({ "roots": { "../up": "Shared" } }),
            json!({ "roots": { "src": "Shared//X" } }),
            json!({ "alias": "studio" }),
            json!({ "aliases": { "@a": "b" } }),
        ] {
            assert!(Astra::parse(&bad).is_err(), "{bad}");
        }
    }

    #[test]
    fn npm_package_json_is_ignored() {
        let dir = std::env::temp_dir().join(format!("astra-project-npm-{}", std::process::id()));
        asterune_platform::fs::create_dir_all(&dir).unwrap();
        asterune_platform::fs::write(
            dir.join(PACKAGE_FILE),
            r#"{ "name": "@types/node", "version": "1.0.0" }"#,
        )
        .unwrap();
        assert_eq!(read(&dir).unwrap(), None);
        asterune_platform::fs::write(
            dir.join(PACKAGE_FILE),
            r#"{ "name": "@me/kit", "asterune": "^26.1", "dependencies": { "@me/base": { "path": "../base" } } }"#,
        )
        .unwrap();
        let manifest = read(&dir).unwrap().unwrap();
        assert_eq!(
            (manifest.kind, manifest.name.as_str()),
            (Kind::Package, "@me/kit")
        );
        assert_eq!(
            manifest.dependencies[0].path.as_deref(),
            Some(Path::new("../base"))
        );
        asterune_platform::fs::remove_dir_all(&dir).unwrap();
    }
}
