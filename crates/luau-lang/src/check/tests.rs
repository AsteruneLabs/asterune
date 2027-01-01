use super::*;
use crate::{api, display, parser};

const DEFS: &str = include_str!("../../testdata/test.d.astra");

fn env() -> GlobalEnv {
    build_env(&[("test.d.astra", DEFS)])
}

fn analyse(source: &str) -> (GlobalEnv, Analysis) {
    analyse_in(source, &InstanceTree::new(), None)
}

fn analyse_in(source: &str, tree: &InstanceTree, doc: Option<DocId>) -> (GlobalEnv, Analysis) {
    let env = env();
    let parsed = Arc::new(parser::parse(source));
    let analysis = check(
        &env,
        tree,
        &NoModules,
        doc.unwrap_or(DocId(1)),
        Arc::from(source),
        parsed,
    );
    (env, analysis)
}

fn local(env: &GlobalEnv, analysis: &Analysis, name: &str) -> String {
    let decl = analysis
        .decls
        .iter()
        .find(|decl| decl.name == name)
        .unwrap_or_else(|| panic!("no local {name}"));
    display::display(&analysis.store, env, &InstanceTree::new(), decl.ty)
}

fn at_use(env: &GlobalEnv, analysis: &Analysis, tree: &InstanceTree, name: &str) -> String {
    let use_ = analysis
        .names
        .iter()
        .rev()
        .find(|reference| &analysis.source[reference.span.range()] == name && !reference.write)
        .unwrap_or_else(|| panic!("no use of {name}"));
    display::display(&analysis.store, env, tree, use_.ty)
}

fn messages(analysis: &Analysis) -> Vec<String> {
    analysis
        .diagnostics
        .iter()
        .filter(|diagnostic| diagnostic.severity != Severity::Hint)
        .map(|diagnostic| diagnostic.message.clone())
        .collect()
}

#[test]
fn literals_widen_in_locals() {
    let (env, analysis) = analyse(
        "local a = 1\nlocal b = 'x'\nlocal c = true\nlocal d = nil\nlocal e = {1, 2}\nprint(a, b, c, d, e)",
    );
    assert_eq!(local(&env, &analysis, "a"), "number");
    assert_eq!(local(&env, &analysis, "b"), "string");
    assert_eq!(local(&env, &analysis, "c"), "boolean");
    assert_eq!(local(&env, &analysis, "d"), "nil");
    assert_eq!(local(&env, &analysis, "e"), "{ number }");
    assert!(messages(&analysis).is_empty(), "{:?}", messages(&analysis));
}

#[test]
fn engine_calls_are_typed() {
    let (env, analysis) = analyse(
        "local part = Instance.new('Part')
        local players = game:GetService('Players')
        local v = Vector3.new(1, 2, 3)
        local m = v.Magnitude
        local d = v:Dot(v)
        local mat = Enum.Material.Plastic
        print(part, players, m, d, mat)",
    );
    assert_eq!(local(&env, &analysis, "part"), "Part");
    assert_eq!(local(&env, &analysis, "players"), "Players");
    assert_eq!(local(&env, &analysis, "v"), "Vector3");
    assert_eq!(local(&env, &analysis, "m"), "number");
    assert_eq!(local(&env, &analysis, "d"), "number");
    assert_eq!(local(&env, &analysis, "mat"), "Enum.Material");
    assert!(messages(&analysis).is_empty(), "{:?}", messages(&analysis));
}

#[test]
fn callbacks_infer_parameter_types() {
    let (env, analysis) = analyse(
        "local part = Instance.new('Part')
        part.Touched:Connect(function(hit)
            print(hit.Position)
        end)",
    );
    assert_eq!(local(&env, &analysis, "hit"), "BasePart");
    assert!(messages(&analysis).is_empty(), "{:?}", messages(&analysis));
}

