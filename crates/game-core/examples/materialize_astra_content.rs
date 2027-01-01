use std::path::PathBuf;

use anyhow::{Context, Result, anyhow, bail};
use asterune_game_core::WorldRef;
use asterune_game_core::datamodel::RuntimeContext;
use asterune_game_core::instance::{ClassId, InstanceArena, InstanceComponent, InstanceId};
use asterune_game_core::serialize::save_astx_subtree;
use asterune_game_core::{ScriptHost, ScriptLogLevel, World};

fn main() -> Result<()> {
    let usage = "usage: materialize_astra_content <scene.astra> <out-dir> [--from <instance path>] [--project <dir>]";
    let mut args = std::env::args_os().skip(1);
    let source_path = args
        .next()
        .map(PathBuf::from)
        .ok_or_else(|| anyhow!(usage))?;
    let out_dir = args
        .next()
        .map(PathBuf::from)
        .ok_or_else(|| anyhow!(usage))?;
    let mut from = "Server".to_owned();
    let mut project: Option<PathBuf> = None;
    while let Some(argument) = args.next().and_then(|value| value.into_string().ok()) {
        match argument.as_str() {
            "--from" => {
                from = args
                    .next()
                    .and_then(|value| value.into_string().ok())
                    .ok_or_else(|| anyhow!("--from needs an instance path"))?;
            }
            "--project" => {
                project = Some(
                    args.next()
                        .map(PathBuf::from)
                        .ok_or_else(|| anyhow!("--project needs a directory"))?,
                );
            }
            other => bail!("unknown option {other}\n{usage}"),
        }
    }

    let source = std::fs::read_to_string(&source_path)
        .with_context(|| format!("failed to read {}", source_path.display()))?;
    let world = WorldRef::new(World::new_with_context(RuntimeContext::Studio));
    let host = ScriptHost::new(world.clone(), "Content Library Materializer")?;
    host.run(&source, &source_path.display().to_string())?;
    let logs = host.drain_logs();
    for log in &logs {
        eprintln!("Astra {:?}: {}", log.level, log.message);
    }
    if logs.iter().any(|log| log.level == ScriptLogLevel::Error) {
        bail!("the library logged an Astra error; nothing was written");
    }
    drop(host);

    let temporary: Vec<InstanceId> = world
        .borrow()
        .instances()
        .iter()
        .filter_map(|node| {
            matches!(node.component, InstanceComponent::Script(_)).then_some(node.id)
        })
        .collect();
    for id in temporary {
        let _ = world.borrow_mut().instances_mut().destroy(id);
    }

    let mut world = world.borrow_mut();
    let arena = world.instances_mut();
    let root = arena
        .iter()
        .find(|node| node.parent.is_none())
        .map(|node| node.id)
        .ok_or_else(|| anyhow!("the scene built no DataModel"))?;
    let container =
        resolve(arena, root, &from).ok_or_else(|| anyhow!("the scene built nothing at {from}"))?;
    let children = arena.children(container);
    if children.is_empty() {
        bail!("{from} is empty — there is no library to write");
    }

    let mut written = 0usize;
    let store = project
        .as_deref()
        .map(asterune_game_core::blobs::BlobStore::of_project);
    write_level(arena, container, &out_dir, store.as_ref(), &mut written)?;
    println!(
        "{} -> {} ({written} files)",
        source_path.display(),
        out_dir.display()
    );
    Ok(())
}

fn write_level(
    arena: &mut InstanceArena,
    container: InstanceId,
    directory: &std::path::Path,
    store: Option<&asterune_game_core::blobs::BlobStore>,
    written: &mut usize,
) -> Result<()> {
    std::fs::create_dir_all(directory)
        .with_context(|| format!("failed to create {}", directory.display()))?;
    for id in arena.children(container) {
        let Some(node) = arena.get(id) else { continue };
        if node.name.contains('/') || node.name.contains('\\') || node.name.is_empty() {
            bail!("'{}' cannot be a file name", node.name);
        }
        let (name, class) = (node.name.clone(), node.class);
        if class == ClassId::Folder {
            write_level(arena, id, &directory.join(&name), store, written)?;
            continue;
        }
        let file = match store {
            Some(store) => {
                let mut blobs = asterune_game_core::blobs::MemoryBlobs::default();
                let stem = asterune_game_core::layout::names::escape_name(&name);
                let text = asterune_game_core::serialize::json::save_json_file(
                    arena, id, &stem, &mut blobs,
                )
                .map_err(|error| anyhow!("{name}: {error}"))?;
                for ((kind, hash), bytes) in &blobs.0 {
                    store
                        .write_hashed(*kind, *hash, bytes)
                        .map_err(|error| anyhow!("{error}"))?;
                }
                let file = directory.join(format!("{stem}.json"));
                std::fs::write(&file, text)
                    .with_context(|| format!("failed to write {}", file.display()))?;
                file
            }
            None => {
                let file = directory.join(format!("{name}.astx"));
                std::fs::write(&file, save_astx_subtree(arena, id)?)
                    .with_context(|| format!("failed to write {}", file.display()))?;
                file
            }
        };
        let parts = std::iter::once(id)
            .chain(arena.descendants(id))
            .filter(|id| {
                arena
                    .get(*id)
                    .is_some_and(|node| node.class == asterune_game_core::instance::ClassId::Object)
            })
            .count();
        println!("  {} ({} Objects)", file.display(), parts);
        *written += 1;
    }
    Ok(())
}

fn resolve(arena: &InstanceArena, root: InstanceId, path: &str) -> Option<InstanceId> {
    let mut parts = path.split('/');
    let service = parts.next()?;
    let mut id = arena
        .children(root)
        .into_iter()
        .find(|id| arena.get(*id).is_some_and(|node| node.name == service))?;
    for part in parts {
        id = arena.find_first_child(id, part, false)?;
    }
    Some(id)
}
