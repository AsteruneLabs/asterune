use std::collections::btree_map::Entry;
use std::collections::{HashMap, HashSet};
use std::path::Path;

use anyhow::{Result, anyhow, bail};
use asterune_game_core::instance::{ClassId, InstanceArena, InstanceId};
use asterune_game_core::{game, layout, scene, serialize};

pub fn write(
    root: &Path,
    place: Option<&str>,
    name: Option<&str>,
    mut arena: InstanceArena,
) -> Result<()> {
    if !root.join(layout::MANIFEST_FILE).exists() {
        let key = place.unwrap_or("main").to_owned();
        let title = name.map(str::to_owned).unwrap_or_else(|| {
            root.file_name()
                .map(|name| name.to_string_lossy().into_owned())
                .unwrap_or_else(|| "Game".to_owned())
        });
        let mut version = env!("CARGO_PKG_VERSION").split(['.', '-']);
        let sdk = format!(
            "{}.{}",
            version.next().unwrap_or("0"),
            version.next().unwrap_or("0")
        );
        let runtime =
            serde_json::json!({ "format": 1, "language": "astra", "preset": "full", "sdk": sdk });
        layout::manifest::create_project(
            root,
            &title,
            runtime,
            serde_json::json!({}),
            &key,
            &title,
        )
        .map_err(|error| anyhow!("{error}"))?;
    }
    let manifest = game::read_manifest(root).map_err(|error| anyhow!("{error}"))?;
    let key = place.map_or_else(|| manifest.start.clone(), str::to_owned);
    if manifest.scene(&key).is_none() {
        bail!(
            "{} has no place '{key}' (its places: {})",
            root.display(),
            manifest
                .scenes
                .iter()
                .map(|place| place.key.as_str())
                .collect::<Vec<_>>()
                .join(", ")
        );
    }
    let linked = unnumbered(&mut arena);
    let mut files = match layout::read_scene_world(root, &key) {
        Ok((world, files)) => {
            carry_ids(world.instances(), &mut arena);
            files
        }
        Err(_) => layout::SceneFiles {
            project_id: manifest.project_id.clone(),
            key: key.clone(),
            ..Default::default()
        },
    };
    for (id, _) in &linked {
        let Some(source) = arena
            .get(*id)
            .and_then(|node| Some(node.scene.as_deref()?.source.clone()))
        else {
            continue;
        };
        if let Entry::Vacant(place) = files.templates.entry(source) {
            if place.key().is_empty() {
                eprintln!(
                    "{:?} {:?}",
                    arena.full_name(*id),
                    arena.get(*id).map(|n| (n.class, n.scene.clone()))
                );
            }
            let template = layout::read_scene_template(root, place.key(), &Default::default())
                .map_err(|error| anyhow!("{error}"))?;
            place.insert(template);
        }
    }
    derive_ids(&mut arena, &manifest.project_id, &key);
    for (root, parts) in linked {
        let instance = arena.unique_id(root).unwrap_or_default();
        for (id, source) in parts {
            let _ = arena.set_unique_id(id, Some(scene::derive_id(instance, source)));
        }
    }
    let written =
        layout::write_scene(root, &files, &mut arena, true).map_err(|error| anyhow!("{error}"))?;
    asterune_game_core::blobs::flush_background();
    println!(
        "wrote place '{key}' of {} ({} files)",
        root.display(),
        written.files.len()
    );
    Ok(())
}

type Parts = Vec<(InstanceId, u64)>;

fn unnumbered(arena: &mut InstanceArena) -> Vec<(InstanceId, Parts)> {
    scene::instances(arena)
        .into_iter()
        .filter_map(|root| {
            let instance = arena.unique_id(root)?;
            let parts: Parts = arena
                .descendants(root)
                .into_iter()
                .filter_map(|id| Some((id, scene::source_id(instance, arena.unique_id(id)?))))
                .collect();
            for id in parts.iter().map(|(id, _)| *id).chain([root]) {
                let _ = arena.set_unique_id(id, None);
            }
            Some((root, parts))
        })
        .collect()
}

fn carry_ids(old: &InstanceArena, arena: &mut InstanceArena) {
    fn by_path(arena: &InstanceArena) -> HashMap<String, (ClassId, InstanceId)> {
        let mut out = HashMap::new();
        let Some(root) = arena
            .iter()
            .find(|node| node.parent.is_none() && node.class == ClassId::DataModel)
        else {
            return out;
        };
        let mut stack = vec![(root.id, String::new())];
        while let Some((id, path)) = stack.pop() {
            let children = arena.children(id);
            let mut seen: HashMap<&str, usize> = HashMap::new();
            for child in &children {
                if let Some(node) = arena.get(*child) {
                    *seen.entry(node.name.as_str()).or_default() += 1;
                }
            }
            for child in &children {
                let Some(node) = arena.get(*child) else {
                    continue;
                };
                if seen.get(node.name.as_str()) != Some(&1) {
                    continue;
                }
                let here = format!("{path}/{}", node.name);
                out.insert(here.clone(), (node.class, node.id));
                stack.push((node.id, here));
            }
        }
        out
    }
    let before = by_path(old);
    let now = by_path(arena);
    let mut used: HashSet<u64> = arena.iter().filter_map(|node| node.unique_id).collect();
    let mut carried = 0;
    for (path, (class, id)) in now {
        if arena.unique_id(id).is_some() {
            continue;
        }
        let Some((old_class, old_id)) = before.get(&path) else {
            continue;
        };
        let Some(uid) = old.unique_id(*old_id) else {
            continue;
        };
        if *old_class == class && used.insert(uid) {
            let _ = arena.set_unique_id(id, Some(uid));
            carried += 1;
        }
    }
    println!("{carried} instances keep the ids they had");
}

fn derive_ids(arena: &mut InstanceArena, project_id: &str, key: &str) {
    let registry = asterune_game_core::reflection::ReflectionRegistry::standard();
    let Some(root) = arena
        .iter()
        .find(|node| node.parent.is_none() && node.class == ClassId::DataModel)
        .map(|node| node.id)
    else {
        return;
    };
    let mut used: HashSet<u64> = arena.iter().filter_map(|node| node.unique_id).collect();
    let mut stack = vec![(root, String::new())];
    let mut derived = 0;
    while let Some((id, path)) = stack.pop() {
        let seed = arena.unique_id(id).map_or(path, |uid| format!("#{uid:x}"));
        let mut seen: HashMap<(String, ClassId), usize> = HashMap::new();
        for child in arena.children(id) {
            let Some(node) = arena.get(child) else {
                continue;
            };
            let (name, class) = (node.name.clone(), node.class);
            let nth = seen.entry((name.clone(), class)).or_default();
            let here = format!("{seed}/{name}:{}#{nth}", class.name());
            *nth += 1;
            let left_to_layout = matches!(
                class,
                ClassId::Script
                    | ClassId::ModuleScript
                    | ClassId::ComponentDefinition
                    | ClassId::System
                    | ClassId::Folder
            ) || registry
                .class(class.name())
                .is_some_and(|class| class.service);
            if arena.unique_id(child).is_none() && !left_to_layout {
                let uid = serialize::json::ids::derived_id(
                    project_id,
                    &format!("generated:{key}"),
                    &here,
                );
                if used.insert(uid) {
                    let _ = arena.set_unique_id(child, Some(uid));
                    derived += 1;
                }
            }
            stack.push((child, here));
        }
    }
    println!("{derived} instances take ids from where they were made");
}
