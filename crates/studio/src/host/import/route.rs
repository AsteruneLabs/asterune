use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use asterune_game_core::assets::AssetKind;
use serde_json::{Value, json};

use crate::library;

use super::INSTANCE_EXTENSION;

pub(in crate::host) const MODEL_PARTS: [&str; 2] = ["bin", "mtl"];

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(in crate::host) enum Route {
    Model,
    Instances,
    Asset(AssetKind),
    Plugin,
    Unsupported,
}

fn extension(path: &Path) -> String {
    path.extension()
        .map(|extension| extension.to_string_lossy().to_ascii_lowercase())
        .unwrap_or_default()
}

pub(in crate::host) fn route_of(path: &Path, claims: &[String]) -> Route {
    let extension = extension(path);
    if extension == INSTANCE_EXTENSION {
        return Route::Instances;
    }
    if asterune_mesh_import::detect(path).is_some() {
        return Route::Model;
    }
    if let Some(kind) = library::kind_of(path).filter(|kind| *kind != AssetKind::Material) {
        return Route::Asset(kind);
    }
    if claims
        .iter()
        .any(|claim| claim.eq_ignore_ascii_case(&extension))
    {
        return Route::Plugin;
    }
    Route::Unsupported
}

#[derive(Debug)]
pub(in crate::host) struct Group {
    pub id: String,
    pub kind: &'static str,
    pub name: String,
    pub files: Vec<PathBuf>,
}

fn file_name(path: &Path) -> String {
    path.file_name()
        .map(|name| name.to_string_lossy().into_owned())
        .unwrap_or_else(|| path.display().to_string())
}

fn single(prefix: &str, kind: &'static str, path: &Path) -> Group {
    Group {
        id: format!("{prefix}:{}", path.display()),
        kind,
        name: file_name(path),
        files: vec![path.to_path_buf()],
    }
}

