const SYNTAX: &str =
    include_str!("../../../../engine/assets/studio/features/editor/RustSyntax.astra");
const HIGHLIGHTER: &str =
    include_str!("../../../../engine/assets/studio/features/editor/LocalHighlighter.astra");
const WGSL: &str =
    include_str!("../../../../engine/assets/studio/features/editor/WgslSyntax.astra");

fn standalone(source: &str) -> String {
    source
        .replace("require(\"@studio-internal/shell/Language\")", "{}")
        .replace("require(\"./RustSyntax\")", "Rust")
        .replace("require(\"./WgslSyntax\")", "Wgsl")
}

const SCENARIO: &str = r#"
local function same(a, b, lines)
    for i = 1, #lines do
        local x, y = a[i], b[i]
        if x == nil or y == nil then
            return `line {i}: missing`
        end
        if #x ~= #y then
            return `line {i}: {#x} vs {#y} tokens: {lines[i]}`
        end
        for j = 1, #x do
            if x[j].column ~= y[j].column or x[j].length ~= y[j].length or x[j].kind ~= y[j].kind then
                return `line {i} token {j}: {lines[i]}`
            end
        end
    end
    for i in a do
        if i > #lines then return `line {i} is past the end` end
    end
    return nil
end

local state = Highlighter.new(Rust)
local highlights, seen = {}, {}
local function settle(lines)
    Highlighter.invalidate(state)
    local calls = 1
    while not Highlighter.update(state, lines, highlights, seen) do
        calls += 1
    end
    local problem = same(highlights, Rust.highlight(lines), lines)
    if problem then error(problem) end
    for i, text in lines do
        if seen[i] ~= text then error(`line {i} is not marked current`) end
    end
    return calls
end

local lines = table.clone(SOURCE)
local first = settle(lines)
table.insert(lines, 1, "/* opened")
settle(lines)
table.insert(lines, math.floor(#lines / 2), "closed */")
settle(lines)
table.remove(lines, 1)
-- A block comment opened at the top recolours everything after it.
settle(lines)
lines[10] = 'let s = r#"open'
-- Closed again in the middle.
settle(lines)
table.remove(lines, 10)
settle(lines)
for _ = 1, 100 do table.remove(lines) end
-- A raw string left open, then a line deleted from the middle.
settle(lines)
return first
"#;

#[test]
fn incremental_highlighting_matches_full_scan() {
    let lua = mlua::Lua::new();
    let rust: mlua::Table = lua
        .load(standalone(SYNTAX))
        .set_name("RustSyntax")
        .eval()
        .expect("loads");
    lua.globals().set("Rust", rust.clone()).unwrap();
    let wgsl: mlua::Table = lua
        .load(standalone(WGSL))
        .set_name("WgslSyntax")
        .eval()
        .expect("loads");
    lua.globals().set("Wgsl", wgsl).unwrap();
    let highlighter: mlua::Table = lua
        .load(standalone(HIGHLIGHTER))
        .set_name("LocalHighlighter")
        .eval()
        .expect("loads");
    lua.globals().set("Rust", rust).unwrap();
    lua.globals().set("Highlighter", highlighter).unwrap();
    let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let mut files = vec![root.join("crates/core-scripts/src/native/shell_tests.rs")];
    for entry in std::fs::read_dir(root.join("crates/core-scripts/src/native"))
        .unwrap()
        .flatten()
    {
        if entry.path().extension().is_some_and(|e| e == "rs") {
            files.push(entry.path());
        }
    }
    for path in &files {
        let text = std::fs::read_to_string(path).unwrap();
        if text.lines().count() < 120 {
            continue;
        }
        let lines = lua
            .create_sequence_from(text.split('\n').map(str::to_owned))
            .unwrap();
        lua.globals().set("SOURCE", lines).unwrap();
        let _: u32 = lua
            .load(SCENARIO)
            .set_name("scenario")
            .eval()
            .unwrap_or_else(|error| panic!("{}: {error}", path.display()));
    }
    let big = std::fs::read_to_string(root.join("crates/luau-vm/src/native/translate.rs")).unwrap();
    let lines = lua
        .create_sequence_from(big.repeat(3).split('\n').map(str::to_owned))
        .unwrap();
    lua.globals().set("SOURCE", lines).unwrap();
    let calls: u32 = lua.load(SCENARIO).set_name("scenario").eval().unwrap();
    assert!(calls > 1, "a 24,000-line file was coloured in one call");
}
