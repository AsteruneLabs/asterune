use super::*;
use crate::parser;

const DEFS: &str = include_str!("../../defs/astra.d.astra");

fn problems(source: &str) -> Vec<String> {
    let env = build_env(&[("astra.d.astra", DEFS)]);
    let source = format!("--!strict\n{source}");
    let parsed = Arc::new(parser::parse(&source));
    let analysis = check(
        &env,
        &InstanceTree::new(),
        &NoModules,
        DocId(1),
        Arc::from(source.as_str()),
        parsed,
    );
    analysis
        .diagnostics
        .iter()
        .filter(|diagnostic| diagnostic.severity != Severity::Hint)
        .map(|diagnostic| format!("{}: {}", diagnostic.code, diagnostic.message))
        .collect()
}

fn local_type(source: &str, name: &str) -> String {
    let env = build_env(&[("astra.d.astra", DEFS)]);
    let source = format!("--!strict\n{source}");
    let parsed = Arc::new(parser::parse(&source));
    let analysis = check(
        &env,
        &InstanceTree::new(),
        &NoModules,
        DocId(1),
        Arc::from(source.as_str()),
        parsed,
    );
    let decl = analysis
        .decls
        .iter()
        .find(|decl| decl.name == name)
        .unwrap_or_else(|| panic!("no local {name}"));
    crate::display::display(&analysis.store, &env, &InstanceTree::new(), decl.ty)
}

#[track_caller]
fn clean(source: &str) {
    let found = problems(source);
    assert!(
        found.is_empty(),
        "expected no problems in\n{source}\nfound {found:#?}"
    );
}

#[track_caller]
fn rejects(source: &str, code: &str, fragment: &str) {
    let found = problems(source);
    assert!(
        found
            .iter()
            .any(|problem| problem.starts_with(&format!("{code}:")) && problem.contains(fragment)),
        "expected {code} mentioning {fragment:?} in\n{source}\nfound {found:#?}"
    );
}

#[test]
fn unknown_has_no_members() {
    rejects(
        "local function f(x: unknown) return x.name end",
        "unknown-member",
        "unknown",
    );
    rejects(
        "local function f(x: unknown) x.name = 1 end",
        "unknown-member",
        "unknown",
    );
    rejects(
        "local function f(x: unknown) return x() end",
        "not-callable",
        "unknown",
    );
}

#[test]
fn table_check_reports_unknown_fields() {
    clean(
        "local function f(x: unknown): unknown\n\
         \tif type(x) == \"table\" then\n\
         \t\treturn x.name\n\
         \tend\n\
         \treturn nil\n\
         end",
    );
    assert_eq!(
        local_type(
            "local function f(x: unknown)\n\
             \tif type(x) == \"table\" then\n\
             \t\tlocal name = x.name\n\
             \t\tlocal nested = x.a.b\n\
             \tend\n\
             end",
            "name"
        ),
        "unknown"
    );
    rejects(
        "local function f(x: unknown): string\n\
         \tif type(x) == \"table\" then\n\
         \t\treturn x.name\n\
         \tend\n\
         \treturn \"\"\n\
         end",
        "type-mismatch",
        "unknown",
    );
}

#[test]
fn type_guard_narrows_unknown() {
    clean(
        "local function f(x: unknown): string?\n\
         \tif type(x) == \"string\" then\n\
         \t\treturn x\n\
         \tend\n\
         \treturn nil\n\
         end",
    );
}

#[test]
fn record_needs_required_fields() {
    rejects(
        "type Row = { id: number, name: string }\nlocal r: Row = {}",
        "type-mismatch",
        "Row",
    );
    rejects(
        "type Row = { id: number, name: string }\nlocal r: Row = { id = 1 }",
        "type-mismatch",
        "Row",
    );
    clean("type Row = { id: number, name: string? }\nlocal r: Row = { id = 1 }");
    clean("type Bag = { [string]: number }\nlocal b: Bag = {}");
}

#[test]
fn parameters_are_contravariant() {
    rejects(
        "local f: (number) -> () = function(x: string) end",
        "type-mismatch",
        "",
    );
    rejects(
        "local function each(f: (number) -> ()) f(1) end\neach(function(x: string) end)",
        "type-mismatch",
        "",
    );
    clean("local f: (number) -> () = function(x: number?) end");
    clean("local function each(f: (number) -> ()) f(1) end\neach(function(x) end)");
}

