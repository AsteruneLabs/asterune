use std::path::Path;

use super::manifest::PackageName;
use super::{PackageError, project_requirements, resolve_project, write_requirements};

pub fn set_off(root: &Path, name: &PackageName, path: &str, off: bool) -> Result<(), PackageError> {
    let path = path.trim_matches('/');
    let mut requirements = project_requirements(root)?;
    let dependency = requirements.get_mut(name).ok_or_else(|| {
        PackageError::new(format!(
            "the project does not list {name}: add it to change what of it runs"
        ))
    })?;
    if off {
        let resolution = resolve_project(root)?;
        let package = resolution
            .get(name)
            .ok_or_else(|| PackageError::new(format!("{name} is not resolved")))?;
        let found = [
            String::new(),
            ".astra".into(),
            ".server.astra".into(),
            ".client.astra".into(),
            ".script.astra".into(),
        ]
        .iter()
        .any(|extension| {
            asterune_platform::fs::exists(package.root.join(format!("{path}{extension}")))
        });
        if path.split('/').count() < 2 || !found {
            return Err(PackageError::new(format!("{name} has no script '{path}'")));
        }
    }
    dependency.off.retain(|piece| piece != path);
    if off {
        dependency.off.push(path.to_owned());
        dependency.off.sort();
    }
    write_requirements(root, &requirements)
}

pub fn known_features(root: &Path) -> Result<Vec<String>, PackageError> {
    let resolution = resolve_project(root)?;
    Ok(resolution
        .packages
        .iter()
        .flat_map(|package| {
            package
                .manifest
                .features
                .keys()
                .map(move |feature| format!("{}:{feature}", package.manifest.name))
        })
        .collect())
}

fn layout(error: crate::layout::LayoutError) -> PackageError {
    PackageError::new(error.to_string())
}

fn toggled(mut list: Vec<String>, key: &str, on: bool) -> Vec<String> {
    list.retain(|feature| feature != key);
    if on {
        list.push(key.to_owned());
    }
    list
}

pub fn set_feature(
    root: &Path,
    key: &str,
    on: bool,
    scene: Option<&str>,
) -> Result<(), PackageError> {
    if on && !known_features(root)?.iter().any(|known| known == key) {
        return Err(PackageError::new(format!(
            "no package of the project offers the feature '{key}'"
        )));
    }
    let Some(scene) = scene else {
        let mut value = crate::layout::manifest::read_value(root).map_err(layout)?;
        let list: Vec<String> = value
            .get("features")
            .and_then(serde_json::Value::as_array)
            .map(|list| {
                list.iter()
                    .filter_map(serde_json::Value::as_str)
                    .map(str::to_owned)
                    .collect()
            })
            .unwrap_or_default();
        let list = toggled(list, key, on);
        let object = value
            .as_object_mut()
            .ok_or_else(|| PackageError::new("asterune.json is not an object"))?;
        if list.is_empty() {
            object.remove("features");
        } else {
            object.insert("features".into(), serde_json::json!(list));
        }
        let path = root.join(crate::layout::MANIFEST_FILE);
        return asterune_platform::fs::write(&path, crate::layout::manifest::manifest_text(&value))
            .map_err(|error| PackageError::new(format!("{}: {error}", path.display())));
    };
    let file = crate::layout::scene_root_file(root, scene);
    let text = asterune_platform::fs::read_to_string(&file)
        .map_err(|_| PackageError::new(format!("the project has no scene '{scene}'")))?;
    let json: serde_json::Value = serde_json::from_str(&text)
        .map_err(|error| PackageError::new(format!("{}: {error}", file.display())))?;
    let list: Vec<String> = json
        .pointer("/about/features")
        .and_then(serde_json::Value::as_array)
        .map(|list| {
            list.iter()
                .filter_map(serde_json::Value::as_str)
                .map(str::to_owned)
                .collect()
        })
        .unwrap_or_default();
    crate::layout::set_scene_features(root, scene, &toggled(list, key, on)).map_err(layout)?;
    Ok(())
}
