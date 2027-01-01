use super::*;
use crate::lexer;

fn clean(source: &str) -> Parsed {
    let parsed = parse(source);
    assert!(
        parsed.errors.is_empty(),
        "unexpected errors in {source:?}: {:?}",
        parsed.errors
    );
    parsed
}

fn errors(source: &str) -> Vec<String> {
    parse(source)
        .errors
        .into_iter()
        .map(|error| error.message)
        .collect()
}

#[test]
fn statements() {
    clean(
        "local a, b: number = 1, 2
        local function f<T>(x: T, ...: number): (T, ...string) return x end
        function M.a.b:c(y) self.y = y end
        a += 1; b ..= 'x'
        for i = 1, 10, 2 do continue end
        for k, v in pairs(t) do break end
        while true do end
        repeat local z = 1 until z
        if a then elseif b then else end
        do end
        export type Point<T = number> = { x: T, y: T, [string]: any }
        type Fn = <A...>(A...) -> ...number
        type function Pick(t) return t end
        @native function fast() end
        local continue = 3
        continue = continue + 1
        return a",
    );
}

#[test]
fn expressions() {
    clean(
        "local x = if a then b elseif c then d else e
        local s = `hello {name}, {`nested {1 + 2}`}!`
        local t = { 1, 2; x = 3, [4] = 5, f = function(...) return ... end }
        local n = -a ^ 2 .. 'x' .. #t
        local c = (x :: any) :: number
        local m = obj:method 'str' :other { }
        local i = a.b[c].d(e)(f)",
    );
}

#[test]
fn only_variables_and_fields_are_assigned() {
    for source in ["f() = 1", "f() += 1", "(a) ..= 'x'", "a, f() = 1, 2"] {
        assert_eq!(
            errors(source),
            ["Assigned expression must be a variable or a field"],
            "{source}"
        );
    }
    clean("a = 1; a.b += 1; a[1] ..= 'x'; a.b, a[2] = 1, 2");
}

#[test]
fn precedence() {
    let parsed = clean("return 1 + 2 * 3 ^ 4 ^ 5 .. 'a' .. 'b' or not c and d");
    let StatKind::Return(values) = &parsed.chunk.block.stats[0].kind else {
        panic!("a return");
    };
    let ExprKind::Binary { op, .. } = &values[0].kind else {
        panic!("a binary");
    };
    assert_eq!(*op, BinaryOp::Or, "or binds loosest");
    let parsed = clean("return 2 ^ 3 ^ 4");
    let StatKind::Return(values) = &parsed.chunk.block.stats[0].kind else {
        panic!("a return");
    };
    let ExprKind::Binary { right, .. } = &values[0].kind else {
        panic!("a binary");
    };
    assert!(
        matches!(
            right.kind,
            ExprKind::Binary {
                op: BinaryOp::Pow,
                ..
            }
        ),
        "^ is right associative"
    );
}

#[test]
fn types() {
    clean(
        "type A = string | number? | nil
        type B = { number }
        type C = { read x: number, write y: string, ['z w']: boolean }
        type D = (number, string) -> (boolean, ...any)
        type E = typeof(setmetatable({}, {}))
        type F = M.Thing<string, (number) -> ()>
        type G = <T>(T) -> T
        type H = & { a: number } & { b: string }
        type I = ('a' | 'b')?
        type J = (...number) -> ()
        type K<T...> = (T...) -> T...
        local function f(): ((number) -> string)? return nil end
        local function g(): () return end
        local function h(): (number) -> () return nil :: any end",
    );
}

#[test]
fn definitions() {
    let parsed = clean(
        "declare game: DataModel
        declare function warn<T...>(...: T...): ()
        declare class Part extends BasePart
            Size: Vector3
            function Resize(self, normal: Enum.NormalId, delta: number): boolean
            [string]: any
        end
        declare extern type Foo with
            x: number
        end",
    );
    let kinds: Vec<_> = parsed
        .chunk
        .block
        .stats
        .iter()
        .map(|stat| std::mem::discriminant(&stat.kind))
        .collect();
    assert_eq!(kinds.len(), 4);
    let StatKind::DeclareClass {
        members,
        indexer,
        superclass,
        ..
    } = &parsed.chunk.block.stats[2].kind
    else {
        panic!("a class");
    };
    assert_eq!(members.len(), 2);
    assert!(members[1].method);
    assert!(indexer.is_some());
    assert_eq!(
        superclass.as_ref().map(|name| name.text.as_str()),
        Some("BasePart")
    );
}

