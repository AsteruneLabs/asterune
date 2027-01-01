use anyhow::Result;
use asterune_game_core::game::{self, BundleScene, GameBundle};
use asterune_game_core::instance::InstanceArena;
use asterune_game_core::scripting::compiled::{CompileFailure, ShippingCompiler};
use asterune_game_core::serialize::save_astx;
use asterune_player_meta::player::PLACE_FILE;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Protection {
    pub compile: Option<bool>,
    pub strip_server: bool,
}

impl Protection {
    pub fn changes_anything(&self) -> bool {
        self.compile.is_some() || self.strip_server
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ProtectionStamp {
    pub compiled_scripts: usize,
    pub source_bytes: usize,
    pub bytecode_bytes: usize,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub names_kept: bool,
    #[serde(default, skip_serializing_if = "is_zero")]
    pub server_instances_removed: usize,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sealed_with: Option<String>,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub player_locked: bool,
    #[serde(default, skip_serializing_if = "is_zero")]
    pub materials_baked: usize,
}

fn is_zero(value: &usize) -> bool {
    *value == 0
}

pub struct Applied {
    pub bytes: Vec<u8>,
    pub stamp: ProtectionStamp,
    pub failures: Vec<CompileFailure>,
}

pub fn apply(game_file: &str, game_bytes: &[u8], protection: Protection) -> Result<Applied> {
    let mut stamp = ProtectionStamp::default();
    if !protection.changes_anything() {
        return Ok(Applied {
            bytes: game_bytes.to_vec(),
            stamp,
            failures: Vec::new(),
        });
    }
    let places = super::shipped_scenes(game_file, game_bytes)?;
    let compiler = protection.compile.map(ShippingCompiler::new).transpose()?;
    stamp.names_kept = protection.compile == Some(true);
    let mut failures = Vec::new();
    let protect = |arena: &mut InstanceArena, owner: &str| {
        if protection.strip_server {
            stamp.server_instances_removed += game::strip_server_code(arena);
        }
        if let Some(compiler) = &compiler {
            let report = compiler.compile_arena(arena);
            stamp.compiled_scripts += report.compiled;
            stamp.source_bytes += report.source_bytes;
            stamp.bytecode_bytes += report.bytecode_bytes;
            failures.extend(report.failures.into_iter().map(|failure| CompileFailure {
                script: if owner.is_empty() {
                    failure.script
                } else {
                    format!("{owner}: {}", failure.script)
                },
                error: failure.error,
            }));
        }
    };
    let bytes = transform(game_file, game_bytes, places, protect)?;
    Ok(Applied {
        bytes,
        stamp,
        failures,
    })
}

pub fn script_hashes(game_file: &str, game_bytes: &[u8]) -> Result<Vec<String>> {
    use asterune_game_core::capabilities::script_hash;
    use asterune_game_core::instance::InstanceComponent;
    let mut hashes = std::collections::BTreeSet::new();
    let mut collect = |arena: &InstanceArena| {
        for node in arena.iter() {
            if let InstanceComponent::Script(script) = &node.component {
                hashes.insert(script_hash(script.source.as_bytes()));
            }
        }
    };
    for (_, arena) in super::shipped_scenes(game_file, game_bytes)? {
        collect(&arena);
    }
    if game_file != PLACE_FILE {
        let bundle = game::load_bundle(game_bytes).map_err(|error| anyhow::anyhow!("{error}"))?;
        for package in &bundle.packages {
            let astx = std::iter::once(&package.astx)
                .chain(package.features.iter().map(|feature| &feature.astx));
            for astx in astx {
                let arena = asterune_game_core::serialize::load_astx(astx)
                    .map_err(|error| anyhow::anyhow!("package {}: {error:?}", package.name))?;
                collect(&arena);
            }
        }
    }
    Ok(hashes.into_iter().collect())
}

pub(super) fn transform(
    game_file: &str,
    game_bytes: &[u8],
    places: Vec<(String, InstanceArena)>,
    mut change: impl FnMut(&mut InstanceArena, &str),
) -> Result<Vec<u8>> {
    let mut transformed = Vec::with_capacity(places.len());
    for (key, mut arena) in places {
        change(&mut arena, &key);
        transformed.push(save_astx(&arena)?);
    }
    if game_file == PLACE_FILE {
        return Ok(transformed.pop().unwrap_or_default());
    }
    let bundle = game::load_bundle(game_bytes).map_err(|error| anyhow::anyhow!("{error}"))?;
    anyhow::ensure!(
        bundle.scenes.len() == transformed.len(),
        "the game's places changed while it was being exported"
    );
    let mut packages = bundle.packages;
    for package in &mut packages {
        let mut arena = asterune_game_core::serialize::load_astx(&package.astx)
            .map_err(|error| anyhow::anyhow!("package {}: {error:?}", package.name))?;
        change(&mut arena, &package.name);
        package.astx = save_astx(&arena)?;
        for feature in &mut package.features {
            let owner = format!("{}:{}", package.name, feature.name);
            let mut arena = asterune_game_core::serialize::load_astx(&feature.astx)
                .map_err(|error| anyhow::anyhow!("feature {owner}: {error:?}"))?;
            change(&mut arena, &owner);
            feature.astx = save_astx(&arena)?;
        }
    }
    Ok(game::save_bundle(&GameBundle {
        manifest: bundle.manifest,
        additive: Vec::new(),
        settings: bundle.settings,
        input: bundle.input,
        packages,
        scenes: bundle
            .scenes
            .into_iter()
            .zip(transformed)
            .map(|(place, astx)| BundleScene::packed(place.entry, astx))
            .collect(),
    }))
}

#[cfg(test)]
mod tests {
    use super::*;
    use asterune_game_core::instance::{ClassId, InstanceArena, InstanceComponent};
    use asterune_game_core::serialize::load_astx;

    fn scene_with_scripts() -> InstanceArena {
        let model = asterune_game_core::datamodel::DataModel::new(
            asterune_game_core::datamodel::RuntimeContext::Server,
        );
        let mut arena = model.instances;
        let server = arena
            .find_first_child_of_class(model.root, ClassId::Server, false)
            .unwrap();
        let script = asterune_game_core::instance::ScriptComponent {
            source: "local secret = 'treasure'\nprint(secret)\n".to_owned(),
            ..Default::default()
        };
        let main = arena.allocate(ClassId::Script, "Main", InstanceComponent::Script(script));
        arena.set_parent(main, Some(server)).unwrap();
        arena
    }

    fn sources(arena: &InstanceArena) -> Vec<String> {
        arena
            .iter()
            .filter_map(|node| match &node.component {
                InstanceComponent::Script(script) => Some(script.source.clone()),
                _ => None,
            })
            .collect()
    }

    #[test]
    fn export_compiles_scripts_and_excludes_server_code() {
        let arena = scene_with_scripts();
        let bytes = save_astx(&arena).unwrap();

        let compiled = apply(
            PLACE_FILE,
            &bytes,
            Protection {
                compile: Some(false),
                strip_server: false,
            },
        )
        .unwrap();
        assert!(compiled.failures.is_empty());
        assert_eq!(compiled.stamp.compiled_scripts, 1);
        let shipped = load_astx(&compiled.bytes).unwrap();
        assert!(sources(&shipped).iter().all(|source| {
            asterune_game_core::scripting::compiled::is_compiled(source)
                && !source.contains("treasure")
        }));

        let client = apply(
            PLACE_FILE,
            &bytes,
            Protection {
                compile: None,
                strip_server: true,
            },
        )
        .unwrap();
        assert!(client.stamp.server_instances_removed >= 1);
        assert!(sources(&load_astx(&client.bytes).unwrap()).is_empty());

        let untouched = apply(PLACE_FILE, &bytes, Protection::default()).unwrap();
        assert_eq!(untouched.bytes, bytes);
    }

    #[test]
    fn export_protects_package_feature_code() {
        let place = save_astx(&scene_with_scripts()).unwrap();
        let entry = game::SceneEntry {
            key: "main".into(),
            id: 1,
            title: "Main".into(),
            summary: String::new(),
            tags: Vec::new(),
            meta: serde_json::json!({}),
            features: None,
            root_class: "Folder".into(),
        };
        let bundle = GameBundle {
            manifest: game::GameManifest {
                name: "Game".into(),
                description: String::new(),
                project_id: "p".into(),
                start: "main".into(),
                scenes: vec![entry.clone()],
                features: Vec::new(),
            },
            scenes: vec![BundleScene::packed(entry, place.clone())],
            additive: Vec::new(),
            settings: Default::default(),
            input: Vec::new(),
            packages: vec![game::BundlePackage {
                name: "@me/kit".into(),
                version: "1.0.0".into(),
                permissions: Vec::new(),
                settings: serde_json::json!({}),
                astx: save_astx(&InstanceArena::default()).unwrap(),
                features: vec![game::BundleFeature {
                    name: "spawn".into(),
                    ui: Vec::new(),
                    slots: Vec::new(),
                    astx: place,
                }],
                native: Vec::new(),
                off: Vec::new(),
            }],
        };
        let bytes = game::save_bundle(&bundle);
        let file = "game.asterune";
        let client = apply(
            file,
            &bytes,
            Protection {
                compile: Some(false),
                strip_server: true,
            },
        )
        .unwrap();
        let shipped = game::load_bundle(&client.bytes).unwrap();
        let feature = load_astx(&shipped.packages[0].features[0].astx).unwrap();
        assert!(
            sources(&feature).is_empty(),
            "the feature's server script stays home"
        );

        let compiled = apply(
            file,
            &bytes,
            Protection {
                compile: Some(false),
                strip_server: false,
            },
        )
        .unwrap();
        let shipped = game::load_bundle(&compiled.bytes).unwrap();
        let feature = load_astx(&shipped.packages[0].features[0].astx).unwrap();
        assert!(sources(&feature).iter().all(|source| {
            asterune_game_core::scripting::compiled::is_compiled(source)
                && !source.contains("treasure")
        }));
    }
}