#[test]
fn returns_are_covariant() {
    rejects(
        "local f: (string) -> number = function(x: string): string return x end",
        "type-mismatch",
        "",
    );
    rejects(
        "local f: () -> number = function() return \"no\" end",
        "type-mismatch",
        "",
    );
    clean("local f: () -> number? = function(): number return 1 end");
    rejects(
        "local f: () -> (number, string) = function(): number return 1 end",
        "type-mismatch",
        "",
    );
    clean("local f: () -> (number, string?) = function(): number return 1 end");
}

#[test]
fn arity_counts() {
    clean("local f: (number, string) -> () = function(x: number) end");
    rejects(
        "local f: () -> () = function(x: number) end",
        "type-mismatch",
        "",
    );
    clean("local f: () -> () = function(x: number?) end");
    clean("local f: (...number) -> () = function(a: number, b: number) end");
}

const RESULT: &str = "type Ok<T> = { read ok: true, read value: T }\n\
type Err<E> = { read ok: false, read error: E }\n\
type Result<T, E> = Ok<T> | Err<E>\n";

#[test]
fn result_literal_infers_result_type() {
    clean(&format!(
        "{RESULT}local function make(): Result<number, string> return {{ ok = true, value = 1 }} end\n\
         local function fail(): Result<number, string> return {{ ok = false, error = \"no\" }} end"
    ));
    rejects(
        &format!(
            "{RESULT}local function make(): Result<number, string> return {{ ok = true, error = \"no\" }} end"
        ),
        "type-mismatch",
        "",
    );
    rejects(
        &format!(
            "{RESULT}local function make(): Result<number, string> return {{ ok = true, value = \"no\" }} end"
        ),
        "type-mismatch",
        "",
    );
}

#[test]
fn checking_ok_narrows_whole_result() {
    clean(&format!(
        "{RESULT}local function use(r: Result<number, string>): number\n\
         \tif r.ok then\n\
         \t\tlocal v: number = r.value\n\
         \t\treturn v\n\
         \telse\n\
         \t\tlocal e: string = r.error\n\
         \t\treturn #e\n\
         \tend\n\
         end"
    ));
    clean(&format!(
        "{RESULT}local function use(r: Result<number, string>): number\n\
         \tif not r.ok then return 0 end\n\
         \treturn r.value\n\
         end"
    ));
    rejects(
        &format!(
            "{RESULT}local function use(r: Result<number, string>): number return r.value end"
        ),
        "unknown-member",
        "value",
    );
    rejects(
        &format!(
            "{RESULT}local function use(r: Result<number, string>): string\n\
             \tif r.ok then return r.error end\n\
             \treturn \"\"\n\
             end"
        ),
        "unknown-member",
        "error",
    );
}

const SHAPE: &str =
    "type Shape = { kind: \"circle\", radius: number } | { kind: \"square\", side: number }\n";

#[test]
fn checking_kind_narrows_whole_value() {
    clean(&format!(
        "{SHAPE}local function area(s: Shape): number\n\
         \tif s.kind == \"circle\" then\n\
         \t\treturn s.radius * s.radius\n\
         \tend\n\
         \treturn s.side * s.side\n\
         end"
    ));
    clean(&format!(
        "{SHAPE}local function area(s: Shape): number\n\
         \tif s.kind ~= \"square\" then return s.radius end\n\
         \treturn s.side\n\
         end"
    ));
    rejects(
        &format!(
            "{SHAPE}local function area(s: Shape): number\n\
             \tif s.kind == \"circle\" then return s.side end\n\
             \treturn 0\n\
             end"
        ),
        "unknown-member",
        "side",
    );
    assert_eq!(
        local_type(
            &format!(
                "{SHAPE}local function f(s: Shape)\n\
                 \tif s.kind == \"circle\" then return end\n\
                 \tif s.kind == \"square\" then return end\n\
                 \tlocal left = s\n\
                 end"
            ),
            "left"
        ),
        "never"
    );
}

#[test]
fn dictionaries_and_literals_survive_discrimination() {
    clean(
        "local edit: { [string]: any }? = nil\n\
         local function f() if edit and edit.focusPending then edit.focusPending = false end end",
    );
    clean(
        "local state = { open = false }\n\
         local function f() if state.open then state.open = false end end",
    );
}

