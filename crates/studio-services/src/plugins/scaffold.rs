use std::path::{Path, PathBuf};

use asterune_astra_project::discover::DERIVED_PACKAGES;
use serde_json::Value;

use super::manifest::{self, Permissions};
use crate::i18n::tr;

const ENTRY: &str =
    include_str!("../../../../engine/assets/studio/plugins/template/editor/init.astra");
const README: &str = include_str!("../../../../engine/assets/studio/plugins/template/README.md");
const SPEC: &str =
    include_str!("../../../../engine/assets/studio/plugins/template/tests/plugin.spec.astra");
const API_MANIFEST: &str =
    include_str!("../../../../engine/assets/studio/plugins/types/package.json");
pub const TYPES_STUDIO: &str =
    include_str!("../../../../engine/assets/studio/plugins/types/init.astra");
pub const TYPES_UI: &str = include_str!("../../../../engine/assets/studio/plugins/types/ui.astra");
pub const TYPES_TEST: &str =
    include_str!("../../../../engine/assets/studio/plugins/types/test.astra");
pub const TYPES_INSTANCE: &str =
    include_str!("../../../../engine/assets/studio/plugins/types/instance.astra");

pub const API_FILES: [(&str, &str); 5] = [
    ("package.json", API_MANIFEST),
    ("init.astra", TYPES_STUDIO),
    ("ui.astra", TYPES_UI),
    ("test.astra", TYPES_TEST),
    ("instance.astra", TYPES_INSTANCE),
];

pub fn api_dir() -> PathBuf {
    Path::new(DERIVED_PACKAGES).join("@asterune/studio-api")
}

const EXTENSIONS: &str = "{\n\t\"recommendations\": [\"asterune.astra\"]\n}\n";

const GITIGNORE: &str = ".DS_Store\n.asterune/\n";

fn astra_text(text: &str) -> String {
    text.replace('\\', "\\\\")
        .replace('"', "\\\"")
        .replace('\n', "\\n")
        .replace('\r', "\\r")
}

pub fn folder_name(name: &str) -> String {
    let mut folder = String::new();
    for c in name.chars() {
        if c.is_ascii_alphanumeric() {
            folder.push(c.to_ascii_lowercase());
        } else if !folder.is_empty() && !folder.ends_with('-') {
            folder.push('-');
        }
    }
    let folder = folder.trim_end_matches('-').to_owned();
    if folder.is_empty() {
        "plugin".into()
    } else {
        folder
    }
}

pub fn write_types(root: &Path) -> Result<(), String> {
    let dir = root.join(api_dir());
    asterune_platform::fs::create_dir_all(&dir).map_err(|error| error.to_string())?;
    for (file, text) in API_FILES {
        asterune_platform::fs::write(dir.join(file), text).map_err(|error| error.to_string())?;
    }
    Ok(())
}

fn writer(root: &Path) -> impl Fn(&str, &str) -> Result<(), String> + '_ {
    move |relative: &str, text: &str| {
        let path = root.join(relative);
        if let Some(dir) = path.parent() {
            asterune_platform::fs::create_dir_all(dir).map_err(|error| error.to_string())?;
        }
        asterune_platform::fs::write(&path, text).map_err(|error| {
            tr!(
                "plugins.messages.relative_error",
                relative = relative.to_string(),
                error = error.to_string()
            )
        })
    }
}

fn write_code(root: &Path, name: &str, id: &str) -> Result<(), String> {
    let write = writer(root);
    write(
        manifest::DEFAULT_MAIN,
        &ENTRY
            .replace("{{NAME}}", &astra_text(name))
            .replace("{{ID}}", id),
    )?;
    write(
        &format!("tests/{}.spec.astra", folder_name(name)),
        &SPEC.replace("{{NAME}}", name),
    )?;
    write_types(root)
}

fn checked_name(name: &str) -> Result<&str, String> {
    let name = name.trim();
    if name.is_empty() {
        return Err(tr!("plugins.labels.plugin_name_required"));
    }
    if name.chars().count() > 48 {
        return Err(tr!(
            "plugins.errors.plugin_name_must_not_exceed_48_characters"
        ));
    }
    Ok(name)
}