#[test]
fn unknown_members_and_globals_are_reported() {
    let (_, analysis) = analyse(
        "local part = Instance.new('Part')\npart.Nope = 1\nprint(part.Child)\nprint(undefinedThing)",
    );
    let found = messages(&analysis);
    assert!(
        found
            .iter()
            .any(|m| m.contains("'Nope' is not a valid member of Part")),
        "writing a member that does not exist: {found:?}"
    );
    assert!(
        !found.iter().any(|m| m.contains("'Child'")),
        "reading may be a child: {found:?}"
    );
    assert!(
        found
            .iter()
            .any(|m| m.contains("Unknown global 'undefinedThing'")),
        "{found:?}"
    );
    let (_, strict) = analyse("--!strict\nlocal part = Instance.new('Part')\nprint(part.Child)");
    assert!(
        messages(&strict)
            .iter()
            .any(|m| m.contains("'Child' is not a valid member of Part")),
        "strict insists"
    );
}

#[test]
fn deprecated_members_are_tagged() {
    let (_, analysis) = analyse("local part = Instance.new('Part')\npart:Remove()");
    let deprecated: Vec<_> = analysis
        .diagnostics
        .iter()
        .filter(|diagnostic| diagnostic.tag == Some(DiagnosticTag::Deprecated))
        .collect();
    assert_eq!(deprecated.len(), 1);
    assert!(
        deprecated[0].message.contains("use 'Destroy'"),
        "{}",
        deprecated[0].message
    );
}

#[test]
fn unused_locals_are_hinted() {
    let (_, analysis) = analyse("local used = 1\nlocal unused = 2\nlocal _quiet = 3\nprint(used)");
    let unused: Vec<_> = analysis
        .diagnostics
        .iter()
        .filter(|diagnostic| diagnostic.code == "unused")
        .map(|diagnostic| diagnostic.message.clone())
        .collect();
    assert_eq!(unused.len(), 1, "{unused:?}");
    assert!(unused[0].contains("'unused'"));
}

#[test]
fn refinements_narrow() {
    let (env, analysis) = analyse(
        "local function f(x: string?, y: Instance)
            if x then
                print(x)
            end
            if y:IsA('BasePart') then
                print(y)
            end
            if typeof(x) == 'string' then
                local z = x
                print(z)
            end
        end
        f(nil, game)",
    );
    let tree = InstanceTree::new();
    let uses: Vec<String> = analysis
        .names
        .iter()
        .filter(|reference| matches!(&analysis.source[reference.span.range()], "x" | "y"))
        .map(|reference| display::display(&analysis.store, &env, &tree, reference.ty))
        .collect();
    assert!(uses.contains(&"string".to_owned()), "{uses:?}");
    assert!(uses.contains(&"BasePart".to_owned()), "{uses:?}");
    assert_eq!(local(&env, &analysis, "z"), "string");
}

#[test]
fn early_return_narrows_rest() {
    let (env, analysis) = analyse(
        "local function f(part: Instance?)
            if not part then
                return
            end
            print(part)
        end
        f(nil)",
    );
    assert_eq!(
        at_use(&env, &analysis, &InstanceTree::new(), "part"),
        "Instance"
    );
}

#[test]
fn module_tables_collect_fields() {
    let (env, analysis) = analyse(
        "local M = {}
        M.count = 0
        function M.add(a: number, b: number): number
            return a + b
        end
        function M.later()
            return M.add(1, 2)
        end
        local total = M.add(1, 2)
        local again = M.later()
        return M",
    );
    assert_eq!(local(&env, &analysis, "total"), "number");
    assert_eq!(local(&env, &analysis, "again"), "number");
    let returned = display::display_expanded(
        &analysis.store,
        &env,
        &InstanceTree::new(),
        analysis.returns,
    );
    assert!(
        returned.contains("count: number") && returned.contains("add:"),
        "{returned}"
    );
}

#[test]
fn metatable_classes_type_self_and_objects() {
    let (env, analysis) = analyse(
        "local Account = {}
        Account.__index = Account

        function Account.new(owner: string)
            local self = setmetatable({}, Account)
            self.owner = owner
            self.balance = 0
            return self
        end

        function Account:deposit(amount: number)
            self.balance += amount
            return self.balance
        end

        local account = Account.new('ada')
        local owner = account.owner
        local after = account:deposit(5)
        print(owner, after)",
    );
    assert_eq!(local(&env, &analysis, "owner"), "string");
    assert_eq!(local(&env, &analysis, "after"), "number");
    assert!(messages(&analysis).is_empty(), "{:?}", messages(&analysis));
}

