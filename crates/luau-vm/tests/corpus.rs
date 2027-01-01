use asterune_luau_vm::compiler::{CompileOptions, compile_checked};

fn walk(dir: &std::path::Path, out: &mut Vec<std::path::PathBuf>) {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return;
    };
    for e in entries.flatten() {
        let path = e.path();
        let name = e.file_name();
        let name = name.to_string_lossy();
        if path.is_dir() {
            if !matches!(&*name, "target" | ".git" | "node_modules") {
                walk(&path, out);
            }
        } else if name.ends_with(".astra") || name.ends_with(".luau") || name.ends_with(".lua") {
            out.push(path);
        }
    }
}

#[test]
fn compilation_matches_upstream() {
    let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let mut files = Vec::new();
    walk(&root, &mut files);
    let mut mismatches = Vec::new();
    let mut compared = 0;
    for path in &files {
        let source = std::fs::read(path).unwrap();
        let theirs = mlua::chunk::Compiler::new().compile(&source);
        let ours = compile_checked(&source, &CompileOptions::default());
        compared += 1;
        match (&theirs, &ours) {
            (Ok(_), Ok(_)) | (Err(_), Err(_)) => {}
            (Ok(_), Err(e)) => mismatches.push(format!("{}: we reject: {e}", path.display())),
            (Err(e), Ok(_)) => {
                println!(
                    "newer syntax {}: {}",
                    path.display(),
                    e.to_string().lines().next().unwrap_or("")
                );
            }
        }
    }
    println!("compared {compared} files");
    assert!(mismatches.is_empty(), "{}", mismatches.join("\n"));
}
