use std::collections::HashSet;
use std::path::{Path, PathBuf};

use anyhow::{Context, Result, anyhow, bail};
use asterune_game_core::WorldRef;
use asterune_game_core::datamodel::RuntimeContext;
use asterune_game_core::instance::{ClassId, InstanceComponent, InstanceId};
use asterune_game_core::serialize::{load_astx, save_astx};
use asterune_game_core::{ScriptHost, ScriptLogLevel, World};

#[path = "support/project.rs"]
mod project;

const USAGE: &str = "usage: materialize_astra_place <scene.astra> <out.astx|project> [--keep-scripts] [--instruction-budget=N] [--frames=N] [--base=<project>[:<place>]]";

fn main() -> Result<()> {
    let mut positional = Vec::new();
    let mut keep_scripts = false;
    let mut instruction_budget = None;
    let mut base = None;
    let mut frames = 0;
    for arg in std::env::args_os().skip(1) {
        let text = arg.to_string_lossy();
        if arg == "--keep-scripts" {
            keep_scripts = true;
        } else if let Some(value) = text.strip_prefix("--instruction-budget=") {
            instruction_budget = Some(
                value
                    .parse::<u64>()
                    .with_context(|| format!("--instruction-budget takes a count, not {value}"))?,
            );
        } else if let Some(value) = text.strip_prefix("--frames=") {
            frames = value
                .parse::<u32>()
                .with_context(|| format!("--frames takes a count, not {value}"))?;
        } else if let Some(value) = text.strip_prefix("--base=") {
            base = Some(value.to_owned());
        } else if arg.to_string_lossy().starts_with("--") {
            bail!("unknown flag {}\n{USAGE}", arg.to_string_lossy());
        } else {
            positional.push(PathBuf::from(arg));
        }
    }
    let [source_path, output_path] =
        <[PathBuf; 2]>::try_from(positional).map_err(|_| anyhow!(USAGE))?;
    materialize(
        &source_path,
        &output_path,
        keep_scripts,
        instruction_budget,
        frames,
        base.as_deref(),
    )
}

fn base_world(base: Option<&str>) -> Result<(World, Vec<InstanceId>)> {
    let Some(base) = base else {
        let world = World::new_with_context(RuntimeContext::Studio);
        return Ok((world, Vec::new()));
    };
    let (root, key) = match base
        .rsplit_once(':')
        .filter(|(root, _)| Path::new(root).is_dir())
    {
        Some((root, key)) => (PathBuf::from(root), key.to_owned()),
        None => {
            let root = PathBuf::from(base);
            let manifest = asterune_game_core::game::read_manifest(&root)
                .map_err(|error| anyhow!("{error}"))?;
            (root, manifest.start)
        }
    };
    asterune_game_core::blobs::set_project_dir(Some(root.clone()));
    let (built, _) = asterune_game_core::layout::read_scene_world(&root, &key)
        .map_err(|error| anyhow!("{error}"))?;
    let mut world = World::from_instance_arena(RuntimeContext::Studio, built.instances().share())
        .map_err(|error| anyhow!("{} place '{key}': {error:?}", root.display()))?;
    let own: HashSet<InstanceId> = world.instances().iter().map(|node| node.id).collect();
    asterune_game_core::game::mount_project_packages(&mut world, &root)
        .map_err(|error| anyhow!("{error}"))?;
    let mounted = world.instances().iter().map(|node| node.id);
    let mounted = mounted.filter(|id| !own.contains(id)).collect();
    world.set_scene_source(std::sync::Arc::new(
        asterune_game_core::scene::live::ProjectScenes::new(root),
    ));
    Ok((world, mounted))
}

fn materialize(
    source_path: &Path,
    output_path: &Path,
    keep_scripts: bool,
    instruction_budget: Option<u64>,
    frames: u32,
    base: Option<&str>,
) -> Result<()> {
    let into_project = asterune_game_core::game::is_game_project(output_path);
    if output_path.exists() && !into_project {
        bail!("refusing to overwrite {}", output_path.display());
    }
    let source = std::fs::read_to_string(source_path)
        .with_context(|| format!("failed to read {}", source_path.display()))?;
    let (world, mounted) = base_world(base)?;
    let world = WorldRef::new(world);
    let host = ScriptHost::new(world.clone(), "Studio Scene Materializer")?;
    if let Some(budget) = instruction_budget {
        host.set_instruction_budget(budget);
    }
    host.run(&source, &source_path.display().to_string())?;
    for _ in 0..frames {
        world.borrow_mut().sync_ground_features();
        host.step(1.0 / 60.0);
    }
    let logs = host.drain_logs();
    for log in &logs {
        eprintln!("Astra {:?}: {}", log.level, log.message);
    }
    if logs.iter().any(|log| log.level == ScriptLogLevel::Error) {
        bail!("scene construction logged an Astra error; no place was written");
    }
    drop(host);

    let temporary_scripts = world
        .borrow()
        .instances()
        .iter()
        .filter_map(|node| match &node.component {
            InstanceComponent::Script(script) => {
                (!keep_scripts || script.source.trim().is_empty()).then_some(node.id)
            }
            _ => None,
        })
        .collect::<Vec<_>>();
    for id in temporary_scripts.into_iter().chain(mounted) {
        let _ = world.borrow_mut().instances_mut().destroy(id);
    }

    world.borrow_mut().sync_environment_records();
    if into_project {
        let arena = world.borrow().instances().share();
        return project::write(output_path, None, None, arena);
    }
    let bytes = save_astx(world.borrow().instances())?;
    if let Some(parent) = output_path.parent() {
        std::fs::create_dir_all(parent)
            .with_context(|| format!("failed to create {}", parent.display()))?;
    }
    std::fs::write(output_path, &bytes)
        .with_context(|| format!("failed to write {}", output_path.display()))?;

    let restored = load_astx(&bytes).map_err(|error| anyhow!(error))?;
    let instances = restored.iter().count();
    let objects = restored
        .iter()
        .filter(|node| node.class == ClassId::Object)
        .count();
    let scripts = restored
        .iter()
        .filter(|node| matches!(node.class, ClassId::Script | ClassId::ModuleScript))
        .count();
    println!(
        "{} -> {} ({instances} instances, {objects} Objects, {scripts} scripts)",
        source_path.display(),
        output_path.display(),
    );
    Ok(())
}
