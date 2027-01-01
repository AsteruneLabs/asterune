use std::path::PathBuf;

use asterune_game_core::instance::InstanceComponent;
use asterune_game_core::serialize::load_astx;

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let mut args = std::env::args().skip(1);
    let place = args
        .next()
        .ok_or("usage: dump_place_scripts <place.astx> <out-dir>")?;
    let out: PathBuf = args
        .next()
        .ok_or("usage: dump_place_scripts <place.astx> <out-dir>")?
        .into();
    let arena = load_astx(&std::fs::read(&place)?)?;
    let path = |mut id: u64| {
        let mut parts = vec![];
        while let Some(node) = arena.get(id) {
            parts.push(node.name.replace(['/', '\\'], "_"));
            match node.parent {
                Some(parent) => id = parent,
                None => break,
            }
        }
        parts.reverse();
        parts.join("/")
    };
    std::fs::create_dir_all(&out)?;
    let mut count = 0usize;
    for node in arena.iter() {
        let InstanceComponent::Script(script) = &node.component else {
            continue;
        };
        let file = out.join(format!("{}.{}.astra", path(node.id), node.class.name()));
        if let Some(parent) = file.parent() {
            std::fs::create_dir_all(parent)?;
        }
        std::fs::write(&file, &script.source)?;
        count += 1;
    }
    println!("wrote {count} scripts to {}", out.display());
    Ok(())
}
