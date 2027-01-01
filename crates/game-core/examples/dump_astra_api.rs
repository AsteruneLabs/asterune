use std::path::PathBuf;

use asterune_game_core::scripting::{dump, serialize_surface};

fn main() {
    if let Err(error) = run() {
        eprintln!("dump-astra-api: {error}");
        std::process::exit(1);
    }
}

fn run() -> Result<(), Box<dyn std::error::Error>> {
    let surface = dump()?;
    let json = serialize_surface(&surface)?;

    let target = std::env::args().nth(1);
    match target.as_deref() {
        Some("-") => println!("{json}"),
        other => {
            let path = other.map(PathBuf::from).unwrap_or_else(|| {
                PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("astra-api.json")
            });
            std::fs::write(&path, &json)?;
            eprintln!(
                "dump-astra-api: wrote {} ({} classes, {} data types, {} enums, {} globals, {} members)",
                path.display(),
                surface.classes.len(),
                surface.data_types.len(),
                surface.enums.len(),
                surface.globals.len(),
                surface.member_count(),
            );
        }
    }
    Ok(())
}