#[test]
fn generics_are_fixed_inside_definition() {
    clean("local function id<T>(x: T): T return x end\nlocal n: number = id(1)");
    rejects(
        "local function bad<T>(x: T): number return x end",
        "type-mismatch",
        "",
    );
    rejects(
        "local function bad<T>(x: T): T return 1 end",
        "type-mismatch",
        "",
    );
    rejects(
        "local function bad<T>(x: T) return x.name end",
        "unknown-member",
        "",
    );
    clean(
        "local function keep<T>(x: T): T? if math.random() > 0.5 then return x end return nil end",
    );
}

#[test]
fn and_then_composes_errors() {
    let source = format!(
        "{RESULT}\
         type Boom = {{ kind: \"Boom\" }}\n\
         type Bust = {{ kind: \"Bust\" }}\n\
         local function andThen<T, U, E, F>(r: Result<T, E>, f: (T) -> Result<U, F>): Result<U, E | F>\n\
         \tif r.ok then return f(r.value) end\n\
         \treturn r\n\
         end\n\
         local start: Result<number, Boom> = {{ ok = true, value = 1 }}\n\
         local chained = andThen(start, function(n: number): Result<string, Bust>\n\
         \treturn {{ ok = true, value = tostring(n) }}\n\
         end)\n\
         local both: Result<string, Boom | Bust> = chained\n"
    );
    clean(&source);
    rejects(
        &format!("{source}local only: Result<string, Boom> = chained\n"),
        "type-mismatch",
        "",
    );
}

#[test]
fn generic_binding_preserves_adjacent_types() {
    assert_eq!(
        local_type(
            "local function useState<T>(initial: T | (() -> T)): T return (nil :: any) end\n\
             local size = useState(1)\nlocal made = useState(function() return \"x\" end)",
            "size"
        ),
        "number"
    );
}

#[test]
fn library_generics_infer_from_context() {
    clean(
        "type Item = { score: number }\n\
         local items: { Item } = table.create(4)\n\
         table.sort(items, function(a, b) return a.score > b.score end)\n\
         table.insert(items, 1, { score = 2 })\n\
         table.insert(items, { score = 3 })",
    );
    rejects(
        "type Item = { score: number }\n\
         local items: { Item } = {}\n\
         table.sort(items, function(a, b) return a.name > b.name end)",
        "unknown-member",
        "name",
    );
}

#[test]
fn assertion_must_widen_or_narrow() {
    clean("local x: number? = 1\nlocal y = x :: number");
    clean("local s = \"a\" :: string\nlocal u = s :: unknown");
    clean("local function f(x: unknown) return x :: string end");
    rejects("local x = 1\nlocal y = x :: string", "type-assertion", "");
    rejects(
        "type Row = { id: number }\nlocal r: Row = { id = 1 }\nlocal s = r :: { name: string }",
        "type-assertion",
        "",
    );
}

#[test]
fn frozen_table_is_read_only() {
    rejects(
        "local t = table.freeze({ x = 1 })\nt.x = 2",
        "read-only",
        "x",
    );
    rejects(
        "local t = table.freeze({ 1, 2 })\nt[1] = 3",
        "read-only",
        "",
    );
    rejects(
        "local t = table.freeze({ x = 1 })\nlocal w: { x: number } = t",
        "type-mismatch",
        "",
    );
    clean(
        "local t = table.freeze({ x = 1 })\nlocal r: { read x: number } = t\nlocal n: number = t.x",
    );
    clean("local t = table.freeze({ inner = { x = 1 } })\nt.inner.x = 2");
}

#[test]
fn read_fields_cannot_be_written() {
    rejects(
        "type Snapshot = { read count: number }\nlocal s: Snapshot = { count = 1 }\ns.count = 2",
        "read-only",
        "count",
    );
}

