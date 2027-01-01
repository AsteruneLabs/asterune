use asterune_game_core::game;

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let root = std::env::args()
        .nth(1)
        .ok_or("usage: game_scripts <game-dir>")?;
    let mut scripts =
        game::game_scripts(std::path::Path::new(&root)).map_err(|error| error.to_string())?;
    scripts.sort();
    for (path, source) in scripts {
        let mut hash: u64 = 0xcbf2_9ce4_8422_2325;
        for byte in source.bytes() {
            hash ^= u64::from(byte);
            hash = hash.wrapping_mul(0x0000_0100_0000_01b3);
        }
        println!("{hash:016x} {:>6} {path}", source.len());
    }
    Ok(())
}
