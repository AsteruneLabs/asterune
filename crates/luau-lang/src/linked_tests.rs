use std::sync::Arc;

use crate::analysis::Severity;
use crate::program::ProgramBuilder;
use crate::types::DocId;
use crate::workspace::Workspace;

const DEFS: &str = include_str!("../defs/astra.d.astra");

fn program(modules: &[(&str, &str)]) -> (Workspace, Vec<DocId>) {
    let env = crate::check::build_env(&[("astra.d.astra", DEFS)]);
    program_with_env(modules, env)
}

fn program_with_env(modules: &[(&str, &str)], env: crate::GlobalEnv) -> (Workspace, Vec<DocId>) {
    let sources: Vec<(String, String)> = modules
        .iter()
        .map(|(path, source)| ((*path).to_owned(), format!("--!strict\n{source}")))
        .collect();
    let mut builder = ProgramBuilder::new();
    let root = builder.root();
    let docs = builder.program(
        root,
        "App",
        "@app",
        "",
        sources
            .iter()
            .map(|(path, source)| (path.as_str(), source.as_str())),
    );
    (builder.build(Arc::new(env)), docs)
}

fn problems(workspace: &Workspace, doc: DocId) -> Vec<String> {
    workspace
        .analysis(doc)
        .expect("checked")
        .diagnostics
        .iter()
        .filter(|diagnostic| diagnostic.severity != Severity::Hint)
        .map(|diagnostic| format!("{}: {}", diagnostic.code, diagnostic.message))
        .collect()
}

fn local_type(workspace: &Workspace, doc: DocId, name: &str) -> String {
    let analysis = workspace.analysis(doc).expect("checked");
    let decl = analysis
        .decls
        .iter()
        .find(|decl| decl.name == name)
        .unwrap_or_else(|| panic!("no local {name}"));
    crate::display::display(&analysis.store, workspace.env(), workspace.tree(), decl.ty)
}

const RESULT: &str = "\
export type Ok<T> = { read ok: true, read value: T }
export type Err<E> = { read ok: false, read error: E }
export type Result<T, E> = Ok<T> | Err<E>
export type Map<K, V = K> = { [K]: V }
return {}
";

const FACADE: &str = "\
local Result = require(\"./Result\")
export type Result<T, E> = Result.Result<T, E>
export type Map<K, V = K> = Result.Map<K, V>
return { Result = Result }
";

#[test]
fn generic_types_keep_parameters_through_facade() {
    let (workspace, docs) = program(&[
        ("runtime/Result", RESULT),
        ("runtime/Runtime", FACADE),
        (
            "app/Use",
            "local Runtime = require(\"@app/runtime/Runtime\")\n\
             local good: Runtime.Result<number, string> = { ok = true, value = 1 }\n\
             local also: Runtime.Result<number, string> = { ok = false, error = \"no\" }\n\
             local names: Runtime.Map<string> = { a = \"b\" }\n\
             return { good, also, names }",
        ),
        (
            "app/Bad",
            "local Runtime = require(\"@app/runtime/Runtime\")\n\
             local bad: Runtime.Result<number, string> = { ok = true, value = \"one\" }\n\
             return bad",
        ),
        (
            "app/Direct",
            "local Result = require(\"@app/runtime/Result\")\n\
             local function read(r: Result.Result<number, string>): number\n\
             \tif r.ok then return r.value end\n\
             \treturn #r.error\n\
             end\n\
             local count: Result.Map<string, number> = { a = 1 }\n\
             return { read = read, count = count }",
        ),
    ]);
    assert_eq!(problems(&workspace, docs[2]), Vec::<String>::new());
    assert_eq!(local_type(&workspace, docs[2], "names"), "Map");
    let bad = problems(&workspace, docs[3]);
    assert!(
        bad.iter()
            .any(|problem| problem.starts_with("type-mismatch")),
        "{bad:?}"
    );
    assert_eq!(problems(&workspace, docs[4]), Vec::<String>::new());
}