#[test]
fn try_unwraps_and_returns_error() {
    let decode = format!(
        "{RESULT}type DecodeError = {{ kind: \"DecodeError\", path: string }}\n\
         local function field(raw: unknown): Result<number, DecodeError>\n\
         \tif type(raw) == \"number\" then return {{ ok = true, value = raw }} end\n\
         \treturn {{ ok = false, error = {{ kind = \"DecodeError\", path = \"x\" }} }}\n\
         end\n"
    );
    clean(&format!(
        "{decode}local function pair(a: unknown, b: unknown): Result<number, DecodeError>\n\
         \tlocal x = try field(a)\n\
         \tlocal y: number = try field(b)\n\
         \treturn {{ ok = true, value = x + y }}\n\
         end"
    ));
    rejects(
        &format!("{decode}local x = try field(1)"),
        "try",
        "top of a module",
    );
    rejects(
        &format!("{decode}local function f(a: unknown) return try field(a) end"),
        "try",
        "return type written",
    );
    rejects(
        &format!(
            "{decode}type Other = {{ kind: \"Other\" }}\n\
             local function f(a: unknown): Result<number, Other>\n\
             \treturn {{ ok = true, value = try field(a) }}\n\
             end"
        ),
        "try",
        "would return",
    );
    rejects(
        &format!(
            "{decode}local function f(a: number): Result<number, DecodeError> return {{ ok = true, value = try a }} end"
        ),
        "try",
        "takes a Result",
    );
    rejects(
        &format!(
            "{decode}local function f(a: unknown): (number, string) local x = try field(a) return x, \"\" end"
        ),
        "try",
        "several",
    );
}

#[test]
fn pipelines_are_calls() {
    clean(
        "local function add(a: number, b: number): number return a + b end\n\
         local n: number = 1 |> add(2) |> add(3)",
    );
    rejects(
        "local function add(a: number, b: number): number return a + b end\n\
         local n = \"x\" |> add(2)",
        "type-mismatch",
        "",
    );
    rejects(
        "local t = { f = function(self, x) end }\nlocal y = 1 |> t:f()",
        "syntax",
        "method",
    );
}

#[test]
fn methods_compare_self_both_ways() {
    clean(
        "type Closable = { close: (self: Closable) -> () }\n\
         type Door = { open: boolean, close: (self: Door) -> () }\n\
         local door: Door = { open = true, close = function(self: Door) self.open = false end }\n\
         local thing: Closable = door",
    );
    rejects(
        "type Closable = { close: (self: Closable, force: boolean) -> () }\n\
         type Door = { close: (self: Door, force: string) -> () }\n\
         local door: Door = { close = function(self: Door, force: string) end }\n\
         local thing: Closable = door",
        "type-mismatch",
        "",
    );
}

#[test]
fn expected_result_guides_generic_call() {
    clean(&format!(
        "{RESULT}local function ok<T>(value: T): Ok<T> return table.freeze({{ ok = true, value = value }}) end\n\
         local function make<T>(): {{ T }} return {{}} end\n\
         local names = make<<string>>()\n\
         table.insert(names, \"a\")"
    ));
    rejects(
        "local function make<T>(): { T } return {} end\nlocal names = make<<string>>()\ntable.insert(names, 1)",
        "type-mismatch",
        "",
    );
}

#[test]
fn generic_results_pass_through_generic_functions() {
    clean(&format!(
        "{RESULT}local function map<T, U, E>(r: Result<T, E>, f: (T) -> U): Result<U, E>\n\
         \tif r.ok then return {{ ok = true, value = f(r.value) }} end\n\
         \treturn r\n\
         end\n\
         local function lift<V>(r: Result<number, string>, f: (number) -> V): Result<V, string>\n\
         \treturn map(r, f)\n\
         end"
    ));
}

#[test]
fn literal_comparison_narrows_unknown() {
    clean(
        "local function mode(value: unknown): \"on\" | \"off\"\n\
         \tif value == \"on\" then return value end\n\
         \treturn \"off\"\n\
         end",
    );
}

#[test]
fn generic_records_of_functions_bind_from_literal() {
    let base = "type Context<T> = { read source: string, read target: T }\n\
        type Command<T> = { read id: string, read run: (Context<T>) -> () }\n\
        local function define<T>(command: Command<T>, accepts: (unknown) -> T?) end\n\
        local function number(x: unknown): number? return if type(x) == \"number\" then x else nil end\n";
    clean(&format!(
        "{base}define({{ id = \"a\", run = function(ctx: Context<number>) end }}, number)"
    ));
    rejects(
        &format!(
            "{base}define({{ id = \"a\", run = function(ctx: Context<string>) end }}, number)"
        ),
        "type-mismatch",
        "",
    );
}