#[test]
fn inferred_returns_flow_to_callers() {
    let (env, analysis) = analyse(
        "local function pair()
            return 1, 'two'
        end
        local a, b = pair()
        print(a, b)",
    );
    assert_eq!(local(&env, &analysis, "a"), "number");
    assert_eq!(local(&env, &analysis, "b"), "string");
}

#[test]
fn generic_functions_instantiate() {
    let (env, analysis) = analyse(
        "local function first<T>(list: { T }): T
            return list[1]
        end
        local n = first({ 1, 2, 3 })
        for index, value in ipairs({ 'a', 'b' }) do
            print(index, value)
        end
        for key, value in pairs({ x = 1 }) do
            print(key, value)
        end
        print(n)",
    );
    assert_eq!(local(&env, &analysis, "n"), "number");
    let values: Vec<String> = analysis
        .decls
        .iter()
        .filter(|decl| decl.name == "value")
        .map(|decl| display::display(&analysis.store, &env, &InstanceTree::new(), decl.ty))
        .collect();
    assert_eq!(values, vec!["string".to_owned(), "number".to_owned()]);
}

#[test]
fn type_aliases_and_generics() {
    let (env, analysis) = analyse(
        "type Point = { x: number, y: number }
        type Box<T> = { value: T }
        type List = { value: number, next: List? }
        local p: Point = { x = 1, y = 2 }
        local b: Box<string> = { value = 'hi' }
        local l: List = { value = 1 }
        local v = b.value
        local n = l.next
        print(p, v, n)",
    );
    assert_eq!(local(&env, &analysis, "p"), "Point");
    assert_eq!(local(&env, &analysis, "v"), "string");
    assert_eq!(local(&env, &analysis, "n"), "List?");
    assert!(messages(&analysis).is_empty(), "{:?}", messages(&analysis));
}

#[test]
fn strict_mode_reports_mismatches() {
    let (_, analysis) = analyse(
        "--!strict\nlocal n: number = 'text'\nlocal function f(x: number) end\nf('no')\nprint(n)",
    );
    let found = messages(&analysis);
    assert_eq!(
        found
            .iter()
            .filter(|message| message.contains("could not be converted"))
            .count(),
        2,
        "{found:?}"
    );
    let (_, relaxed) = analyse("local n: number = 'text'\nprint(n)");
    assert!(
        messages(&relaxed).is_empty(),
        "nonstrict lets it go: {:?}",
        messages(&relaxed)
    );
}

#[test]
fn is_a_preserves_table_handle() {
    let (env, analysis) = analyse(
        "--!strict
        type Handle = { read Name: string, IsA: (self: Handle, class: string) -> boolean }
        local function f(h: Handle): Handle?
            if h:IsA('BasePart') then
                local kept = h
                return kept
            end
            return nil
        end
        print(f)",
    );
    assert!(messages(&analysis).is_empty(), "{:?}", messages(&analysis));
    assert_eq!(local(&env, &analysis, "kept"), "Handle");
}

#[test]
fn argument_counts_are_checked() {
    let (_, analysis) =
        analyse("local function f(a: number, b: number) end\nf(1)\nf(1, 2, 3)\nf(1, 2)");
    let found = messages(&analysis);
    assert_eq!(found.len(), 2, "{found:?}");
    assert!(found[0].contains("missing b"), "{found:?}");
}

