use std::collections::BTreeSet;
use std::path::Path;

use super::{LayoutError, SCENES_DIRECTORY, io};
use crate::game::{GameManifest, SceneEntry, is_project_id};

pub const MANIFEST_FILE: &str = "asterune.json";
pub const FORMAT: u64 = 1;
pub const KEYS: [&str; 9] = [
    "format",
    "projectId",
    "name",
    "description",
    "start",
    "runtime",
    "app",
    "packages",
    "features",
];

pub fn is_project(root: &Path) -> bool {
    asterune_platform::fs::is_file(root.join(MANIFEST_FILE))
}

pub fn read_value(root: &Path) -> Result<serde_json::Value, LayoutError> {
    let path = root.join(MANIFEST_FILE);
    let text = asterune_platform::fs::read_to_string(&path).map_err(io(&path))?;
    let value: serde_json::Value = serde_json::from_str(&text)
        .map_err(|error| LayoutError::Manifest(format!("{}: {error}", path.display())))?;
    let object = value
        .as_object()
        .ok_or_else(|| LayoutError::Manifest(format!("{} is not a JSON object", path.display())))?;
    for key in object.keys() {
        if !KEYS.contains(&key.as_str()) {
            return Err(LayoutError::Manifest(format!(
                "{}: \"{key}\" is not read; the manifest states {}",
                path.display(),
                KEYS.join(", ")
            )));
        }
    }
    match object.get("format").and_then(serde_json::Value::as_u64) {
        Some(FORMAT) => {}
        Some(newer) if newer > FORMAT => {
            return Err(LayoutError::Manifest(format!(
                "{} is format {newer}; this build reads format {FORMAT}: open it in a newer Asterune",
                path.display()
            )));
        }
        _ => {
            return Err(LayoutError::Manifest(format!(
                "{} needs \"format\": {FORMAT}",
                path.display()
            )));
        }
    }
    Ok(value)
}

pub fn manifest_text(value: &serde_json::Value) -> String {
    use crate::serialize::json::{Json, print};
    let mut out = Json::object();
    if let Some(object) = value.as_object() {
        for key in KEYS {
            if let Some(entry) = object.get(key) {
                out.push(key, Json::from_serde(entry));
            }
        }
        for (key, entry) in object {
            if !KEYS.contains(&key.as_str()) {
                out.push(key, Json::from_serde(entry));
            }
        }
    }
    print(&out)
}

pub fn read_manifest(root: &Path) -> Result<GameManifest, LayoutError> {
    let value = read_value(root)?;
    let what = root.join(MANIFEST_FILE).display().to_string();
    let string = |key: &str| {
        value
            .get(key)
            .and_then(serde_json::Value::as_str)
            .unwrap_or_default()
            .to_owned()
    };
    let name = string("name");
    if name.is_empty() {
        return Err(LayoutError::Manifest(format!("{what} has no \"name\"")));
    }
    let project_id = string("projectId");
    if !is_project_id(&project_id) {
        return Err(LayoutError::Manifest(format!(
            "{what} needs a \"projectId\": letters, digits, '-', '_' or '.', made once when the project was created"
        )));
    }
    let keys = super::scene_keys(root)?;
    if keys.is_empty() {
        return Err(LayoutError::Layout(format!(
            "{}/{SCENES_DIRECTORY} has no scenes: a scene is a .json file there, or a directory with a scene.json",
            root.display()
        )));
    }
    let mut scenes = Vec::with_capacity(keys.len());
    let mut ids = BTreeSet::new();
    for key in &keys {
        let scene = SceneEntry::read(root, key, &project_id)
            .map_err(|error| LayoutError::Manifest(error.to_string()))?;
        if !ids.insert(scene.id) {
            return Err(LayoutError::Manifest(format!(
                "{what}: '{key}' derives the same scene id as another scene"
            )));
        }
        scenes.push(scene);
    }
    let start = match value.get("start").and_then(serde_json::Value::as_str) {
        Some(key) => key.to_owned(),
        None if scenes.len() == 1 => scenes[0].key.clone(),
        None => {
            return Err(LayoutError::Manifest(format!(
                "{what} needs \"start\": the scene a player starts in, one of {}",
                keys.join(", ")
            )));
        }
    };
    if !keys.contains(&start) {
        return Err(LayoutError::Manifest(format!(
            "{what}: \"start\" is '{start}', and the project has no such scene"
        )));
    }
    let features =
        crate::game::feature_list(value.get("features"), &format!("{what}: \"features\""))
            .map_err(|error| LayoutError::Manifest(error.to_string()))?;
    Ok(GameManifest {
        name,
        description: string("description"),
        project_id,
        start,
        scenes,
        features,
    })
}

