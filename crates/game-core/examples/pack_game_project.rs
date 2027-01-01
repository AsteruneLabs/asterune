use std::path::PathBuf;

use anyhow::{Result, anyhow, bail};
use asterune_game_core::{game, project};

fn main() -> Result<()> {
    let usage = "usage: pack_game_project <project-dir> <out.astg> [--force]";
    let mut positional = Vec::new();
    let mut force = false;
    for argument in std::env::args().skip(1) {
        match argument.as_str() {
            "--force" => force = true,
            other if other.starts_with("--") => bail!("unknown flag {other}\n{usage}"),
            other => positional.push(PathBuf::from(other)),
        }
    }
    let [root, output] = <[PathBuf; 2]>::try_from(positional).map_err(|_| anyhow!(usage))?;
    if output.exists() && !force {
        bail!("refusing to overwrite {} (pass --force)", output.display());
    }

    let manifest = game::read_manifest(&root).map_err(|error| anyhow!("{error}"))?;
    println!("{} ({} scenes)", manifest.name, manifest.scenes.len());
    for entry in &manifest.scenes {
        let world =
            game::build_scene_world(&root, &entry.key).map_err(|error| anyhow!("{error}"))?;
        let scripts = project::scripts(&world);
        if scripts.is_empty() {
            println!("  {:<14} note: packed no scripts", entry.key);
        }
        let start = if entry.key == manifest.start {
            " (start)"
        } else {
            ""
        };
        let tags = if entry.tags.is_empty() {
            String::new()
        } else {
            format!("  [{}]", entry.tags.join(" "))
        };
        println!(
            "  {:<14} {:>4} scripts{start}{tags}",
            entry.key,
            scripts.len()
        );
    }

    let bytes = game::pack_game(&root).map_err(|error| anyhow!("{error}"))?;
    if let Some(parent) = output
        .parent()
        .filter(|parent| !parent.as_os_str().is_empty())
    {
        std::fs::create_dir_all(parent)?;
    }
    std::fs::write(&output, &bytes)?;
    println!("wrote {} ({} bytes)", output.display(), bytes.len());
    Ok(())
}