const IDS: &str = "\
export opaque type TaskId = number
export opaque type InstanceId = number
local Ids = {}
function Ids.task(raw: number): TaskId return raw end
function Ids.instance(raw: number): InstanceId return raw end
function Ids.number(id: TaskId): number return id end
return Ids
";

#[test]
fn opaque_type_construction_requires_defining_module() {
    let (workspace, docs) = program(&[
        ("host/Ids", IDS),
        (
            "features/Tasks",
            "local Ids = require(\"@app/host/Ids\")\nexport type TaskId = Ids.TaskId\nreturn { Ids = Ids }",
        ),
        (
            "app/Good",
            "local Ids = require(\"@app/host/Ids\")\n\
             local Tasks = require(\"@app/features/Tasks\")\n\
             local id = Ids.task(4)\n\
             local again: Tasks.TaskId = id\n\
             local rows: { [Ids.TaskId]: string } = {}\n\
             rows[id] = \"saving\"\n\
             local label = rows[again]\n\
             local same = id == again\n\
             local raw: number = Ids.number(id)\n\
             return { label, same, raw }",
        ),
        (
            "app/Raw",
            "local Ids = require(\"@app/host/Ids\")\nlocal id: Ids.TaskId = 4\nreturn id",
        ),
        (
            "app/Cast",
            "local Ids = require(\"@app/host/Ids\")\nlocal id = 4 :: Ids.TaskId\nreturn id",
        ),
        (
            "app/Brand",
            "local Ids = require(\"@app/host/Ids\")\nlocal id: Ids.TaskId = Ids.instance(1)\nreturn id",
        ),
        (
            "app/Lookup",
            "local Ids = require(\"@app/host/Ids\")\nlocal rows: { [Ids.TaskId]: string } = {}\nlocal label = rows[4]\nreturn label",
        ),
        (
            "app/Inside",
            "local Ids = require(\"@app/host/Ids\")\nlocal n: number = Ids.task(1)\nreturn n",
        ),
    ]);
    assert_eq!(
        problems(&workspace, docs[0]),
        Vec::<String>::new(),
        "the module sees through it"
    );
    assert_eq!(problems(&workspace, docs[2]), Vec::<String>::new());
    for (doc, what) in [
        (docs[3], "a raw number"),
        (docs[5], "another brand"),
        (docs[6], "a raw key"),
        (docs[7], "the number beneath, outside"),
    ] {
        let found = problems(&workspace, doc);
        assert!(
            found.iter().any(|p| p.starts_with("type-mismatch")),
            "{what}: {found:?}"
        );
    }
    let cast = problems(&workspace, docs[4]);
    assert!(
        cast.iter().any(|p| p.starts_with("type-assertion")),
        "{cast:?}"
    );
}

#[test]
fn generic_results_pass_through_modules() {
    let (workspace, docs) = program(&[
        (
            "runtime/Result",
            "local Result = {}\n\
             export type Ok<T> = { read ok: true, read value: T }\n\
             export type Err<E> = { read ok: false, read error: E }\n\
             export type Result<T, E> = Ok<T> | Err<E>\n\
             function Result.ok<T>(value: T): Ok<T> return table.freeze({ ok = true, value = value }) end\n\
             function Result.map<T, U, E>(result: Result<T, E>, transform: (T) -> U): Result<U, E>\n\
             \tif result.ok then return Result.ok(transform(result.value)) end\n\
             \treturn result\n\
             end\n\
             return table.freeze(Result)",
        ),
        (
            "runtime/Schema",
            "local Result = require(\"./Result\")\n\
             export type DecodeError = { read path: string }\n\
             export type Decoded<T> = Result.Result<T, DecodeError>\n\
             local function map<T, U>(decode: (unknown) -> Decoded<T>, transform: (T) -> U): (unknown) -> Decoded<U>\n\
             \treturn function(value: unknown): Decoded<U>\n\
             \t\treturn Result.map(decode(value), transform)\n\
             \tend\n\
             end\n\
             return { map = map }",
        ),
    ]);
    assert_eq!(problems(&workspace, docs[0]), Vec::<String>::new());
    assert_eq!(problems(&workspace, docs[1]), Vec::<String>::new());
}