#[test]
fn overloaded_element_factory_checks_component_props() {
    let base = "type Element = { read key: unknown }\n\
        type Props = { [unknown]: unknown }\n\
        type Make = (<P>(component: (props: P) -> Element?, props: P, ...unknown) -> Element) & ((kind: string, props: Props?, ...unknown) -> Element)\n\
        local make: Make = nil :: any\n\
        type RowProps = { title: string, count: number }\n\
        local function Row(props: RowProps): Element? return nil end\n";
    clean(&format!(
        "{base}local _ = make(Row, {{ title = \"a\", count = 1 }})"
    ));
    clean(&format!("{base}local _ = make(\"Frame\", {{ Size = 1 }})"));
    rejects(
        &format!("{base}local _ = make(Row, {{ title = 1, count = 1 }})"),
        "type-mismatch",
        "'number' could not be converted into 'string'",
    );
}

#[test]
fn logical_operators_narrow_from_both_operands() {
    let base = "type F = { read kind: \"A\" } | { read kind: \"R\", read message: string } | { read kind: \"I\", read message: string }\n";
    for body in [
        "local function f(x: F): string if x.kind ~= \"R\" or x.message == \"\" then return \"\" end return x.message end",
        "local function f(x: F): string return if x.kind == \"R\" or x.kind == \"I\" then x.message else \"\" end",
        "local function f(x: F): string if x.kind == \"R\" or x.kind == \"I\" then return x.message end return \"\" end",
        "local function f(x: F): string if not (x.kind ~= \"R\" and x.kind ~= \"I\") then return x.message end return \"\" end",
    ] {
        clean(&format!("{base}{body}"));
    }
    rejects(
        &format!(
            "{base}local function f(x: F): string return if x.kind == \"R\" or x.kind == \"A\" then x.message else \"\" end"
        ),
        "unknown-member",
        "message",
    );
}

#[test]
fn literal_inequality_excludes_union_member() {
    clean(
        "local function f(x: number | false | nil): number? return if x == false then nil elseif x ~= nil then x else nil end",
    );
    clean(
        "local function f(x: { read r: number | false | nil }): number? return if x.r == false then nil elseif x.r ~= nil then x.r else nil end",
    );
    clean(
        "local function f(x: boolean | string): (true | string) if x ~= false then return x end return \"no\" end",
    );
    rejects(
        "local function f(x: number | false): number return if x ~= true then x else 0 end",
        "type-mismatch",
        "",
    );
}

#[test]
fn field_assignment_checks_value_against_field() {
    clean(
        r#"
type N = { read text: string, read tone: "warning" | "success" }
type M = { notice: N? }
local m: M = { notice = nil }
m.notice = { text = "x", tone = "warning" }
"#,
    );
    let found = problems(
        r#"
type N = { read text: string, read tone: "warning" | "success" }
type M = { notice: N? }
local m: M = { notice = nil }
m.notice = { text = "x", tone = "loud" }
"#,
    );
    assert!(
        found
            .iter()
            .any(|problem| problem.contains("'\"loud\"' could not be converted")),
        "{found:#?}"
    );
}

#[test]
fn generic_function_argument_is_instantiated_by_call() {
    let program = |props: &str| {
        format!(
            r#"
type Props<R> = {{ rows: {{ R }}, key: (R) -> string }}
local function apply<P>(component: (props: P) -> string, props: P): string
	return component(props)
end
local function Table<R>(props: Props<R>): string
	return props.key(props.rows[1])
end
local _ = apply(Table, {props})
"#
        )
    };
    clean(&program(
        "{ rows = { 1 }, key = function(n: number): string return tostring(n) end }",
    ));
    let found = problems(&program(
        "{ rows = { 1 }, key = function(s: string): string return s end }",
    ));
    assert!(!found.is_empty(), "rows of numbers with a key of strings");
}

#[test]
fn string_equality_narrows_to_literals() {
    clean(
        r#"
type Mode = "never" | "uncaught" | "all"
local function set(_mode: Mode) end
local function pick(id: string)
	if id == "never" or id == "uncaught" or id == "all" then
		set(id)
	end
end
local _ = pick
"#,
    );
    let found = problems(
        r#"
type Mode = "never" | "uncaught" | "all"
local function set(_mode: Mode) end
local function pick(id: string)
	if id == "never" or id == "sometimes" then
		set(id)
	end
end
local _ = pick
"#,
    );
    assert!(!found.is_empty(), "\"sometimes\" is not a mode");
}