#[test]
fn place_tree_types_paths() {
    let mut tree = InstanceTree::new();
    let game = tree.add(1, "Game", "DataModel", None);
    let workspace = tree.add(2, "World", "World", Some(game));
    let _players = tree.add(3, "Players", "Players", Some(game));
    let base = tree.add(4, "Baseplate", "Part", Some(workspace));
    let folder = tree.add(5, "Scripts", "Model", Some(workspace));
    let script = tree.add(6, "Main", "ModuleScript", Some(folder));
    let _ = base;
    tree.set_document(script, DocId(7));
    let (env, analysis) = analyse_in(
        "local plate = world.Baseplate
        local anchored = plate.Anchored
        local parent = script.Parent
        local sibling = script.Parent.Parent.Baseplate
        local found = world:FindFirstChild('Baseplate')
        local waited = world:WaitForChild('Baseplate')
        local players = game:GetService('Players')
        print(plate, anchored, parent, sibling, found, waited, players, world.Missing)",
        &tree,
        Some(DocId(7)),
    );
    let show = |name: &str| {
        let decl = analysis
            .decls
            .iter()
            .find(|decl| decl.name == name)
            .unwrap();
        display::display(&analysis.store, &env, &tree, decl.ty)
    };
    assert_eq!(show("plate"), "Part");
    assert_eq!(show("anchored"), "boolean");
    assert_eq!(show("parent"), "Model");
    assert_eq!(show("sibling"), "Part");
    assert_eq!(show("found"), "Part?");
    assert_eq!(show("waited"), "Part");
    assert_eq!(show("players"), "Players");
    let found = messages(&analysis);
    assert_eq!(found.len(), 1, "{found:?}");
    assert!(
        found[0].contains("'Missing' is not a valid member of World"),
        "{found:?}"
    );
}

#[test]
fn names_and_references_are_recorded() {
    let (_, analysis) = analyse("local value = 1\nlocal other = value + value\nprint(other)");
    let value = analysis
        .decls
        .iter()
        .find(|decl| decl.name == "value")
        .unwrap();
    assert_eq!(value.references.len(), 2);
    let visible: Vec<String> = analysis
        .visible(analysis.source.len() as u32)
        .into_iter()
        .map(|(name, _)| name)
        .collect();
    assert_eq!(visible, vec!["other".to_owned(), "value".to_owned()]);
}

#[test]
fn doc_comments_attach() {
    let (_, analysis) = analyse(
        "--- Adds two numbers.\nlocal function add(a: number, b: number): number\n\treturn a + b\nend\nprint(add(1, 2))",
    );
    let add = analysis
        .decls
        .iter()
        .find(|decl| decl.name == "add")
        .unwrap();
    assert_eq!(add.doc.as_deref(), Some("Adds two numbers."));
}

#[test]
fn type_checker_recovers_from_syntax_errors() {
    let (env, analysis) = analyse(
        "local part = Instance.new('Part')\nlocal x = part.\nlocal y: number = 1\nprint(y)",
    );
    assert_eq!(local(&env, &analysis, "y"), "number");
    assert!(
        analysis.members.iter().any(|member| member.name.is_empty()),
        "the half-typed member is recorded"
    );
}

#[test]
fn call_forwards_all_return_values() {
    let (_, analysis) = analyse(
        "local function two(): (number, number) return 1, 2 end\nlocal function none() end\nlocal function f(a: number, b: number) end\nf(two())\nf(1, none())",
    );
    let found = messages(&analysis);
    assert_eq!(found.len(), 1, "{found:?}");
    assert!(found[0].contains("missing b"), "{found:?}");
}

#[test]
fn choice_between_literals_widens_in_local() {
    let (env, analysis) = analyse(
        "local big = true\nlocal a = big and \"yes\" or \"no\"\nlocal b = if big then \"wide\" else \"narrow\"\nlocal c: \"x\" | \"y\" = if big then \"x\" else \"y\"\nprint(a, b, c)",
    );
    assert_eq!(local(&env, &analysis, "a"), "string");
    assert_eq!(local(&env, &analysis, "b"), "string");
    assert_eq!(
        local(&env, &analysis, "c"),
        "\"x\" | \"y\"",
        "an annotation keeps the literals"
    );
}

#[test]
fn generic_packs_bind_from_function_argument() {
    let (env, analysis) = analyse(
        "local run = wrap(function(x: number) return x .. \"!\" end)\nlocal none = wrap(function() return 1 end)\nprint(run, none)",
    );
    assert_eq!(local(&env, &analysis, "run"), "(number) -> string");
    assert_eq!(local(&env, &analysis, "none"), "() -> number");
}

#[test]
fn inequality_with_literal_narrows_rest() {
    let (env, analysis) = analyse(
        "local function f(x: \"a\" | \"b\" | \"c\", flag: boolean?)\n\tif x ~= \"a\" then\n\t\tlocal rest = x\n\t\tprint(rest)\n\tend\n\tif x == \"a\" then return end\n\tlocal after = x\n\tprint(after, flag)\nend",
    );
    assert_eq!(local(&env, &analysis, "rest"), "\"b\" | \"c\"");
    assert_eq!(local(&env, &analysis, "after"), "\"b\" | \"c\"");
}

