use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use crate::{atomic_file, settings};

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ExportPreferences {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub directory: Option<PathBuf>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub targets: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub profile: Option<String>,
    #[serde(default)]
    pub open_folder: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub build_profile: Option<String>,
    #[serde(
        default,
        skip_serializing_if = "crate::export::profiles::Overrides::is_empty"
    )]
    pub options: crate::export::profiles::Overrides,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ProjectState {
    #[serde(default)]
    pub export: ExportPreferences,
}

fn key(project_id: &str, root: &Path) -> String {
    let project_id = project_id.trim();
    if !project_id.is_empty() {
        return format!("project:{project_id}");
    }
    path_key(root)
}

fn path_key(root: &Path) -> String {
    asterune_fs::canonicalize(root)
        .unwrap_or_else(|_| root.to_path_buf())
        .to_string_lossy()
        .into_owned()
}

fn path() -> Option<PathBuf> {
    if let Some(pinned) = asterune_env::STUDIO_WORKSPACE_PATH.os() {
        let path = PathBuf::from(pinned);
        return (!path.as_os_str().is_empty()).then_some(path);
    }
    if cfg!(any(test, feature = "test-support")) {
        return None;
    }
    Some(settings::location()?.with_file_name("workspace.json"))
}

fn state_at(file: Option<PathBuf>, project_id: &str, root: &Path) -> ProjectState {
    let store = atomic_file::read_json_object(file);
    store
        .get(&key(project_id, root))
        .or_else(|| store.get(&path_key(root)))
        .cloned()
        .and_then(|value| serde_json::from_value(value).ok())
        .unwrap_or_default()
}

fn store_at(file: Option<PathBuf>, project_id: &str, root: &Path, state: &ProjectState) {
    let Some(file) = file else {
        return;
    };
    let mut store = atomic_file::read_json_object(Some(file.clone()));
    let Ok(value) = serde_json::to_value(state) else {
        return;
    };
    let key = key(project_id, root);
    if key != path_key(root) {
        store.remove(&path_key(root));
    }
    store.insert(key, value);
    atomic_file::write_json_object(Some(file), &store);
}

pub fn project_state(project_id: &str, root: &Path) -> ProjectState {
    state_at(path(), project_id, root)
}

pub fn set_project_state(project_id: &str, root: &Path, state: &ProjectState) {
    store_at(path(), project_id, root, state);
}

#[cfg(test)]
mod tests {
    use super::*;

    fn scratch(tag: &str) -> PathBuf {
        asterune_testkit::scratch_path(&format!("studio-workspace-{tag}")).with_extension("json")
    }

    #[test]
    fn export_preferences_per_project() {
        let file = scratch("per-project");
        let one = asterune_platform::fs::temp_dir().join("asterune-workspace-one");
        let two = asterune_platform::fs::temp_dir().join("asterune-workspace-two");

        assert_eq!(
            state_at(Some(file.clone()), "project-one", &one),
            ProjectState::default(),
            "nothing is remembered yet"
        );

        let mut state = ProjectState::default();
        state.export.directory = Some(PathBuf::from("/home/somebody/Builds/Tower"));
        state.export.targets = vec!["linux-x86_64".into(), "windows-x86_64".into()];
        state.export.profile = Some("release".into());
        state.export.open_folder = true;
        store_at(Some(file.clone()), "project-one", &one, &state);

        assert_eq!(state_at(Some(file.clone()), "project-one", &one), state);
        assert_eq!(
            state_at(Some(file.clone()), "project-two", &two),
            ProjectState::default(),
            "another project got the first one's folder"
        );

        let mut other = ProjectState::default();
        other.export.directory = Some(PathBuf::from("/home/somebody/Builds/Cold"));
        store_at(Some(file.clone()), "project-two", &two, &other);
        assert_eq!(state_at(Some(file.clone()), "project-one", &one), state);
        assert_eq!(state_at(Some(file.clone()), "project-two", &two), other);

        let moved = asterune_platform::fs::temp_dir().join("asterune-workspace-one-moved");
        assert_eq!(state_at(Some(file.clone()), "project-one", &moved), state);

        let legacy = scratch("legacy");
        let root = asterune_platform::fs::temp_dir().join("asterune-workspace-legacy");
        let mut store = serde_json::Map::new();
        store.insert(path_key(&root), serde_json::to_value(&other).unwrap());
        crate::atomic_file::write_json_object(Some(legacy.clone()), &store);
        assert_eq!(
            state_at(Some(legacy.clone()), "project-three", &root),
            other
        );
        store_at(Some(legacy.clone()), "project-three", &root, &other);
        let after = crate::atomic_file::read_json_object(Some(legacy.clone()));
        assert!(after.contains_key("project:project-three"));
        assert!(
            !after.contains_key(&path_key(&root)),
            "the path-keyed entry is not left behind"
        );
        let _ = asterune_platform::fs::remove_file(legacy);

        asterune_platform::fs::write(&file, "{ not json").unwrap();
        assert_eq!(
            state_at(Some(file.clone()), "project-one", &one),
            ProjectState::default()
        );
        let _ = asterune_platform::fs::remove_file(file);
    }
}
