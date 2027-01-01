use asterune_luau_lang::api;

fn main() {
    let start = std::time::Instant::now();
    let files = api::definition_files();
    let generated = start.elapsed();
    let env = api::engine_env();
    println!(
        "generated {} bytes in {generated:?}; env with {} classes, {} globals, {} types in {:?}",
        files.iter().map(|(_, text)| text.len()).sum::<usize>(),
        env.classes.len(),
        env.globals.len(),
        env.base.types.len(),
        start.elapsed()
    );
}