#[test]
fn expected_results_reach_literals_through_imported_generics() {
    let (workspace, docs) = program(&[
        (
            "runtime/Result",
            "local Result = {}\n\
             export type Ok<T> = { read ok: true, read value: T }\n\
             export type Err<E> = { read ok: false, read error: E }\n\
             export type Result<T, E> = Ok<T> | Err<E>\n\
             function Result.ok<T>(value: T): Ok<T> return table.freeze({ ok = true, value = value }) end\n\
             return table.freeze(Result)",
        ),
        (
            "app/Use",
            "local Result = require(\"@app/runtime/Result\")\n\
             type Owner = { read kind: \"studio\" } | { read kind: \"plugin\", read name: string }\n\
             local function studio(): Result.Result<Owner, string>\n\
             \treturn Result.ok(table.freeze({ kind = \"studio\" }))\n\
             end\n\
             return studio",
        ),
    ]);
    assert_eq!(problems(&workspace, docs[1]), Vec::<String>::new());
}

#[test]
fn assigned_field_infers_value_kind() {
    let (workspace, docs) = program(&[
        (
            "ui/Marker",
            "local Marker = {}\nMarker.stretching = false\nreturn Marker",
        ),
        (
            "ui/Experiments",
            "local Marker = require(\"./Marker\")\nlocal function apply(on: boolean)\n\tMarker.stretching = on\nend\nreturn { apply = apply }",
        ),
    ]);
    assert_eq!(problems(&workspace, docs[1]), Vec::<String>::new());
}

#[test]
fn typed_varargs_are_checked_through_facade() {
    let (workspace, docs) = program(&[
        (
            "Leaf",
            r#"local function add(...: number): number
    local total = 0
    for _, value in { ... } do total += value end
    return total
end
return { add = add }"#,
        ),
        (
            "Facade",
            "local Leaf = require(\"./Leaf\")\nreturn { add = Leaf.add }",
        ),
        (
            "Good",
            "local Math = require(\"./Facade\")\nlocal result = Math.add(1, 2)\nreturn result",
        ),
        (
            "Bad",
            r#"local Math = require("./Facade")
Math.add(1, "two")
local function forward(...: string) Math.add(...) end
return forward"#,
        ),
    ]);
    assert!(problems(&workspace, docs[2]).is_empty());
    assert_eq!(local_type(&workspace, docs[2], "result"), "number");
    let bad = workspace.analysis(docs[3]).unwrap();
    let positions: Vec<_> = bad
        .diagnostics
        .iter()
        .filter(|problem| problem.code == "type-mismatch")
        .map(|problem| bad.parsed.lines.position(problem.span.start))
        .collect();
    assert_eq!(
        positions,
        [crate::Position::new(2, 12), crate::Position::new(3, 45)]
    );
}

#[test]
fn dynamic_host_properties_and_userdata_keep_types() {
    let (workspace, docs) = program_with_env(
        &[
            (
                "Host",
                r#"local function property(node: Instance, key: string, value: unknown): unknown
    local previous = node[key]
    node[key] = value
    return previous
end
local function componentOf(key: unknown): Component?
    if typeof(key) == "Component" then
        local descriptor = key
        return descriptor
    end
    return nil
end
local function on(node: Instance, name: string)
    local signal = node[name]
    if typeof(signal) == "AstScriptSignal" then
        signal:Connect(function(value)
            local payload = value
            print(payload)
        end)
    end
end
return { property = property, componentOf = componentOf, on = on }"#,
            ),
            (
                "Facade",
                r#"local Host = require("./Host")
return { host = Host }"#,
            ),
            (
                "Good",
                r#"local Api = require("./Facade")
local frame = Instance.new("Frame")
local previous = Api.host.property(frame, "Visible", true)
local component = Api.host.componentOf(Corner)
Api.host.on(frame, "Changed")
return { previous, component }"#,
            ),
            (
                "Bad",
                r#"local Api = require("./Facade")
local frame = Instance.new("Frame")
local bad: string = Api.host.property(frame, "Visible", true)
local forged: Component = {}
return { bad, forged }"#,
            ),
        ],
        crate::api::engine_env(),
    );
    assert!(problems(&workspace, docs[0]).is_empty());
    assert!(problems(&workspace, docs[2]).is_empty());
    assert_eq!(local_type(&workspace, docs[0], "previous"), "unknown");
    assert_eq!(local_type(&workspace, docs[0], "descriptor"), "Component");
    assert_eq!(local_type(&workspace, docs[0], "payload"), "unknown");
    let bad = workspace.analysis(docs[3]).unwrap();
    let lines: Vec<_> = bad
        .diagnostics
        .iter()
        .filter(|problem| problem.code == "type-mismatch")
        .map(|problem| bad.parsed.lines.position(problem.span.start).line)
        .collect();
    assert_eq!(lines, [3, 4], "{:?}", problems(&workspace, docs[3]));
}

