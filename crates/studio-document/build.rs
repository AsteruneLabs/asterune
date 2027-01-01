use std::fmt::Write;
use std::path::PathBuf;

fn main() {
    let root = PathBuf::from(std::env::var_os("CARGO_MANIFEST_DIR").unwrap())
        .join("../../engine/assets/studio/locales/en");
    println!("cargo::rerun-if-changed=build.rs");
    let live = asterune_astra_project::bundled::live().then_some(&root);
    if live.is_none() {
        println!("cargo::rerun-if-changed={}", root.display());
    }
    let mut files: Vec<_> = std::fs::read_dir(&root)
        .expect("read English catalogs")
        .map(|entry| entry.expect("read catalog").path())
        .filter(|path| {
            path.extension()
                .is_some_and(|extension| extension == "json")
        })
        .collect();
    files.sort();
    if live.is_some() {
        files.clear();
    }
    let mut output = format!("const LIVE: Option<&str> = {live:?};\nconst ENGLISH: &[&str] = &[\n");
    for file in files {
        writeln!(
            output,
            "    include_str!({:?}),",
            file.canonicalize().unwrap()
        )
        .unwrap();
    }
    output.push_str("];\n");
    let path = PathBuf::from(std::env::var_os("OUT_DIR").unwrap()).join("english.rs");
    if std::fs::read_to_string(&path).ok().as_deref() != Some(output.as_str()) {
        std::fs::write(path, output).expect("write English catalog manifest");
    }
}
