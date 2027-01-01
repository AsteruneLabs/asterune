const BUFFER: &str =
    include_str!("../../../../engine/assets/studio/features/editor/EditorBuffer.astra");
const SCENARIOS: &str = include_str!("buffer/scenarios.astra");

fn run(filter: Option<&str>) -> Vec<String> {
    let lua = mlua::Lua::new();
    let module: mlua::Table = lua
        .load(BUFFER)
        .set_name("EditorBuffer")
        .eval()
        .expect("the buffer module loads");
    lua.globals().set("EditorBuffer", module).expect("set");
    lua.globals()
        .set("FILTER", filter.map(str::to_owned))
        .expect("set");
    let failures: mlua::Table = lua
        .load(SCENARIOS)
        .set_name("scenarios")
        .eval()
        .expect("the scenarios run");
    failures
        .sequence_values::<String>()
        .map(|failure| failure.expect("a failure message"))
        .collect()
}

#[test]
fn editor_buffer_scenarios() {
    let failures = run(None);
    assert!(
        failures.is_empty(),
        "{} failed:\n{}",
        failures.len(),
        failures.join("\n")
    );
}