/// Makes a new project at `root` (which must not hold one): `asterune.json`
/// with a fresh project id, `runtime` and `app`; the scene `scene_key` (its
/// title `scene_title`), a directory scene with nothing in it yet; and the
/// git files. Answers the project id.
pub fn create_project(
    root: &Path,
    name: &str,
    runtime: serde_json::Value,
    app: serde_json::Value,
    scene_key: &str,
    scene_title: &str,
) -> Result<String, LayoutError> {
    if asterune_platform::fs::exists(root.join(MANIFEST_FILE)) {
        return Err(LayoutError::Layout(format!(
            "{} already holds a project",
            root.display()
        )));
    }
    if !crate::scene::is_scene_key(scene_key) {
        return Err(LayoutError::Layout(format!(
            "'{scene_key}' is not a scene key"
        )));
    }
    asterune_platform::fs::create_dir_all(root).map_err(io(root))?;
    let project_id = crate::game::new_project_id();
    let rust = runtime.get("language").and_then(serde_json::Value::as_str) == Some("rust");
    let mut manifest = serde_json::json!({
        "format": FORMAT,
        "projectId": project_id,
        "name": name,
        "start": scene_key,
        "runtime": runtime,
    });
    if app.as_object().is_some_and(|app| !app.is_empty()) {
        manifest["app"] = app;
    }
    let path = root.join(MANIFEST_FILE);
    asterune_fs::atomic::write(&path, manifest_text(&manifest).as_bytes()).map_err(io(&path))?;
    let about = crate::scene::SceneAbout {
        title: if scene_title == crate::scene::root_name(scene_key) {
            String::new()
        } else {
            scene_title.to_owned()
        },
        ..crate::scene::SceneAbout::default()
    };
    create_scene_with(root, &project_id, scene_key, about)?;
    super::git::write_git_files(root, rust).map_err(io(root))?;
    let _ = super::git::init_merge_driver(root, super::git::MERGE_DRIVER);
    Ok(project_id)
}

/// Makes scene `key` in the project at `root` (which must not have it yet):
/// a directory scene with an empty Folder root, saying `about`, and a new
/// world's look (sky, atmosphere, clouds) in its services. Answers its
/// directory.
pub fn create_scene(
    root: &Path,
    key: &str,
    about: crate::scene::SceneAbout,
) -> Result<std::path::PathBuf, LayoutError> {
    let project_id = read_value(root)?
        .get("projectId")
        .and_then(serde_json::Value::as_str)
        .unwrap_or_default()
        .to_owned();
    create_scene_with(root, &project_id, key, about)
}

pub fn scene_root_file(root: &Path, key: &str) -> std::path::PathBuf {
    let base = root.join(SCENES_DIRECTORY).join(key);
    let directory = base.join(crate::scene::SCENE_FILE);
    if asterune_platform::fs::is_file(&directory) {
        return directory;
    }
    base.with_file_name(format!("{}.json", crate::scene::root_name(key)))
}

pub fn set_scene_features(
    root: &Path,
    key: &str,
    features: &[String],
) -> Result<std::path::PathBuf, LayoutError> {
    use crate::serialize::json::Json;
    let list = Json::Array(
        features
            .iter()
            .map(|feature| Json::string(feature.clone()))
            .collect(),
    );
    set_about_members(
        root,
        key,
        &[("features", (!features.is_empty()).then_some(list))],
    )
}

pub fn set_scene_about(
    root: &Path,
    key: &str,
    title: &str,
    summary: &str,
    tags: &[String],
) -> Result<std::path::PathBuf, LayoutError> {
    use crate::serialize::json::Json;
    let text =
        |value: &str| (!value.trim().is_empty()).then(|| Json::string(value.trim().to_owned()));
    let tags = (!tags.is_empty())
        .then(|| Json::Array(tags.iter().map(|tag| Json::string(tag.clone())).collect()));
    set_about_members(
        root,
        key,
        &[
            ("title", text(title)),
            ("summary", text(summary)),
            ("tags", tags),
        ],
    )
}

