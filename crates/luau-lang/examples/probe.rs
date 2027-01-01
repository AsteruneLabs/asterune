use std::sync::Arc;

use asterune_luau_lang::*;

fn main() {
    let path = std::env::args().nth(1).expect("a file");
    let source = std::fs::read_to_string(path).expect("readable");
    let env = api::engine_env();
    let parsed = Arc::new(parse(&source));
    let tree = InstanceTree::new();
    let analysis = check(
        &env,
        &tree,
        &NoModules,
        DocId(1),
        Arc::from(source.as_str()),
        parsed,
    );
    for error in &analysis.parsed.errors {
        let at = analysis.parsed.lines.position(error.span.start);
        println!("PARSE {}:{}: {}", at.line + 1, at.column + 1, error.message);
    }
    for d in &analysis.diagnostics {
        let at = analysis.parsed.lines.position(d.span.start);
        println!(
            "{:?} {}:{} [{}] {}",
            d.severity,
            at.line + 1,
            at.column + 1,
            d.code,
            d.message
        );
    }
    for decl in &analysis.decls {
        let at = analysis.parsed.lines.position(decl.span.start);
        println!(
            "  {}:{} {} : {}",
            at.line + 1,
            at.column + 1,
            decl.name,
            display::display(&analysis.store, &env, &tree, decl.ty)
        );
    }
}
