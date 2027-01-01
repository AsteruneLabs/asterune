use std::path::PathBuf;

use anyhow::{Result, anyhow, bail};
use asterune_game_core::{game, serialize};

fn main() -> Result<()> {
    let usage = "usage: pack_place_project <project-dir> <out.astx> [--place <key>] [--force]";
    let mut positional = Vec::new();
    let mut force = false;
    let mut place = None;
    let mut arguments = std::env::args().skip(1);
    while let Some(argument) = arguments.next() {
        match argument.as_str() {
            "--force" => force = true,
            "--place" => place = Some(arguments.next().ok_or_else(|| anyhow!(usage))?),
            other if other.starts_with("--") => bail!("unknown flag {other}\n{usage}"),
            other => positional.push(PathBuf::from(other)),
        }
    }
    let [root, output] = <[PathBuf; 2]>::try_from(positional).map_err(|_| anyhow!(usage))?;
    if output.exists() && !force {
        bail!("refusing to overwrite {} (pass --force)", output.display());
    }
    let key = match place {
        Some(key) => key,
        None => {
            game::read_manifest(&root)
                .map_err(|error| anyhow!("{error}"))?
                .start
        }
    };
    let world = game::build_scene_world(&root, &key).map_err(|error| anyhow!("{error}"))?;
    let bytes = serialize::save_astx(world.instances())?;
    if let Some(parent) = output
        .parent()
        .filter(|parent| !parent.as_os_str().is_empty())
    {
        std::fs::create_dir_all(parent)?;
    }
    std::fs::write(&output, &bytes)?;
    println!(
        "wrote {} ({} bytes, place '{key}')",
        output.display(),
        bytes.len()
    );
    Ok(())
}
