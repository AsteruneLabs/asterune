fn main() {
    let path = std::env::args().nth(1).expect("a file");
    let source = std::fs::read_to_string(path).expect("readable");
    let parsed = asterune_luau_lang::parse(&source);
    for error in &parsed.errors {
        let at = parsed.lines.position(error.span.start);
        println!("{}:{}: {}", at.line + 1, at.column + 1, error.message);
    }
    println!("{} errors", parsed.errors.len());
}
