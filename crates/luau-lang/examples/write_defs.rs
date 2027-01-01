use asterune_luau_lang::api;

fn main() {
    let path = std::env::args()
        .nth(1)
        .unwrap_or_else(|| "engine-api.d.astra".to_owned());
    let text = api::definitions(&api::surface());
    std::fs::write(&path, text).expect("write");
    let env = api::engine_env();
    for problem in &env.problems {
        eprintln!("{problem}");
    }
}