#[test]
fn incomplete_member_access_preserves_parse_tree() {
    let parsed = parse("local p = world.\nlocal q = p");
    assert_eq!(parsed.errors.len(), 1, "{:?}", parsed.errors);
    let StatKind::Local { values, .. } = &parsed.chunk.block.stats[0].kind else {
        panic!("a local");
    };
    let ExprKind::Member { name, .. } = &values[0].kind else {
        panic!("a member: {:?}", values[0].kind);
    };
    assert!(name.is_missing());
    assert!(
        matches!(parsed.chunk.block.stats[1].kind, StatKind::Local { .. }),
        "the next line survives"
    );
}

#[test]
fn method_call_being_typed() {
    let parsed = parse("game:");
    assert!(!parsed.errors.is_empty());
    let StatKind::Call(call) = &parsed.chunk.block.stats[0].kind else {
        panic!("a call");
    };
    let ExprKind::Call { method, .. } = &call.kind else {
        panic!("a call expr");
    };
    assert!(method.as_ref().is_some_and(|name| name.is_missing()));
}

#[test]
fn missing_end_names_opener() {
    let messages = errors("local function f()\n  if x then\n    print(1)\nend");
    assert_eq!(messages.len(), 1, "{messages:?}");
    assert!(
        messages[0].contains("to close 'function' at line 1"),
        "{messages:?}"
    );
}

#[test]
fn garbage_is_skipped() {
    let parsed = parse("local a = 1\n) ) =\nlocal b = 2");
    assert!(!parsed.errors.is_empty());
    let locals = parsed
        .chunk
        .block
        .stats
        .iter()
        .filter(|stat| matches!(stat.kind, StatKind::Local { .. }))
        .count();
    assert_eq!(locals, 2, "both locals are read around the garbage");
}

#[test]
fn unclosed_call_keeps_arguments() {
    let parsed = parse("print(a, b");
    assert_eq!(parsed.errors.len(), 1);
    let StatKind::Call(call) = &parsed.chunk.block.stats[0].kind else {
        panic!("a call");
    };
    let ExprKind::Call { args, closed, .. } = &call.kind else {
        panic!("a call expr");
    };
    assert_eq!(args.len(), 2);
    assert!(!closed);
}

#[test]
fn deep_nesting_does_not_overflow() {
    let source = format!("return {}1{}", "(".repeat(5000), ")".repeat(5000));
    let parsed = parse(&source);
    assert!(!parsed.errors.is_empty());
}

#[test]
fn repository_parses() {
    let files = crate::repository_files::repository_astra_files();
    assert!(files.len() > 300, "found only {} files", files.len());
    let failures: Vec<String> = crate::repository_files::each_in_parallel(&files, |_, path| {
        let source = std::fs::read_to_string(path).ok()?;
        let parsed = parse(&source);
        let error = parsed.errors.first()?;
        if mlua::Compiler::new().compile(source.as_str()).is_err() {
            return None;
        }
        let position = parsed.lines.position(error.span.start);
        Some(format!(
            "{}:{}:{}: {}",
            path.display(),
            position.line + 1,
            position.column + 1,
            error.message
        ))
    })
    .into_iter()
    .flatten()
    .collect();
    assert!(
        failures.is_empty(),
        "{} of {} files failed:\n{}",
        failures.len(),
        files.len(),
        failures.join("\n")
    );
}