#[test]
fn try_as_statement_returns_failure() {
    let flush = format!(
        "{RESULT}type DiskError = {{ kind: \"DiskError\" }}\n\
         local function flush(): Result<number, DiskError>\n\
         \treturn {{ ok = true, value = 1 }}\n\
         end\n"
    );
    clean(&format!(
        "{flush}local function save(): Result<string, DiskError>\n\
         \ttry flush()\n\
         \treturn {{ ok = true, value = \"saved\" }}\n\
         end"
    ));
    rejects(
        &format!(
            "{flush}type Other = {{ kind: \"Other\" }}\n\
             local function save(): Result<string, Other>\n\
             \ttry flush()\n\
             \treturn {{ ok = true, value = \"saved\" }}\n\
             end"
        ),
        "try",
        "would return",
    );
}

#[test]
fn generic_return_infers_nil_from_void_callback() {
    clean(
        r#"
type Instance = { Name: string }
type Vector3 = { X: number }
type Result<T, E> = { read ok: true, read value: T } | { read ok: false, read error: E }
type Edit = {
	set: (self: Edit, instance: Instance, properties: { [string]: unknown }) -> (),
}
type Failure = { read kind: "invalidLabel" } | { read kind: "callback", read cause: unknown }
type Document = {
	world: Instance,
	get: (self: Document, id: number) -> Instance?,
	read edit: <T>(self: Document, label: string, change: (Edit) -> T, options: { merge: boolean? }?) -> Result<T, Failure>,
}
type Plugin = { read document: Document, notify: (self: Plugin, text: string) -> () }
local function use(plugin: Plugin, parts: { Instance }, positions: { Vector3 }, merge: boolean?)
	local edited = plugin.document:edit("move", function(edit)
		for index, part in parts do
			edit:set(part, { Position = positions[index] })
		end
	end, { merge = merge })
	if not edited.ok then
		plugin:notify("failed")
	end
end
"#,
    );
}

#[test]
fn mismatch_names_field_through_intersections_and_optionals() {
    rejects(
        r#"
type Input = { read disabled: boolean? }
type ButtonProps = Input & { read kind: ("primary" | "ghost")? }
local function button(props: ButtonProps?) end
local kind: string = "ghost"
button({ kind = kind })
"#,
        "type-mismatch",
        "its 'kind' is 'string'",
    );
}

#[test]
fn function_mismatch_names_parameter_or_result() {
    rejects(
        r#"
type Handler = (number, string) -> boolean
local function take(_: Handler) end
take(function(a: number, b: number): boolean return a == b end)
"#,
        "type-mismatch",
        "its parameter 'b' takes 'number', not 'string'",
    );
    rejects(
        r#"
type Handler = (number) -> boolean
local function take(_: Handler) end
take(function(a: number): string return tostring(a) end)
"#,
        "type-mismatch",
        "its result 1 is 'string', not 'boolean'",
    );
}

#[test]
fn iterating_list_or_empty_table_keeps_element_type() {
    assert_eq!(
        local_type(
            "type Row = { name: string }\nlocal function f(rows: { Row }?)\n\tfor _, row in rows or {} do\n\t\tlocal found = row\n\tend\nend\n",
            "found"
        ),
        "Row"
    );
    assert_eq!(
        local_type(
            "type Row = { name: string }\nlocal function f(rows: { [string]: Row }?)\n\tfor key, row in rows or {} do\n\t\tlocal found = row\n\t\tlocal name = key\n\tend\nend\n",
            "found"
        ),
        "Row"
    );
}

#[test]
fn returned_function_infers_parameters_from_context() {
    let source = "type Props = { label: string }\ntype Setup<P> = (number) -> (P) -> string\nlocal function component<P>(setup: Setup<P>) end\ncomponent(function(count)\n\treturn function(props: Props)\n\t\treturn props.label\n\tend\nend)\ntype Make = () -> (Props) -> string\nlocal function take(make: Make) end\ntake(function()\n\treturn function(props)\n\t\tlocal label = props.label\n\t\treturn label\n\tend\nend)\n";
    assert_eq!(local_type(source, "label"), "string");
    clean(source);
}

#[test]
fn instantiated_setup_types_render() {
    let source = "type Props = { label: string }\ntype Self<P> = { props: () -> P }\nlocal function component<P>(name: string, setup: (Self<P>) -> (P) -> string): (P) -> string\n\treturn setup({ props = function(): P return (nil :: any) end })\nend\nlocal View = component<<Props>>(\"View\", function(self)\n\treturn function(props)\n\t\tlocal label = props.label\n\t\treturn label\n\tend\nend)\n";
    assert_eq!(local_type(source, "label"), "string");
}

