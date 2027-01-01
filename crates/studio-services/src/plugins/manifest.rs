use asterune_game_core::packages::{PackageManifest, PackageName, Role};
use serde_json::{Value, json};

use crate::i18n::tr;

pub const FILE: &str = asterune_game_core::packages::PACKAGE_FILE;

pub const DEFAULT_MAIN: &str = "editor/init.astra";

pub const API_VERSION: u32 = 2;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord)]
pub enum DocumentAccess {
    #[default]
    None,
    Read,
    Write,
}

impl DocumentAccess {
    pub fn name(self) -> &'static str {
        match self {
            Self::None => "none",
            Self::Read => "read",
            Self::Write => "write",
        }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Permissions {
    pub document: DocumentAccess,
    pub scripts: bool,
    pub files: bool,
    pub assets: DocumentAccess,
}

impl Permissions {
    pub fn is_empty(&self) -> bool {
        *self == Self::default()
    }

    pub fn covers(&self, other: &Self) -> bool {
        self.document >= other.document
            && self.assets >= other.assets
            && (self.scripts || !other.scripts)
            && (self.files || !other.files)
    }

    pub fn digest(&self) -> String {
        format!(
            "document={};scripts={};files={};assets={}",
            self.document.name(),
            self.scripts,
            self.files,
            self.assets.name()
        )
    }

    pub fn from_digest(digest: &str) -> Option<Self> {
        let mut permissions = Self::default();
        for part in digest.split(';') {
            let (key, value) = part.split_once('=')?;
            match key {
                "document" => {
                    permissions.document = match value {
                        "none" => DocumentAccess::None,
                        "read" => DocumentAccess::Read,
                        "write" => DocumentAccess::Write,
                        _ => return None,
                    }
                }
                "scripts" => permissions.scripts = value == "true",
                "files" => permissions.files = value == "true",
                "assets" => {
                    permissions.assets = match value {
                        "none" => DocumentAccess::None,
                        "read" => DocumentAccess::Read,
                        "write" => DocumentAccess::Write,
                        _ => return None,
                    }
                }
                _ => return None,
            }
        }
        Some(permissions)
    }

    pub fn describe(&self) -> Vec<Value> {
        let mut rows = Vec::new();
        match self.document {
            DocumentAccess::None => {}
            DocumentAccess::Read => rows.push(json!({
                "id": "document",
                "icon": "class/magnifying-glass",
                "label": "Read scene",
                "detail": "Inspect instances, properties, and attributes. Read and change the selection.",
                "tone": "neutral",
            })),
            DocumentAccess::Write => rows.push(json!({
                "id": "document",
                "icon": "edit",
                "label": "Edit scene",
                "detail": "Create, edit, move, and delete instances. You can undo each edit.",
                "tone": "warning",
            })),
        }
        match self.assets {
            DocumentAccess::None => {}
            DocumentAccess::Read => rows.push(json!({
                "id": "assets",
                "icon": "gallery",
                "label": "Read project assets",
                "detail": "List and read images, audio, meshes, and materials in this project.",
                "tone": "neutral",
            })),
            DocumentAccess::Write => rows.push(json!({
                "id": "assets",
                "icon": "gallery",
                "label": "Add and replace assets",
                "detail": "Read, add, and replace assets in this project.",
                "tone": "warning",
            })),
        }
        if self.files {
            rows.push(json!({
                "id": "files",
                "icon": "folder",
                "label": "Open and save files",
                "detail": "Read files you select and save files to locations you choose.",
                "tone": "neutral",
            }));
        }
        if self.scripts {
            rows.push(json!({
                "id": "scripts",
                "icon": "code",
                "label": "Read, edit, and run scripts",
                "detail": "Read and edit game scripts and run Astra in the open scene. Grant access only to trusted plugins. Scripts they write can run in your game.",
                "tone": "danger",
            }));
        }
        rows
    }