#[test]
fn generic_method_accepts_void_callback() {
    let (workspace, docs) = program_with_env(&[
        (
            "sdk/Studio",
            "\
export type Result<T, E> = { read ok: true, read value: T } | { read ok: false, read error: E }
export type Edit = { set: (self: Edit, id: number) -> () }
export type Failure = { read kind: \"invalidLabel\" }
export type Document = {
	read edit: <T>(self: Document, label: string, change: (Edit) -> T, options: { merge: boolean? }?) -> Result<T, Failure>,
}
export type Plugin = { read document: Document }
return {}
",
        ),
        (
            "plugin/init",
            "\
local Studio = require(\"@app/sdk/Studio\")
return function(plugin: Studio.Plugin, merge: boolean?)
	local edited = plugin.document:edit(\"move\", function(edit)
		edit:set(1)
	end, { merge = merge })
	local _ = edited.ok
end
",
        ),
    ], crate::api::engine_env());
    assert_eq!(problems(&workspace, docs[1]), Vec::<String>::new());
}

#[test]
fn sdk_edit_accepts_void_callback() {
    let studio = include_str!("../../../engine/assets/studio/plugins/types/init.astra")
        .replace("require(\"@self/ui\")", "require(\"./ui\")")
        .replace("require(\"@self/instance\")", "require(\"./instance\")");
    let ui = include_str!("../../../engine/assets/studio/plugins/types/ui.astra");
    let instance = include_str!("../../../engine/assets/studio/plugins/types/instance.astra");
    let (workspace, docs) = program_with_env(
        &[
            ("sdk/init", &studio),
            ("sdk/ui", ui),
            ("sdk/instance", instance),
            (
                "plugin/init",
                "\
local Studio = require(\"@app/sdk/init\")
return function(document: Studio.Document)
	local edited = document:edit(\"x\", function(edit) end)
	local _ = edited.ok
end
",
            ),
        ],
        crate::api::engine_env(),
    );
    assert_eq!(problems(&workspace, docs[3]), Vec::<String>::new());
}

#[test]
fn type_qualifier_rejects_plain_local() {
    let (workspace, docs) = program(&[
        (
            "lib/Shapes",
            "export type Square = { side: number }\nreturn {}\n",
        ),
        (
            "app/Main",
            "local Shapes = require(\"@app/lib/Shapes\")\nlocal Alias = Shapes\nlocal function area(s: Alias.Square): number return s.side * s.side end\nreturn area\n",
        ),
    ]);
    let found = problems(&workspace, docs[1]);
    assert!(
        found.iter().any(|problem| problem.contains("Alias.Square")),
        "{found:#?}"
    );
}

#[test]
fn alias_to_later_alias_keeps_type_across_modules() {
    let (workspace, docs) = program(&[
        (
            "lib/Shapes",
            "export type Service = Square\nexport type Square = { side: number }\nreturn {}\n",
        ),
        (
            "app/Main",
            "local Shapes = require(\"@app/lib/Shapes\")\nlocal function area(s: Shapes.Service): number\n\tlocal side = s.side\n\treturn side * side\nend\nreturn area\n",
        ),
    ]);
    assert_eq!(local_type(&workspace, docs[1], "side"), "number");
}