#[test]
fn agrees_with_astra_compiler() {
    let files = crate::repository_files::repository_astra_files();
    let per_file = crate::repository_files::each_in_parallel(&files, |index, path| {
        let mut disagreements = Vec::new();
        if path.to_string_lossy().ends_with(".d.astra") {
            return (0, disagreements);
        }
        let Ok(source) = std::fs::read_to_string(path) else {
            return (0, disagreements);
        };
        let tokens = lexer::lex(&source).tokens;
        if tokens.len() < 3 {
            return (0, disagreements);
        }
        let mut seed: u64 =
            0x2545_F491_4F6C_DD1D ^ (index as u64 + 1).wrapping_mul(0x9E37_79B9_7F4A_7C15);
        let mut next = move || {
            seed ^= seed << 13;
            seed ^= seed >> 7;
            seed ^= seed << 17;
            seed
        };
        let mut tried = 0;
        for _ in 0..12 {
            let victim = tokens[(next() as usize) % (tokens.len() - 1)];
            let (mutated, how) = if next() % 2 == 0 {
                (
                    format!(
                        "{}{}",
                        &source[..victim.span.start as usize],
                        &source[victim.span.end as usize..]
                    ),
                    format!("without {:?}", &source[victim.span.range()]),
                )
            } else {
                let other = tokens[(next() as usize) % (tokens.len() - 1)];
                (
                    format!(
                        "{} {} {}",
                        &source[..victim.span.start as usize],
                        &source[other.span.range()],
                        &source[victim.span.start as usize..]
                    ),
                    format!(
                        "with {:?} before {:?}",
                        &source[other.span.range()],
                        &source[victim.span.range()]
                    ),
                )
            };
            tried += 1;
            let ours = parse(&mutated).errors.is_empty();
            let theirs = mlua::Compiler::new().compile(&mutated).is_ok();
            if ours != theirs {
                disagreements.push(format!(
                    "{} {how} at {}: we say {}, Astra says {}",
                    path.display(),
                    victim.span.start,
                    if ours { "valid" } else { "invalid" },
                    if theirs { "valid" } else { "invalid" },
                ));
            }
        }
        (tried, disagreements)
    });
    let tried: usize = per_file.iter().map(|(tried, _)| tried).sum();
    let disagreements: Vec<String> = per_file.into_iter().flat_map(|(_, found)| found).collect();
    assert!(tried > 200);
    assert!(
        disagreements.is_empty(),
        "{} of {tried} disagree:\n{}",
        disagreements.len(),
        disagreements.join("\n")
    );
}

#[test]
fn mixed_unions_and_intersections_need_parentheses() {
    let mixed = errors("type T = { a: number } & { b: string } | nil");
    assert_eq!(mixed.len(), 1, "{mixed:?}");
    assert!(
        mixed[0].contains("Mixing union and intersection"),
        "{mixed:?}"
    );
    assert_eq!(
        errors("type T = ({ a: number } & { b: string }) | nil"),
        Vec::<String>::new()
    );
    assert!(!errors("local x: (number | string) & boolean | nil").is_empty());
    let compiled = mlua::Compiler::new().compile("type T = { a: number } & { b: string } | nil");
    assert!(compiled.is_err());
}

