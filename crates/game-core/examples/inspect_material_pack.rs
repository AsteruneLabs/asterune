use asterune_game_core::materials::MapKind;
use asterune_game_core::materials::pack::MaterialPack;

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let mut failed = false;
    let paths: Vec<String> = std::env::args().skip(1).collect();
    if paths.is_empty() {
        eprintln!("usage: inspect_material_pack <pack.astmat>...");
        std::process::exit(2);
    }

    for path in paths {
        let bytes = std::fs::read(&path)?;
        match MaterialPack::parse(&bytes) {
            Ok(pack) => {
                let manifest = &pack.manifest;
                println!(
                    "{path}\n  id {}  \"{}\"  {}px x{} mips\n  {} ({}) {}",
                    manifest.id,
                    manifest.name,
                    manifest.layer_size,
                    manifest.mip_levels,
                    manifest.attribution.author,
                    manifest.attribution.license,
                    manifest.attribution.source_url,
                );
                println!(
                    "  {} materials, {:.1} MiB of layers",
                    manifest.materials.len(),
                    pack.payload_len() as f64 / 1_048_576.0,
                );
                for (index, material) in manifest.materials.iter().enumerate() {
                    let maps: Vec<&str> = MapKind::ALL
                        .iter()
                        .filter(|kind| material.has_map(**kind))
                        .map(|kind| kind.slug())
                        .collect();
                    let maps = if maps.is_empty() {
                        "parameters only".to_string()
                    } else {
                        maps.join(", ")
                    };
                    println!(
                        "    {:<16} tiling {:<7.4} {maps}",
                        material.material, material.params.tiling
                    );
                    for kind in MapKind::ALL {
                        if material.has_map(kind) && pack.map_bytes(index, kind).is_none() {
                            println!("      MISSING PAYLOAD for {}", kind.slug());
                            failed = true;
                        }
                    }
                }
            }
            Err(error) => {
                println!("{path}\n  REJECTED: {error}");
                failed = true;
            }
        }
    }

    if failed {
        std::process::exit(1);
    }
    Ok(())
}