const ABOUT_ORDER: [&str; 5] = ["title", "summary", "tags", "meta", "features"];

fn set_about_members(
    root: &Path,
    key: &str,
    values: &[(&str, Option<crate::serialize::json::Json>)],
) -> Result<std::path::PathBuf, LayoutError> {
    use crate::serialize::json::{Json, parse, print, syntax::Member};
    let file = scene_root_file(root, key);
    let text = asterune_platform::fs::read_to_string(&file)
        .map_err(|error| LayoutError::Layout(format!("{}: {error}", file.display())))?;
    let mut json = parse(&text).map_err(|problem| {
        LayoutError::Layout(format!(
            "{}: line {}: {}",
            file.display(),
            problem.line,
            problem.message
        ))
    })?;
    let Json::Object(members) = &mut json else {
        return Err(LayoutError::Layout(format!(
            "{}: a scene is an object",
            file.display()
        )));
    };
    let index = match members.iter().position(|member| member.key == "about") {
        Some(index) => index,
        None => {
            members.push(Member {
                key: "about".into(),
                value: Json::object(),
                line: 0,
            });
            members.len() - 1
        }
    };
    let Json::Object(about) = &mut members[index].value else {
        return Err(LayoutError::Layout(format!(
            "{}: \"about\" is an object",
            file.display()
        )));
    };
    for (name, value) in values {
        about.retain(|member| member.key != *name);
        if let Some(value) = value {
            let rank = |key: &str| {
                ABOUT_ORDER
                    .iter()
                    .position(|known| *known == key)
                    .unwrap_or(ABOUT_ORDER.len())
            };
            let at = about
                .iter()
                .position(|member| rank(&member.key) > rank(name))
                .unwrap_or(about.len());
            about.insert(
                at,
                Member {
                    key: (*name).into(),
                    value: value.clone(),
                    line: 0,
                },
            );
        }
    }
    if about.is_empty() {
        members.remove(index);
    }
    asterune_fs::atomic::write(&file, print(&json).as_bytes())
        .map_err(|error| LayoutError::Layout(format!("{}: {error}", file.display())))?;
    Ok(file)
}

fn create_scene_with(
    root: &Path,
    project_id: &str,
    key: &str,
    about: crate::scene::SceneAbout,
) -> Result<std::path::PathBuf, LayoutError> {
    use crate::instance::{ClassId, InstanceComponent};
    if !crate::scene::is_scene_key(key) {
        return Err(LayoutError::Layout(format!("'{key}' is not a scene key")));
    }
    let directory = root.join(SCENES_DIRECTORY).join(key);
    let file = directory.with_file_name(format!("{}.json", crate::scene::root_name(key)));
    if asterune_platform::fs::exists(&directory) || asterune_platform::fs::exists(&file) {
        return Err(LayoutError::Layout(format!(
            "the project already has a scene '{key}'"
        )));
    }
    let mut arena = crate::project::new_place_arena(crate::datamodel::RuntimeContext::Studio);
    let data_model = arena
        .iter()
        .find(|node| node.parent.is_none())
        .map(|node| node.id)
        .ok_or_else(|| LayoutError::Layout("a new world has no DataModel".into()))?;
    let world = arena
        .find_first_child_of_class(data_model, ClassId::World, false)
        .ok_or_else(|| LayoutError::Layout("a new world has no World".into()))?;
    let scene_root = arena.allocate(
        ClassId::Folder,
        crate::scene::root_name(key),
        InstanceComponent::None,
    );
    let root_uid = crate::serialize::json::derived_id(project_id, key, "");
    arena
        .set_parent(scene_root, Some(world))
        .map_err(|error| LayoutError::World(format!("{error:?}")))?;
    let _ = arena.set_unique_id(scene_root, Some(root_uid));
    let files = super::SceneFiles {
        project_id: project_id.to_owned(),
        key: key.to_owned(),
        directory_scene: true,
        root_uid: Some(root_uid),
        about,
        ..super::SceneFiles::default()
    };
    super::write_scene(root, &files, &mut arena, false)?;
    Ok(directory)
}