#[test]
fn newer_syntax_agrees_with_compiler() {
    for source in [
        "type T = { read number }",
        "type T = { write M.Item }?",
        "type T = { read: string, write value: number }",
        "type T = { read }",
        "local x = 1i",
        "local x = 0x10i",
        "local x = 0b11i",
        "local x = 1_000i",
        "local x = 1.5i",
        "local x = 1ii",
        "local x = 99999999999999999999i",
        "local x: integer = 5i",
        "const x = 1",
        "const x: number = 1",
        "const x, y = 1, 2",
        "const x, y = f()",
        "const x, y = 1",
        "const x",
        "const = 1",
        "const(1)",
        "const function f() end",
        "@native const function f() end",
        "export const x = 1",
        "export local x = 1",
        "export local x, y = 1, 2",
        "export function f() end",
        "@native export function f() end",
        "export local function f() end",
        "export const function f() end",
        "export x = 1",
        "do export local x = 1 end",
        "function g() export local x = 1 end",
        "export local x = 1 export local x = 2",
        "export local x = 1 return 1",
        "return 1",
        "do return 1 end export local x = 1",
        "if local x = f() then end",
        "if const x = f() then end",
        "if local x = f() then print(x) elseif local y = g() then print(y, x) else end",
        "if local x = f() then elseif y then elseif local z = g() then else end",
        "if a then elseif local y = g() then print(y) end",
        "if local x: number = f() then end",
        "if local x, y = f() then end",
        "if local x then end",
        "local a = if local x = 1 then x else 0",
        "local a = if const x = 1 then x else 0",
        "local a = if b then 1 elseif local x = 2 then x else 0",
        "local a = if local x = 1 then x elseif local y = 2 then y else 0",
        "local a = if local x: number = 1 then x else 0",
        "local a = if local x, y = 1 then x else 0",
        "if local x = f() end",
        "while local x = f() do end",
        "local t = f<<number>>()",
        "local t = a:f<<number>>()",
        "local t = f<<number, string>>(1)",
        "local t = f<<(number) -> string>>",
        "local t = a.b<<number>>.c",
        "local t = f<<>>()",
        "local t = a < b",
        "local t = a < < b",
        "@native function f() end",
        "@[native] function f() end",
        "@[native, checked] function f() end",
        "@[deprecated{reason = 'x'}] function f() end",
        "@[] function f() end",
        "@[native function f() end",
        "local f = @[native] function() end",
        "local x <const> = 1",
        "local x <close> = 1",
        "for i <const> = 1, 2 do end",
        "type T = { [string]: number, [number]: string }",
        "type T = { [string]: number, read [number]: string }",
        "type T = { read [string]: number, x: number }",
    ] {
        let ours = parse(source).errors.is_empty();
        let theirs = mlua::Compiler::new().compile(source).is_ok();
        assert_eq!(
            ours, theirs,
            "{source:?}: we say {ours}, the compiler says {theirs}"
        );
    }
}

#[test]
fn if_local_binds_in_body() {
    for source in [
        "if local x = 1 then local y: number = x end",
        "local a = if local x = 1 then x else 0",
        "local a = if b then 1 elseif local x = 2 then x else 0",
    ] {
        assert_eq!(errors(source), Vec::<String>::new());
    }
}

#[test]
fn number_rejects_multiple_decimal_points() {
    for source in ["local a = 2.03.0", "local a = 1..2", "f(x, .45.04)"] {
        assert!(!errors(source).is_empty(), "{source}");
        assert!(mlua::Compiler::new().compile(source).is_err(), "{source}");
    }
    assert!(errors("local a = 2.03 .. 0").is_empty());
}

#[test]
fn function_type_variadic_has_no_colon() {
    assert!(parse("type F = (...number) -> ()").errors.is_empty());
    assert!(
        parse("declare function f(...: number): ()")
            .errors
            .is_empty()
    );
    let wrong = parse("type F = (...: number) -> ()");
    assert!(
        wrong
            .errors
            .iter()
            .any(|error| error.message.contains("without a colon")),
        "{:?}",
        wrong.errors
    );
}

#[test]
fn only_function_type_parameters_accept_names() {
    assert!(parse("type F = (a: number) -> ()").errors.is_empty());
    assert!(
        parse("local function f(): (number) -> (a: string) -> () return nil :: any end")
            .errors
            .is_empty()
    );
    for source in [
        "type A = D<(T: | false)?>",
        "local function f(): (a: number) return 1 end",
    ] {
        assert!(!parse(source).errors.is_empty(), "{source} is refused");
    }
}

#[test]
fn break_and_continue_terminate_block() {
    for code in [
        "for i = 1, 3 do\n\tbreak\n\tprint(i)\nend",
        "for i = 1, 3 do\n\tcontinue\n\tprint(i)\nend",
        "local function f()\n\treturn 1\n\tprint(2)\nend",
    ] {
        assert!(
            !parse(code).errors.is_empty(),
            "{code:?} is refused, as Astra refuses it"
        );
        assert!(mlua::Compiler::new().compile(code).is_err());
    }
    for code in [
        "for i = 1, 3 do\n\tif i == 2 then\n\t\tbreak\n\tend\n\tprint(i)\nend",
        "for i = 1, 3 do\n\tif i == 2 then continue end\n\tprint(i)\nend",
        "for i = 1, 3 do\n\tbreak;\nend",
    ] {
        assert!(
            parse(code).errors.is_empty(),
            "{code:?} is fine: {:?}",
            parse(code).errors
        );
        assert!(mlua::Compiler::new().compile(code).is_ok());
    }
}
