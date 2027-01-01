use std::path::PathBuf;

use anyhow::{Result, anyhow, bail};
use asterune_game_core::serialize;

#[path = "support/project.rs"]
mod project;

fn main() -> Result<()> {
    let usage = "usage: write_project <place.astx> <project-dir> [--place <key>] [--name <name>]";
    let mut positional = Vec::new();
    let mut place = None;
    let mut name = None;
    let mut arguments = std::env::args().skip(1);
    while let Some(argument) = arguments.next() {
        match argument.as_str() {
            "--place" => place = Some(arguments.next().ok_or_else(|| anyhow!(usage))?),
            "--name" => name = Some(arguments.next().ok_or_else(|| anyhow!(usage))?),
            other if other.starts_with("--") => bail!("unknown flag {other}\n{usage}"),
            other => positional.push(PathBuf::from(other)),
        }
    }
    let [input, root] = <[PathBuf; 2]>::try_from(positional).map_err(|_| anyhow!(usage))?;
    let arena = serialize::load_astx(&std::fs::read(&input)?)
        .map_err(|error| anyhow!("{}: {error}", input.display()))?;
    project::write(&root, place.as_deref(), name.as_deref(), arena)
}
