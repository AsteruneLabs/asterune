use std::fmt::Write;
use std::path::{Path, PathBuf};

fn json_files(root: &Path) -> Vec<PathBuf> {
    let mut files = Vec::new();
    for entry in std::fs::read_dir(root).expect("read locales directory") {
        let path = entry.expect("read locale entry").path();
        if path.is_dir() {
            files.extend(json_files(&path));
        } else if path
            .extension()
            .is_some_and(|extension| extension == "json")
        {
            files.push(path);
        }
    }
    files.sort();
    files
}

fn main() {
    let root = PathBuf::from(std::env::var_os("CARGO_MANIFEST_DIR").unwrap())
        .join("../../engine/assets/studio/locales")
        .canonicalize()
        .expect("Studio locales directory");
    println!("cargo::rerun-if-changed=build.rs");
    let live = asterune_astra_project::bundled::live().then_some(&root);
    let watched = match live {
        Some(root) => root.join("_meta/languages.json"),
        None => root.clone(),
    };
    println!("cargo::rerun-if-changed={}", watched.display());
    let mut languages: Vec<_> = std::fs::read_dir(&root)
        .expect("read locales")
        .map(|entry| entry.expect("read locale entry").path())
        .filter(|path| {
            path.is_dir() && !path.file_name().unwrap().to_string_lossy().starts_with('_')
        })
        .collect();
    languages.sort();
    let mut output = format!(
        "const LIVE: Option<&str> = {live:?};\n\
         pub(crate) const BUILT_IN: &[(&str, &[(&str, &str)])] = &[\n"
    );
    let mut codes = vec!["system".to_owned()];
    for language in languages {
        let code = language
            .file_name()
            .unwrap()
            .to_str()
            .expect("language code");
        codes.push(code.to_owned());
        writeln!(output, "    ({code:?}, &[").unwrap();
        let files = json_files(&language);
        assert!(
            !files.is_empty(),
            "{code} needs at least an empty common.json"
        );
        for file in files.into_iter().filter(|_| live.is_none()) {
            let namespace = file
                .strip_prefix(&language)
                .unwrap()
                .with_extension("")
                .to_string_lossy()
                .replace(['/', '\\'], ".");
            writeln!(
                output,
                "        ({namespace:?}, include_str!({:?})),",
                file.to_str().unwrap()
            )
            .unwrap();
        }
        output.push_str("    ]),\n");
    }
    output.push_str("];\n");
    codes.push("en-XA".to_owned());
    writeln!(output, "pub const LANGUAGE_CHOICES: &[&str] = &{codes:?};").unwrap();
    let out = PathBuf::from(std::env::var_os("OUT_DIR").unwrap()).join("studio_locales.rs");
    if std::fs::read_to_string(&out).ok().as_deref() != Some(output.as_str()) {
        std::fs::write(out, output).expect("write embedded locale manifest");
    }
}