#[test]
fn unsupported_type_function_reports_error() {
    rejects(
        "type function Keys(t)\n\treturn t\nend\nlocal x: Keys<{ a: number }> = 1\n",
        "unsupported",
        "Type functions are not supported yet",
    );
}

#[test]
fn alias_to_later_alias_keeps_type() {
    assert_eq!(
        local_type(
            "type Service = Square\ntype Square = { side: number }\nlocal function area(s: Service)\n\tlocal side = s.side\nend\n",
            "side"
        ),
        "number"
    );
}

#[test]
fn exhaustive_elseif_narrows_to_never() {
    let chain = |cases: &[&str]| {
        let ty = cases
            .iter()
            .map(|case| format!("\"{case}\""))
            .collect::<Vec<_>>()
            .join(" | ");
        let mut source = format!(
            "local function absurd(value: never): never\n\terror(\"unreachable\")\nend\nlocal function go(x: {ty})\n"
        );
        for (index, case) in cases.iter().enumerate() {
            let keyword = if index == 0 { "if" } else { "elseif" };
            source.push_str(&format!(
                "\t{keyword} x == \"{case}\" then\n\t\tprint({index})\n"
            ));
        }
        source.push_str("\telse\n\t\tabsurd(x)\n\tend\nend\ngo(\"a\")\n");
        source
    };
    clean(&chain(&["a", "b"]));
    clean(&chain(&["a", "b", "c"]));
    clean(&chain(&["a", "b", "c", "d"]));
    let missing = chain(&["a", "b"]).replace("x: \"a\" | \"b\"", "x: \"a\" | \"b\" | \"c\"");
    assert!(
        problems(&missing)
            .iter()
            .any(|problem| problem.contains("\"c\"")),
        "{:#?}",
        problems(&missing)
    );
}

#[test]
fn tagged_union_error_names_missing_variant_field() {
    rejects(
        "type Ok<T> = { read ok: true, read value: T }\ntype Err<E> = { read ok: false, read error: E }\ntype Result<T, E> = Ok<T> | Err<E>\nlocal function ok<T>(value: T): Ok<T>\n\treturn { ok = true, value = value }\nend\ntype Chrome = { read platform: string, read resize: boolean }\nlocal function chrome(): Result<Chrome, string>\n\treturn ok({ platform = \"macos\" })\nend\nchrome()\n",
        "type-mismatch",
        "it has no 'resize'",
    );
    rejects(
        "type Shape = { read kind: \"circle\", read radius: number } | { read kind: \"square\", read side: number }\nlocal s: Shape = { kind = \"square\", radius = 2 }\nprint(s)\n",
        "type-mismatch",
        "it has no 'side'",
    );
}

#[test]
fn call_binds_matching_overload() {
    let overloaded = "local g: ((number) -> number) & ((string) -> string) = nil :: any\n";
    assert_eq!(
        local_type(&format!("{overloaded}local ok, v = pcall(g, 1)\n"), "v"),
        "number"
    );
    assert_eq!(
        local_type(&format!("{overloaded}local ok, v = pcall(g, \"x\")\n"), "v"),
        "string"
    );
    rejects(
        &format!("{overloaded}local ok, v = pcall(g, true)\n"),
        "type-mismatch",
        "could not be converted",
    );
}

#[test]
fn conditional_tag_checks_each_union_variant() {
    clean(
        "type Op = { read op: \"a\" } | { read op: \"b\" }\n\
         local c = math.random() > 0.5\n\
         local v: Op = { op = if c then \"a\" else \"b\" }\n",
    );
    rejects(
        "type Op = { read op: \"a\", read x: number } | { read op: \"b\", read y: string }\n\
         local c = math.random() > 0.5\n\
         local v: Op = { op = if c then \"a\" else \"b\", x = 1 }\n",
        "type-mismatch",
        "could not be converted",
    );
}

