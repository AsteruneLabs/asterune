use std::collections::BTreeMap;
use std::path::Path;

use super::{LayoutError, SCENES_DIRECTORY, io};
use crate::packages::{self, Dependency, PackageName, Source};

pub struct Template {
    pub id: &'static str,
    manifest: &'static str,
    pub files: &'static [(&'static str, &'static str)],
}

macro_rules! template {
    ($id:literal, [$($file:literal),* $(,)?]) => {
        Template {
            id: $id,
            manifest: include_str!(concat!("../../../../engine/templates/", $id, "/template.json")),
            files: &[$((
                $file,
                include_str!(concat!("../../../../engine/templates/", $id, "/scene/", $file)),
            )),*],
        }
    };
}

pub const TEMPLATES: &[Template] = &[
    template!(
        "baseplate",
        [
            "Baseplate.json",
            "Spawn.json",
            "Fall.json",
            "CharacterCamera.json"
        ]
    ),
    template!(
        "first-person",
        [
            "Baseplate.json",
            "Spawn.json",
            "Fall.json",
            "CharacterCamera.json"
        ]
    ),
    template!(
        "vr",
        [
            "Baseplate.json",
            "Spawn.json",
            "Fall.json",
            "CharacterCamera.json"
        ]
    ),
    template!("empty", []),
];

pub fn find(id: &str) -> Option<&'static Template> {
    TEMPLATES.iter().find(|template| template.id == id)
}

impl Template {
    pub fn packages(&self) -> Vec<String> {
        let manifest: serde_json::Value =
            serde_json::from_str(self.manifest).expect("a template's template.json is JSON");
        manifest["packages"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(|name| name.as_str().map(str::to_owned))
            .collect()
    }

    pub fn apply(&self, root: &Path, scene_key: &str) -> Result<(), LayoutError> {
        let directory = root.join(SCENES_DIRECTORY).join(scene_key);
        for (name, text) in self.files {
            let path = directory.join(name);
            asterune_fs::atomic::write(&path, text.as_bytes()).map_err(io(&path))?;
        }
        let names = self.packages();
        if names.is_empty() {
            return Ok(());
        }
        let failed = |error: packages::PackageError| LayoutError::Manifest(error.to_string());
        let mut requirements: BTreeMap<PackageName, Dependency> =
            packages::project_requirements(root).map_err(failed)?;
        for name in names {
            let name = PackageName::parse(&name).map_err(failed)?;
            let range = packages::bundled_caret(&name).map_err(failed)?;
            requirements.insert(
                name,
                Dependency {
                    source: Source::Bundled,
                    range: Some(range),
                    off: Vec::new(),
                },
            );
        }
        packages::write_requirements(root, &requirements).map_err(failed)?;
        packages::update_project(root, None).map_err(failed)?;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn made(template: &str) -> (std::path::PathBuf, crate::world::World) {
        let root = asterune_testkit::scratch_path(&format!("template-{template}"));
        let _ = asterune_platform::fs::remove_dir_all(&root);
        super::super::manifest::create_project(
            &root,
            "Made",
            serde_json::json!({ "format": 1, "language": "astra", "preset": "full" }),
            serde_json::json!({}),
            "main",
            "Main",
        )
        .unwrap();
        find(template).unwrap().apply(&root, "main").unwrap();
        let (world, _) = super::super::read_scene_world(&root, "main").unwrap();
        (root, world)
    }

    fn named(world: &crate::world::World, name: &str) -> Option<crate::instance::InstanceId> {
        world
            .instances()
            .find_first_child(world.world_root_id(), name, true)
    }

    #[test]
    fn project_templates_load_declared_features() {
        for template in TEMPLATES {
            let (root, world) = made(template.id);
            let manifest: serde_json::Value = serde_json::from_str(
                &asterune_platform::fs::read_to_string(root.join("asterune.json")).unwrap(),
            )
            .unwrap();
            let listed: Vec<String> = manifest["packages"]
                .as_object()
                .map(|packages| packages.keys().cloned().collect())
                .unwrap_or_default();
            assert_eq!(listed, template.packages(), "{}", template.id);
            assert_eq!(
                root.join("asterune.lock").exists(),
                !listed.is_empty(),
                "{}",
                template.id
            );
            let carriers = |component: &str| {
                let arena = world.instances();
                let named = |id| {
                    arena
                        .orphan_components_of(id)
                        .iter()
                        .any(|c| c == component)
                };
                arena.iter().filter(|node| named(node.id)).count()
            };
            let (spawns, falls) = (carriers("SpawnPoint"), carriers("KillVolume"));
            if template.id == "empty" {
                assert_eq!((spawns, falls), (0, 0));
                assert!(named(&world, "CharacterCamera").is_none());
                continue;
            }
            assert!(
                listed.iter().any(|name| name == "@asterune/character"),
                "{}",
                template.id
            );
            assert_eq!((spawns, falls), (1, 1), "{}", template.id);
            assert!(named(&world, "Baseplate").is_some(), "{}", template.id);
            let camera = named(&world, "CharacterCamera").expect("the camera, in the Explorer");
            let orbit = world
                .object(camera)
                .and_then(|object| object.orbit())
                .expect("an Orbit");
            assert_eq!(
                orbit.max_distance == 0.0,
                template.id == "first-person",
                "{}",
                template.id
            );
        }
        assert_eq!(
            find("vr").unwrap().packages(),
            ["@asterune/character", "@asterune/vr"]
        );
    }
}