    pub fn to_json(&self) -> Value {
        json!({
            "document": self.document.name(),
            "scripts": self.scripts,
            "files": self.files,
            "assets": self.assets.name(),
        })
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct Manifest {
    pub id: String,
    pub name: String,
    pub version: String,
    pub description: String,
    pub authors: Vec<String>,
    pub icon: Option<String>,
    pub main: String,
    pub homepage: Option<String>,
    pub api: u32,
    pub permissions: Permissions,
    pub warnings: Vec<String>,
}

impl Manifest {
    pub fn to_json(&self) -> Value {
        json!({
            "id": self.id,
            "name": self.name,
            "version": self.version,
            "description": self.description,
            "authors": self.authors,
            "icon": self.icon,
            "main": self.main,
            "homepage": self.homepage,
            "api": self.api,
            "permissions": self.permissions.to_json(),
            "warnings": self.warnings,
        })
    }
}

const EDITOR_KEYS: &[&str] = &["name", "icon", "main", "api", "permissions"];
const PERMISSION_KEYS: &[&str] = &["document", "scripts", "files", "assets"];

pub fn valid_id(id: &str) -> bool {
    PackageName::parse(id).is_ok()
}

pub fn suggest_id(publisher: &str, name: &str) -> String {
    let slug = |text: &str, fallback: &str| {
        let mut out = String::new();
        for c in text.chars() {
            if c.is_ascii_alphanumeric() {
                out.push(c.to_ascii_lowercase());
            } else if !out.is_empty() && !out.ends_with('-') {
                out.push('-');
            }
        }
        let mut out = out.trim_end_matches('-').to_owned();
        if out.is_empty() {
            out = fallback.to_owned();
        } else if !out.starts_with(|c: char| c.is_ascii_lowercase()) {
            out = format!("{fallback}-{out}");
        }
        out.truncate(64);
        out.trim_end_matches('-').to_owned()
    };
    format!("@{}/{}", slug(publisher, "my"), slug(name, "plugin"))
}

fn access(value: Option<&Value>, key: &str) -> Result<DocumentAccess, String> {
    match value {
        None => Ok(DocumentAccess::None),
        Some(value) => match value.as_str() {
            Some("none") => Ok(DocumentAccess::None),
            Some("read") => Ok(DocumentAccess::Read),
            Some("write") => Ok(DocumentAccess::Write),
            _ => Err(format!(
                "editor.permissions.{key} must be \"none\", \"read\" or \"write\""
            )),
        },
    }
}

fn permissions(value: Option<&Value>, warnings: &mut Vec<String>) -> Result<Permissions, String> {
    let mut permissions = Permissions::default();
    let Some(value) = value else {
        return Ok(permissions);
    };
    let table = value.as_object().ok_or_else(|| {
        "editor.permissions must be an object, e.g. { \"document\": \"write\" }".to_owned()
    })?;
    for key in table.keys() {
        if !PERMISSION_KEYS.contains(&key.as_str()) {
            return Err(tr!(
                "plugins.errors.permissions_unknown_permission_key_value_newer_studio",
                key = key,
                value = PERMISSION_KEYS.join(", ")
            ));
        }
    }
    let flag = |key: &str| match table.get(key) {
        None => Ok(false),
        Some(value) => value
            .as_bool()
            .ok_or_else(|| format!("editor.permissions.{key} must be true or false")),
    };
    permissions.document = access(table.get("document"), "document")?;
    permissions.assets = access(table.get("assets"), "assets")?;
    permissions.scripts = flag("scripts")?;
    permissions.files = flag("files")?;
    if permissions.scripts && permissions.document < DocumentAccess::Write {
        warnings.push(
            "Enabling editor.permissions.scripts also grants scene write access (document = \"write\")"
                .into(),
        );
        permissions.document = DocumentAccess::Write;
    }
    Ok(permissions)
}

pub fn parse(text: &str) -> Result<Manifest, String> {
    let json: Value = serde_json::from_str(text)
        .map_err(|error| format!("{FILE} line {}: {error}", error.line()))?;
    let package = PackageManifest::from_json_text(text, FILE).map_err(|error| error.to_string())?;
    if !package.roles.contains(&Role::Editor) {
        return Err(format!(
            "{FILE}: {} is not a Studio plugin (missing \"editor\" in \"roles\")",
            package.name
        ));
    }
    let mut warnings = Vec::new();
    let empty = serde_json::Map::new();
    let editor = match json.get("editor") {
        None => &empty,
        Some(editor) => editor
            .as_object()
            .ok_or("\"editor\" must be a JSON object")?,
    };
    for key in editor.keys() {
        if !EDITOR_KEYS.contains(&key.as_str()) {
            warnings.push(format!(
                "unknown key editor.{key} (expected one of: {})",
                EDITOR_KEYS.join(", ")
            ));
        }
    }
    let string = |key: &str| -> Result<Option<String>, String> {
        match editor.get(key) {
            None => Ok(None),
            Some(value) => value
                .as_str()
                .map(|text| Some(text.trim().to_owned()))
                .ok_or_else(|| format!("editor.{key} must be a string")),
        }
    };
    let name = string("name")?.unwrap_or_else(|| package.name.name.clone());
    if name.is_empty() || name.chars().count() > 48 {
        return Err(tr!("plugins.errors.plugin_name_must_1_48_characters"));
    }
    let icon = string("icon")?.filter(|icon| !icon.is_empty());
    let main = string("main")?.unwrap_or_else(|| DEFAULT_MAIN.into());
    if !main.ends_with(".astra") && !main.ends_with(".lua") {
        return Err(format!(
            "editor.main \"{main}\" must point to an .astra or .lua file"
        ));
    }
    let inside = main
        .strip_prefix(super::EDITOR_FOLDER)
        .and_then(|rest| rest.strip_prefix('/'))
        .is_some_and(|rest| {
            !rest
                .split(['/', '\\'])
                .any(|part| part.is_empty() || part == "..")
        });
    if !inside {
        return Err(format!(
            "editor.main \"{main}\" must be a relative path inside editor/"
        ));
    }
    if let Some(url) = &package.homepage
        && !url.starts_with("https://")
        && !url.starts_with("http://")
    {
        warnings.push(format!(
            "homepage \"{url}\" must be an http:// or https:// URL"
        ));
    }
    let api = match editor.get("api") {
        None => API_VERSION,
        Some(value) => value
            .as_u64()
            .and_then(|value| u32::try_from(value).ok())
            .ok_or("editor.api must be an integer plugin API version (e.g. \"api\": 2)")?,
    };
    if api > API_VERSION {
        return Err(tr!(
            "plugins.messages.plugin_api_mismatch_requires_api_studio_supports",
            api = api,
            API_VERSION = API_VERSION
        ));
    }
    let permissions = permissions(editor.get("permissions"), &mut warnings)?;
    Ok(Manifest {
        id: package.name.to_string(),
        name,
        version: package.version.to_string(),
        description: package.description,
        authors: package.authors,
        icon,
        main,
        homepage: package.homepage,
        api,
        permissions,
        warnings,
    })
}

pub fn template(id: &str, name: &str, author: Option<&str>, permissions: &Permissions) -> String {
    let package_name = PackageName::parse(id).expect("a valid plugin id");
    let mut manifest = PackageManifest::new(
        package_name,
        vec![Role::Editor],
        vec![asterune_game_core::packages::Language::Astra],
    );
    manifest.description = "Describe the plugin in one sentence.".into();
    manifest.authors = author.into_iter().map(str::to_owned).collect();
    manifest.editor = Some(json!({
        "name": name,
        "icon": "class/puzzle-piece",
        "api": API_VERSION,
        "permissions": permissions.to_json(),
    }));
    serde_json::to_string_pretty(&manifest.to_json()).unwrap_or_default() + "\n"
}