#[test]
fn strict_mode_upgrades_nonstrict_diagnostics() {
    let source = "local part = Instance.new(\"Part\")\nprint(part.Nope, missing)\nlocal maybe: string? = nil\nprint(maybe:upper())\n";
    let (_, loose) = analyse(source);
    let (_, strict) = analyse(&format!("--!strict\n{source}"));
    let severity = |analysis: &Analysis, code: &str| {
        analysis
            .diagnostics
            .iter()
            .find(|diagnostic| diagnostic.code == code)
            .map(|diagnostic| diagnostic.severity)
    };
    assert_eq!(severity(&loose, "unknown-global"), Some(Severity::Warning));
    assert_eq!(severity(&strict, "unknown-global"), Some(Severity::Error));
    assert_eq!(severity(&strict, "unknown-member"), Some(Severity::Error));
    assert_eq!(
        severity(&loose, "optional-access"),
        None,
        "only strict mode insists on checking for nil"
    );
    assert_eq!(severity(&strict, "optional-access"), Some(Severity::Error));
    let refined =
        analyse("--!strict\nlocal maybe: string? = nil\nif maybe then print(maybe:upper()) end\n")
            .1;
    assert!(messages(&refined).is_empty(), "{:?}", messages(&refined));
}

#[test]
fn generics_are_declarations() {
    let (_, analysis) =
        analyse("local function id<T>(x: T): T\n\tlocal y: T = x\n\treturn y\nend\nprint(id(1))");
    let generic = analysis
        .decls
        .iter()
        .find(|decl| decl.name == "T")
        .expect("the generic is declared");
    assert_eq!(generic.kind, DeclKind::Generic);
    assert_eq!(
        generic.references.len(),
        3,
        "x: T, the return type and y: T"
    );
}

#[test]
fn written_table_type_keeps_shape() {
    let (env, analysis) = analyse(
        "--!strict\nlocal point: { x: number } = { x = 1 }\npoint.y = 2\nlocal scores: { [string]: number } = {}\nscores.alice = \"ten\"\nscores.bob = 3\nlocal grown = { a = 1 }\ngrown.b = 2\nprint(point, scores, grown)",
    );
    assert_eq!(
        local(&env, &analysis, "point"),
        "{ x: number }",
        "the annotation is not changed"
    );
    assert_eq!(
        local(&env, &analysis, "grown"),
        "{ a: number, b: number }",
        "a literal grows"
    );
    let found = messages(&analysis);
    assert_eq!(found.len(), 2, "{found:?}");
    assert!(found[0].contains("Cannot add 'y'"), "{found:?}");
    assert!(
        found[1].contains("could not be converted into 'number'"),
        "{found:?}"
    );
}

#[test]
fn table_insert_types_empty_array() {
    let (env, analysis) = analyse(
        "local names = {}\nfor _, name in { \"a\", \"b\" } do\n\ttable.insert(names, name)\nend\nprint(names)",
    );
    assert_eq!(local(&env, &analysis, "names"), "{ string }");
}

#[test]
fn logical_and_preserves_any_type() {
    let (env, analysis) = analyse(
        "--!strict\nlocal loose: any = nil\nlocal flags: { [string]: boolean } = {}\nflags.on = loose and true\nlocal both = loose and 1\nprint(both)",
    );
    assert_eq!(local(&env, &analysis, "both"), "any");
    assert!(messages(&analysis).is_empty(), "{:?}", messages(&analysis));
}

#[test]
fn repository_checks_without_panicking() {
    let files = crate::repository_files::repository_astra_files();
    let env = api::engine_env();
    crate::repository_files::each_in_parallel(&files, |_, path| {
        let Ok(source) = std::fs::read_to_string(path) else {
            return;
        };
        if path.to_string_lossy().ends_with(".d.astra") {
            return;
        }
        let parsed = Arc::new(parser::parse(&source));
        let _ = check(
            &env,
            &InstanceTree::new(),
            &NoModules,
            DocId(1),
            Arc::from(source.as_str()),
            parsed,
        );
    });
}

