use std::path::{Path, PathBuf};

use anyhow::{Context, Result, anyhow, bail};
use asterune_game_core::World;
use asterune_game_core::datamodel::RuntimeContext;
use asterune_game_core::instance::{ClassId, InstanceBuilder, InstanceComponent, ScriptComponent};
use asterune_game_core::serialize::{load_astx, save_astx};

fn main() -> Result<()> {
    let usage =
        "usage: pack_astra_place <scene.astra> <world.astx> [--name <script name>] [--force]";
    let mut positional = Vec::new();
    let mut name = None;
    let mut force = false;
    let mut args = std::env::args().skip(1);
    while let Some(arg) = args.next() {
        match arg.as_str() {
            "--force" => force = true,
            "--name" => name = Some(args.next().ok_or_else(|| anyhow!("--name needs a value"))?),
            other if other.starts_with("--") => bail!("unknown flag {other}\n{usage}"),
            other => positional.push(PathBuf::from(other)),
        }
    }
    let [source_path, output_path] =
        <[PathBuf; 2]>::try_from(positional).map_err(|_| anyhow!(usage))?;
    pack(&source_path, &output_path, name.as_deref(), force)
}

fn pack(source_path: &Path, output_path: &Path, name: Option<&str>, force: bool) -> Result<()> {
    if output_path.exists() && !force {
        bail!(
            "refusing to overwrite {} (pass --force)",
            output_path.display()
        );
    }
    let source = std::fs::read_to_string(source_path)
        .with_context(|| format!("failed to read {}", source_path.display()))?;
    if source.trim().is_empty() {
        bail!(
            "{} is empty; a blank script would not start",
            source_path.display()
        );
    }
    let script_name = name.map(str::to_owned).unwrap_or_else(|| {
        source_path
            .file_stem()
            .map(|stem| stem.to_string_lossy().into_owned())
            .unwrap_or_else(|| "Main".to_owned())
    });

    let mut world = World::new_with_context(RuntimeContext::Studio);
    let host = world
        .data_model
        .get_service(ClassId::Server)
        .ok_or_else(|| anyhow!("the DataModel has no Server to pack into"))?;
    InstanceBuilder::new(
        ClassId::Script,
        script_name.clone(),
        InstanceComponent::Script(ScriptComponent {
            source: source.clone(),
            disabled: false,
            ..Default::default()
        }),
    )
    .parent(host)
    .build(world.instances_mut());

    let bytes = save_astx(world.instances())?;
    if let Some(parent) = output_path.parent() {
        std::fs::create_dir_all(parent)
            .with_context(|| format!("failed to create {}", parent.display()))?;
    }
    std::fs::write(output_path, &bytes)
        .with_context(|| format!("failed to write {}", output_path.display()))?;

    let restored = load_astx(&bytes).map_err(|error| anyhow!(error))?;
    let packed = restored
        .iter()
        .find(|node| match &node.component {
            InstanceComponent::Script(script) => script.source == source,
            _ => false,
        })
        .ok_or_else(|| anyhow!("the reloaded place does not carry the script source"))?;
    let full_name = restored
        .full_name(packed.id)
        .unwrap_or_else(|| packed.name.clone());
    println!(
        "packed {} ({} bytes of Astra) as {full_name}",
        source_path.display(),
        source.len()
    );
    println!(
        "wrote {} ({} bytes, {} instances)",
        output_path.display(),
        bytes.len(),
        restored.iter().count()
    );
    Ok(())
}