#[test]
fn impossible_type_test_reports_error() {
    rejects(
        "type Outcome = { read kind: \"made\", read id: number } | { read kind: \"done\" }\n\
         local made: Outcome = { kind = \"done\" }\n\
         if type(made) == \"number\" then print(made) end\n",
        "impossible-type-test",
        "never \"number\"",
    );
    clean(
        "local value: number | string = 1\n\
         if type(value) == \"number\" then print(value) end\n\
         local raw: unknown = nil\n\
         if type(raw) == \"table\" then print(raw) end\n\
         local maybe: { number }? = nil\n\
         if type(maybe) == \"nil\" then print(maybe) end\n",
    );
}

#[test]
fn packed_call_preserves_tail_returns() {
    let ty = local_type(
        "local function call(): (string, ...unknown) return \"ok\" end\n\
         local packed = table.pack(call())\n\
         local second = packed[2]\n",
        "second",
    );
    assert_eq!(ty, "unknown");
}

const NODE: &str = "type Node = { read name: string, read next: Node? }\n";

#[test]
fn loop_exit_applies_condition() {
    for body in [
        "local x = find() while not x do x = find() end return x.name",
        "local x = find() while x == nil do x = find() end return x.name",
        "local x: Node? = nil repeat x = find() until x return x.name",
        "local x: Node? = nil repeat x = find() until x ~= nil return x.name",
        "local x, y = find(), find() while not x or not y do x = find() y = find() end return x.name .. y.name",
        "local x: Node? = nil repeat local done = true x = find() until done and x return x.name",
        "local x = find() while not x do for _ = 1, 3 do break end x = find() end return x.name",
        "local x = find() while not x do if find() then x = find() end end return x.name",
    ] {
        clean(&format!(
            "{NODE}local function f(find: () -> Node?): string {body} end"
        ));
    }
    clean(
        "type S = { read kind: \"wait\" } | { read kind: \"done\", read value: number }\n\
         local function f(poll: () -> S): number\n\
         local s = poll() while s.kind == \"wait\" do s = poll() end return s.value end",
    );
}

#[test]
fn loop_exit_narrows_nullable_value() {
    clean(&format!(
        "{NODE}local function f(x: Node?, find: () -> Node?): string\n\
         if x then return \"\" end while not x do x = find() end return x.name end"
    ));
    clean(&format!(
        "{NODE}local function f(x: Node?, wait: () -> ()): string\n\
         if x then return \"\" end while not x do wait() end return x.name end"
    ));
    clean(&format!(
        "{NODE}local function f(box: {{ node: Node? }}, wait: () -> ()): string\n\
         if box.node then return \"\" end repeat wait() until box.node return box.node.name end"
    ));
}

#[test]
fn loop_exit_covers_every_type_body_assigns() {
    let ty = local_type(
        "local function f(x: number | string | nil, text: () -> string?)\n\
         if type(x) == \"string\" then return end\n\
         while not x do if text() then x = text() end end\n\
         local after = x end",
        "after",
    );
    assert_eq!(ty, "number | string");
}

#[test]
fn break_skips_loop_exit_narrowing() {
    for body in [
        "local x = find() while not x do if find() then break end x = find() end return x.name",
        "local x: Node? = nil repeat x = find() do break end until x return x.name",
    ] {
        rejects(
            &format!("{NODE}local function f(find: () -> Node?): string {body} end"),
            "optional-access",
            "could be nil",
        );
    }
}

#[test]
fn until_condition_preserves_shadowed_outer_local() {
    rejects(
        &format!(
            "{NODE}local function f(x: Node?, find: () -> Node?): string\n\
             repeat local x = find() until x return x.name end"
        ),
        "optional-access",
        "could be nil",
    );
}

#[test]
fn loop_over_chain_keeps_later_nested_write() {
    clean(&format!(
        "{NODE}local function f(root: Node, again: boolean): string\n\
         local at: Node? = root while at do at = at.next end\n\
         if again then at = root end\n\
         return if at then at.name else \"\" end"
    ));
}

#[test]
fn assignment_ends_narrowing_of_unannotated_local() {
    for guard in [
        "if not x then return \"\" end",
        "while not x do x = find() end",
    ] {
        rejects(
            &format!(
                "{NODE}local function f(find: () -> Node?): string\n\
                 local x = find() {guard} x = find() return x.name end"
            ),
            "optional-access",
            "could be nil",
        );
    }
    clean(&format!(
        "{NODE}local function f(find: () -> Node?): string\n\
         local x = find() if x then return \"\" end x = find() return if x then x.name else \"\" end"
    ));
}
