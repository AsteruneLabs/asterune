use std::collections::BTreeMap;
use std::sync::Arc;

use asterune_luau_lang::*;

fn collect(dir: &std::path::Path, out: &mut Vec<std::path::PathBuf>) {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return;
    };
    for entry in entries.flatten() {
        let path = entry.path();
        let name = entry.file_name().to_string_lossy().into_owned();
        if path.is_dir() {
            if name == "target" || name.starts_with('.') {
                continue;
            }
            collect(&path, out);
        } else if name.ends_with(".astra") && !name.ends_with(".d.astra") {
            out.push(path);
        }
    }
}

fn main() {
    let mut args = std::env::args().skip(1);
    let dir = args.next().unwrap_or_else(|| ".".into());
    let show = args.next();
    let env = api::engine_env();
    let mut files = Vec::new();
    collect(std::path::Path::new(&dir), &mut files);
    let mut counts: BTreeMap<&str, usize> = BTreeMap::new();
    let start = std::time::Instant::now();
    for path in &files {
        let source = std::fs::read_to_string(path).unwrap_or_default();
        let parsed = Arc::new(parse(&source));
        let analysis = check(
            &env,
            &InstanceTree::new(),
            &NoModules,
            DocId(1),
            Arc::from(source.as_str()),
            parsed,
        );
        for diagnostic in &analysis.diagnostics {
            *counts.entry(diagnostic.code).or_default() += 1;
            if show.as_deref() == Some(diagnostic.code) {
                let at = analysis.parsed.lines.position(diagnostic.span.start);
                println!("{}:{}: {}", path.display(), at.line + 1, diagnostic.message);
            }
        }
    }
    eprintln!("{} files in {:?}: {counts:?}", files.len(), start.elapsed());
}