#[test]
fn list_elements_preserve_expected_literal_types() {
    let (_, analysis) = analyse(
        "--!strict
        type Child = { kind: string } | false | nil
        type Props = { gap: number?, [number]: Child }
        local function column(props: Props) end
        local shown = math.floor(2) > 1
        column({ gap = 4, { kind = \"text\" }, shown and { kind = \"note\" } })
        column({ false, { kind = \"text\" } })",
    );
    assert!(messages(&analysis).is_empty(), "{:?}", messages(&analysis));
}

#[test]
fn generics_keep_written_union_of_literals() {
    let (env, analysis) = analyse(
        "--!strict
        type Axis = \"X\" | \"Y\" | \"Z\"
        local function keep<T>(value: T): T
            return value
        end
        local axis: Axis = \"X\"
        local kept: Axis = keep(axis)
        local word = keep(\"a\")
        print(kept, word)",
    );
    assert_eq!(local(&env, &analysis, "word"), "string");
    assert!(messages(&analysis).is_empty(), "{:?}", messages(&analysis));
}

#[test]
fn generic_result_keeps_narrowed_enum_member() {
    let (_, analysis) = analyse(
        "--!strict
        type Kind = \"game\"
        type Ok<T> = { read ok: true, read value: T }
        local function ok<T>(value: T): Ok<T>
            return { ok = true, value = value }
        end
        local function decode(fields: { [string]: unknown }): Ok<Kind>?
            local kind = fields.kind
            if kind ~= \"game\" then return nil end
            return ok(kind)
        end
        type RegisteredKind = Kind | \"other\"
        local function registered(kinds: { [string]: RegisteredKind }): Ok<Kind>?
            local kind = kinds.kind
            if kind ~= \"game\" then return nil end
            return ok(kind)
        end
        print(decode({ kind = \"game\" }), registered({ kind = \"game\" }))",
    );
    assert!(messages(&analysis).is_empty(), "{:?}", messages(&analysis));
}

#[test]
fn named_field_distinguishes_record_from_list() {
    let (env, analysis) = analyse(
        "--!strict\ntype Element = { kind: \"element\", name: string }\ntype Child = Element | { Child }\nlocal function f(child: Child)\n\tif child.kind == \"element\" then\n\t\tlocal record = child\n\t\tprint(record)\n\telse\n\t\tlocal list = child\n\t\tprint(list)\n\tend\nend",
    );
    assert_eq!(messages(&analysis), Vec::<String>::new());
    assert_eq!(local(&env, &analysis, "record"), "Element");
    assert_eq!(local(&env, &analysis, "list"), "{ Child }");
    let (_, records) = analyse(
        "--!strict\ntype A = { kind: \"a\" }\ntype B = { other: number }\nlocal function f(x: A | B)\n\tprint(x.kind)\nend",
    );
    assert!(
        messages(&records)
            .iter()
            .any(|message| message.contains("not a field of every variant")),
        "{:?}",
        messages(&records)
    );
}

#[test]
fn intersection_of_tables_is_one_record() {
    let (_, analysis) = analyse(
        "--!strict\ntype A = { read a: () -> number }\ntype B = { read b: (x: string) -> () }\ntype Want = { read a: () -> number, read b: (string) -> () }\nlocal function f(x: A & B & { read c: boolean }): Want\n\treturn x\nend\nprint(f)",
    );
    assert!(messages(&analysis).is_empty(), "{:?}", messages(&analysis));
    let (_, missing) = analyse(
        "--!strict\ntype A = { read a: number }\ntype B = { read b: string }\ntype Want = { read a: number, read z: boolean }\nlocal function f(x: A & B): Want\n\treturn x\nend\nprint(f)",
    );
    assert!(
        messages(&missing)
            .iter()
            .any(|message| message.contains("could not be converted")),
        "{:?}",
        messages(&missing)
    );
}

#[test]
fn literal_inside_argument_type_stays_exact() {
    let (env, analysis) = analyse(
        "--!strict\ntype Kind = \"game\"\ntype Ok<T> = { read ok: true, read value: T }\nlocal function within<T>(decoded: Ok<T>): Ok<T> return decoded end\nlocal kind: Ok<Kind> = { ok = true, value = \"game\" }\nlocal kept = within(kind)\nlocal exact: Kind = kept.value\nlocal function state<T>(initial: T | (() -> T)): T return initial :: T end\nlocal flag = state(false)\nprint(exact, flag)",
    );
    assert!(messages(&analysis).is_empty(), "{:?}", messages(&analysis));
    assert_eq!(local(&env, &analysis, "flag"), "boolean");
}

#[test]
fn missing_field_of_intersection_is_reported() {
    let (_, analysis) = analyse(
        "--!strict\ntype A = { read a: number }\ntype B = { read b: string }\nlocal function f(x: A & B): number\n\treturn x.a + #x.b + x.c\nend\nprint(f)",
    );
    let found = messages(&analysis);
    assert_eq!(found.len(), 1, "{found:?}");
    assert!(found[0].contains("'c' is not a field of"), "{found:?}");
}

#[test]
fn record_mismatch_names_field() {
    let (_, analysis) = analyse(
        "--!strict\ntype Want = { read a: number, read b: { read c: string } }\nlocal function f(x: { a: number, b: { c: number } }, y: { a: number }): (Want, Want)\n\treturn x, y\nend\nprint(f)",
    );
    let found = messages(&analysis);
    assert!(
        found
            .iter()
            .any(|m| m.contains("its 'b' is") && m.contains("its 'c' is 'number', not 'string'")),
        "{found:?}"
    );
    assert!(
        found.iter().any(|m| m.contains("it has no 'b'")),
        "{found:?}"
    );
}

#[test]
fn field_of_literal_keyed_indexer_reads_value() {
    let (env, analysis) = analyse(
        "--!strict
        type Category = 'zero' | 'one' | 'other'
        local cases: { [Category]: { number } } = {}
        local named: { ['only']: number } = { only = 1 }
        local other = cases.other
        local only = named.only
        local wrong = named.another
        print(other, only, wrong)",
    );
    assert_eq!(local(&env, &analysis, "other"), "{ number }");
    assert_eq!(local(&env, &analysis, "only"), "number");
    let found = messages(&analysis);
    assert!(
        found.iter().any(|message| message.contains("another")),
        "a field the key does not admit is reported: {found:?}"
    );
}

#[test]
fn explicit_type_arguments_bind_generic_packs() {
    let (env, analysis) = analyse(
        "--!strict
        local function make<T...>(name: string): (T...) -> ()
            return function(...: T...) end
        end
        local fire = make<<(number)>>('one')
        local both = make<<(number, string)>>('two')
        print(fire, both)",
    );
    assert!(messages(&analysis).is_empty(), "{:?}", messages(&analysis));
    assert_eq!(local(&env, &analysis, "fire"), "(number) -> ()");
    assert_eq!(local(&env, &analysis, "both"), "(number, string) -> ()");
}

#[test]
fn literal_field_infers_type_from_expected_indexer() {
    let (env, analysis) = analyse(
        "--!strict
        local answers: { [string]: (payload: { [string]: unknown }) -> boolean } = {
            ['a.b'] = function(payload) local seen = payload; return seen ~= nil end,
            plain = function(payload) local held = payload; return held ~= nil end,
        }
        print(answers)",
    );
    assert!(messages(&analysis).is_empty(), "{:?}", messages(&analysis));
    assert_eq!(local(&env, &analysis, "seen"), "{ [string]: unknown }");
    assert_eq!(local(&env, &analysis, "held"), "{ [string]: unknown }");
}

#[test]
fn tagged_literal_is_checked_against_variant() {
    let source = "--!strict
type Edit = { kind: \"flag\", key: \"a\" | \"b\", value: boolean } | { kind: \"size\", key: \"c\", value: number }
local function write(edit: Edit) end
write({ kind = \"size\", key = \"c\", value = \"big\" })
write({ kind = \"flag\", key = \"c\", value = true })
write({ kind = \"size\", key = \"c\", value = 2 })";
    let (_, analysis) = analyse(source);
    let found: Vec<(u32, String)> = analysis
        .diagnostics
        .iter()
        .map(|d| {
            (
                analysis.parsed.lines.position(d.span.start).line + 1,
                d.message.clone(),
            )
        })
        .collect();
    assert_eq!(
        found,
        [
            (
                4,
                "Type '\"big\"' could not be converted into 'number'".to_owned()
            ),
            (
                5,
                "Type '\"c\"' could not be converted into '\"a\" | \"b\"'".to_owned()
            ),
        ]
    );
}

#[test]
fn literal_return_mismatch_reports_once_at_source() {
    let source = "--!strict
type Client = { read get: () -> { ids: { number } }, read name: string }
local function make(): Client
    return {
        get = function() return { ids = { \"x\" } } end,
        name = \"n\",
    }
end
print(make)";
    let (_, analysis) = analyse(source);
    let found: Vec<(u32, String)> = analysis
        .diagnostics
        .iter()
        .map(|d| {
            (
                analysis.parsed.lines.position(d.span.start).line + 1,
                d.message.clone(),
            )
        })
        .collect();
    assert_eq!(found.len(), 1, "{found:#?}");
    assert_eq!(found[0].0, 5, "{found:#?}");
}

#[test]
fn field_mismatch_points_to_assignment() {
    let source = "--!strict
type Command<T> = { read id: string, read run: ({ read target: T }) -> () }
local function register<T>(command: Command<T>, accepts: (unknown) -> T) end
register({
    id = \"x\",
    run = function(count: number) print(count) end,
}, function(_: unknown): string return \"x\" end)";
    let (_, analysis) = analyse(source);
    let found: Vec<(u32, String)> = analysis
        .diagnostics
        .iter()
        .map(|d| {
            (
                analysis.parsed.lines.position(d.span.start).line + 1,
                d.message.clone(),
            )
        })
        .collect();
    assert_eq!(found.len(), 1, "{found:#?}");
    assert_eq!(found[0].0, 6, "{found:#?}");
    assert!(found[0].1.contains("'run'"), "{found:#?}");
}

#[test]
fn dropped_result_is_reported() {
    let source = "--!strict
type Result<T, E> = { read ok: true, read value: T } | { read ok: false, read error: E }
local function save(): Result<number, string> return { ok = true, value = 1 } end
local function log(): () end
save()
local _ = save()
local saved = save()
if not saved.ok then print(saved.error) end
log()";
    let (_, analysis) = analyse(source);
    let found: Vec<(u32, &str)> = analysis
        .diagnostics
        .iter()
        .map(|d| {
            (
                analysis.parsed.lines.position(d.span.start).line + 1,
                d.code,
            )
        })
        .collect();
    assert_eq!(found, [(5, "unused-result")]);
}

#[test]
fn conditional_tag_preserves_literals() {
    let source = "--!strict
type Op = { op: \"pause\" } | { op: \"resume\" } | { op: \"step\", frames: number }
local function send(_: Op) end
local held = true
send({ op = if held then \"resume\" else \"pause\" })
send({ op = if held then \"resume\" else \"jump\" })";
    let (_, analysis) = analyse(source);
    let lines: Vec<u32> = analysis
        .diagnostics
        .iter()
        .map(|d| analysis.parsed.lines.position(d.span.start).line + 1)
        .collect();
    assert_eq!(lines, [6], "{:#?}", analysis.diagnostics);
}

#[test]
fn files_and_window_are_typed() {
    let env = api::engine_env();
    let source = "--!strict
        local Files = game:GetService('Files')
        local saves = Files.Saves
        local text = saves:Read('a.txt')
        local info = saves:GetInfo('a.txt')
        local handle = saves:Open('log.txt', 'a')
        local window = game:GetService('Window')
        local mode = window.WindowMode
        local os = game:GetService('OS')
        local hardware = os:GetHardwareInfo()
        print(text, info, handle, mode, hardware)";
    let analysis = check(
        &env,
        &InstanceTree::new(),
        &NoModules,
        DocId(1),
        Arc::from(source),
        Arc::new(parser::parse(source)),
    );
    assert_eq!(local(&env, &analysis, "saves"), "FilePath");
    assert_eq!(local(&env, &analysis, "text"), "string");
    assert_eq!(local(&env, &analysis, "handle"), "FileHandle");
    assert_eq!(local(&env, &analysis, "mode"), "Enum.WindowMode");
    assert!(messages(&analysis).is_empty(), "{:?}", messages(&analysis));
}