pub fn create(
    parent: &Path,
    name: &str,
    publisher: &str,
    permissions: &Permissions,
) -> Result<(PathBuf, String), String> {
    let name = checked_name(name)?;
    let id = manifest::suggest_id(publisher, name);
    if !manifest::valid_id(&id) {
        return Err(tr!("plugins.errors.invalid_plugin_id_name", name = name));
    }
    let root = parent.join(folder_name(name));
    if asterune_platform::fs::exists(&root) {
        return Err(tr!(
            "plugins.messages.plugin_folder_root_already_exists_choose_another",
            root = root.display().to_string()
        ));
    }
    let author = (!publisher.trim().is_empty()).then_some(publisher.trim());
    let result = (|| {
        let write = writer(&root);
        write(
            manifest::FILE,
            &manifest::template(&id, name, author, permissions),
        )?;
        write(
            "README.md",
            &README.replace("{{NAME}}", name).replace("{{ID}}", &id),
        )?;
        write(".vscode/extensions.json", EXTENSIONS)?;
        write(".gitignore", GITIGNORE)?;
        write_code(&root, name, &id)
    })();
    if let Err(error) = result {
        let _ = asterune_platform::fs::remove_dir_all(&root);
        return Err(error);
    }
    Ok((root, id))
}

pub fn add_editor(
    package_root: &Path,
    name: &str,
    publisher: &str,
    permissions: &Permissions,
) -> Result<(PathBuf, String), String> {
    let name = checked_name(name)?;
    let editor = package_root.join(super::EDITOR_FOLDER);
    if asterune_platform::fs::exists(&editor) {
        return Err(tr!(
            "plugins.messages.plugin_folder_root_already_exists_choose_another",
            root = editor.display().to_string()
        ));
    }
    let path = package_root.join(manifest::FILE);
    let text = asterune_platform::fs::read_to_string(&path).map_err(|error| error.to_string())?;
    let mut json: Value = serde_json::from_str(&text).map_err(|error| error.to_string())?;
    let id = json["name"].as_str().unwrap_or_default().to_owned();
    let template: Value = serde_json::from_str(&manifest::template(
        &id,
        name,
        (!publisher.trim().is_empty()).then_some(publisher.trim()),
        permissions,
    ))
    .map_err(|error| error.to_string())?;
    let roles = json["roles"].as_array().cloned().unwrap_or_default();
    if !roles.iter().any(|role| role == "editor") {
        let mut roles = roles;
        roles.push(Value::from("editor"));
        json["roles"] = Value::Array(roles);
    }
    json["editor"] = template["editor"].clone();
    asterune_platform::fs::write(
        &path,
        serde_json::to_string_pretty(&json).unwrap_or_default() + "\n",
    )
    .map_err(|error| error.to_string())?;
    write_code(package_root, name, &id)?;
    Ok((package_root.to_path_buf(), id))
}

pub fn create_package(
    project: &Path,
    name: &str,
    publisher: &str,
    permissions: &Permissions,
) -> Result<(PathBuf, String), String> {
    use asterune_game_core::packages::{self, Dependency, PackageName, Source};
    let id = manifest::suggest_id(publisher, name.trim());
    let package_name = PackageName::parse(&id).map_err(|error| error.to_string())?;
    let parent = project
        .join(packages::authoring::LOCAL_PACKAGES)
        .join(&package_name.scope);
    asterune_platform::fs::create_dir_all(&parent).map_err(|error| error.to_string())?;
    let (root, id) = create(&parent, name, publisher, permissions)?;
    let relative = root.strip_prefix(project).unwrap_or(&root).to_path_buf();
    packages::add_requirement(
        project,
        &package_name,
        Dependency {
            source: Source::Path(relative),
            range: None,
            off: Vec::new(),
        },
    )
    .map_err(|error| error.to_string())?;
    Ok((root, id))
}