fn material_sets(images: &[PathBuf]) -> Vec<(String, Vec<PathBuf>)> {
    let mut sets: BTreeMap<String, Vec<(&'static str, PathBuf)>> = BTreeMap::new();
    for image in images {
        if let Some((role, stem)) = library::map_set_stem(image) {
            sets.entry(stem).or_default().push((role, image.clone()));
        }
    }
    sets.into_iter()
        .filter(|(_, maps)| {
            let mut roles: Vec<&str> = maps.iter().map(|(role, _)| *role).collect();
            roles.sort_unstable();
            roles.dedup();
            roles.len() >= 2 && roles.contains(&"color")
        })
        .map(|(stem, maps)| (stem, maps.into_iter().map(|(_, path)| path).collect()))
        .collect()
}

pub(in crate::host) fn route(paths: &[PathBuf], claims: &[String]) -> Vec<Group> {
    let mut seen = std::collections::HashSet::new();
    let paths: Vec<&PathBuf> = paths.iter().filter(|path| seen.insert(*path)).collect();
    let routed: Vec<(&PathBuf, Route)> = paths
        .iter()
        .map(|path| (*path, route_of(path, claims)))
        .collect();
    let of = |wanted: fn(Route) -> bool| -> Vec<PathBuf> {
        routed
            .iter()
            .filter(|(_, route)| wanted(*route))
            .map(|(path, _)| (*path).clone())
            .collect()
    };
    let mut groups = Vec::new();
    let models = of(|route| route == Route::Model);
    for path in &models {
        groups.push(single("model", "model", path));
    }
    for path in of(|route| route == Route::Instances) {
        groups.push(single("instances", "instances", &path));
    }
    let images = of(|route| route == Route::Asset(AssetKind::Image));
    let sets = material_sets(&images);
    let in_a_set: std::collections::HashSet<&PathBuf> =
        sets.iter().flat_map(|(_, maps)| maps.iter()).collect();
    for (stem, maps) in &sets {
        let name = if stem.is_empty() {
            "Material".to_owned()
        } else {
            stem.split('_')
                .map(|word| {
                    let mut letters = word.chars();
                    letters
                        .next()
                        .map(|first| first.to_uppercase().chain(letters).collect::<String>())
                        .unwrap_or_default()
                })
                .collect::<Vec<_>>()
                .join(" ")
        };
        groups.push(Group {
            id: format!("material:{stem}"),
            kind: "material",
            name,
            files: maps.clone(),
        });
    }
    let loose: Vec<PathBuf> = routed
        .iter()
        .filter(|(path, route)| matches!(route, Route::Asset(_)) && !in_a_set.contains(path))
        .map(|(path, _)| (*path).clone())
        .collect();
    if !loose.is_empty() {
        groups.push(Group {
            id: "assets".to_owned(),
            kind: "assets",
            name: String::new(),
            files: loose,
        });
    }
    for path in of(|route| route == Route::Plugin) {
        groups.push(single("plugin", "plugin", &path));
    }
    let mut unread = of(|route| route == Route::Unsupported);
    unread.retain(|path| {
        let beside_a_model = || models.iter().any(|model| model.parent() == path.parent());
        !(MODEL_PARTS.contains(&extension(path).as_str()) && beside_a_model())
    });
    if !unread.is_empty() {
        groups.push(Group {
            id: "unsupported".to_owned(),
            kind: "unsupported",
            name: String::new(),
            files: unread,
        });
    }
    groups
}

fn describe_file(path: &Path, claims: &[String]) -> Value {
    json!({
        "path": path.display().to_string(),
        "name": file_name(path),
        "extension": extension(path),
        "bytes": asterune_platform::fs::metadata(path).map(|meta| meta.len()).unwrap_or(0),
        "kind": match route_of(path, claims) {
            Route::Asset(kind) => json!(kind),
            Route::Model => json!("model"),
            Route::Instances => json!("instances"),
            Route::Plugin => json!("plugin"),
            Route::Unsupported => Value::Null,
        },
    })
}

pub(in crate::host) fn describe(groups: &[Group], claims: &[String]) -> Value {
    json!({
        "groups": groups
            .iter()
            .map(|group| json!({
                "id": group.id,
                "kind": group.kind,
                "name": group.name,
                "files": group
                    .files
                    .iter()
                    .map(|path| describe_file(path, claims))
                    .collect::<Vec<_>>(),
            }))
            .collect::<Vec<_>>(),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn paths(names: &[&str]) -> Vec<PathBuf> {
        names
            .iter()
            .map(|name| PathBuf::from(format!("/in/{name}")))
            .collect()
    }

    fn kinds(groups: &[Group]) -> Vec<(&str, usize)> {
        groups
            .iter()
            .map(|group| (group.kind, group.files.len()))
            .collect()
    }

    #[test]
    fn import_routes_files_by_type() {
        let claims = vec!["vox".to_owned()];
        assert_eq!(route_of(Path::new("a.glb"), &claims), Route::Model);
        assert_eq!(route_of(Path::new("a.FBX"), &claims), Route::Model);
        assert_eq!(route_of(Path::new("a.astx"), &claims), Route::Instances);
        assert_eq!(
            route_of(Path::new("a.png"), &claims),
            Route::Asset(AssetKind::Image)
        );
        assert_eq!(
            route_of(Path::new("a.ogg"), &claims),
            Route::Asset(AssetKind::Audio)
        );
        assert_eq!(
            route_of(Path::new("a.ttf"), &claims),
            Route::Asset(AssetKind::Font)
        );
        assert_eq!(
            route_of(Path::new("a.ies"), &claims),
            Route::Asset(AssetKind::LightProfile)
        );
        assert_eq!(
            route_of(Path::new("a.cube"), &claims),
            Route::Asset(AssetKind::ColorGrade)
        );
        assert_eq!(
            route_of(Path::new("a.KTX2"), &claims),
            Route::Asset(AssetKind::VolumeTexture)
        );
        assert_eq!(route_of(Path::new("a.VOX"), &claims), Route::Plugin);
        assert_eq!(route_of(Path::new("a.txt"), &claims), Route::Unsupported);
    }

    #[test]
    fn mixed_selection_groups_import_settings() {
        let picked = paths(&[
            "readme.txt",
            "door.ogg",
            "Bistro.fbx",
            "brick_albedo.png",
            "brick_normal_gl.png",
            "brick_roughness_4k.png",
            "logo.png",
            "chair.astx",
            "tree.glb",
            "castle.vox",
        ]);
        let groups = route(&picked, &["vox".to_owned()]);
        assert_eq!(
            kinds(&groups),
            vec![
                ("model", 1),
                ("model", 1),
                ("instances", 1),
                ("material", 3),
                ("assets", 2),
                ("plugin", 1),
                ("unsupported", 1),
            ]
        );
        assert_eq!(groups[3].name, "Brick");
        assert_eq!(groups[3].id, "material:brick");
        assert_eq!(
            groups[4].files,
            paths(&["door.ogg", "logo.png"]),
            "the rest of the library files share a row, in picked order"
        );
    }

    #[test]
    fn model_parts_require_base_model() {
        let with_model = route(&paths(&["lamp.gltf", "lamp.bin", "lamp.mtl"]), &[]);
        assert_eq!(kinds(&with_model), vec![("model", 1)]);
        let elsewhere = route(&paths(&["lamp.gltf", "other/lamp.bin"]), &[]);
        assert_eq!(kinds(&elsewhere), vec![("model", 1), ("unsupported", 1)]);
        let alone = route(&paths(&["lamp.bin"]), &[]);
        assert_eq!(kinds(&alone), vec![("unsupported", 1)]);
    }

    #[test]
    fn map_sets_need_colour_map_and_another_role() {
        let lone = route(&paths(&["wall_normal.png"]), &[]);
        assert_eq!(
            kinds(&lone),
            vec![("assets", 1)],
            "one map is just an image"
        );
        let no_colour = route(&paths(&["wall_normal.png", "wall_rough.png"]), &[]);
        assert_eq!(kinds(&no_colour), vec![("assets", 2)]);
        let two = route(
            &paths(&[
                "Wood_Color.jpg",
                "wood-normal.jpg",
                "Metal Plate BaseColor.png",
                "metal_plate_metallic.png",
                "metal_plate_ao.png",
            ]),
            &[],
        );
        assert_eq!(
            kinds(&two),
            vec![("material", 3), ("material", 2)],
            "the role is the last word that says one, so a metal plate's colour map is not a metalness map"
        );
        assert_eq!(two[0].name, "Metal Plate");
        assert_eq!(two[1].name, "Wood");
    }

    #[test]
    fn rerouting_preserves_ids_and_deduplicates() {
        let first = route(&paths(&["a.glb", "x.png"]), &[]);
        let again = route(&paths(&["a.glb", "x.png", "a.glb", "y.png"]), &[]);
        assert_eq!(first[0].id, again[0].id);
        assert_eq!(first[1].id, again[1].id);
        assert_eq!(kinds(&again), vec![("model", 1), ("assets", 2)]);
    }
}
