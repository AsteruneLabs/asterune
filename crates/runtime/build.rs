use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;

fn main() {
    let scene = Path::new("src/world_api");
    println!("cargo::rerun-if-changed=src/world_api");
    println!("cargo::rerun-if-changed=src/world_api.rs");
    let mut gates: BTreeMap<String, String> = BTreeMap::new();
    let mut pending: Option<String> = None;
    for line in std::fs::read_to_string("src/world_api.rs")
        .expect("src/world_api.rs")
        .lines()
    {
        let line = line.trim();
        if line.starts_with("#[cfg(") {
            pending = Some(line.to_owned());
            continue;
        }
        let module = line
            .strip_prefix("pub mod ")
            .or_else(|| line.strip_prefix("mod "))
            .and_then(|rest| rest.strip_suffix(';'));
        if let (Some(module), Some(gate)) = (module, pending.take()) {
            gates.insert(module.to_owned(), gate);
        } else if !line.starts_with("#[") {
            pending = None;
        }
    }
    let mut families: BTreeMap<String, Option<String>> = BTreeMap::new();
    let mut files: Vec<_> = std::fs::read_dir(scene)
        .expect("src/world_api")
        .flatten()
        .map(|entry| entry.path())
        .filter(|path| path.extension().is_some_and(|extension| extension == "rs"))
        .collect();
    files.sort();
    for path in files {
        let module = path.file_stem().unwrap().to_string_lossy().into_owned();
        let text = std::fs::read_to_string(&path).unwrap_or_default();
        for line in text.lines() {
            if line.trim_start().starts_with("//") {
                continue;
            }
            if let Some(rest) = line.split("family = \"").nth(1) {
                let name = rest.split('"').next().unwrap().to_owned();
                families.insert(name, gates.get(&module).cloned());
            }
        }
    }
    let mut out = String::from(
        "/// API families from `src/world_api`, sorted by name.\n\
         pub const FAMILIES: &[&Family] = &[\n",
    );
    let mut seen = BTreeSet::new();
    for (name, gate) in &families {
        let constant = name.replace('.', "_").to_uppercase();
        assert!(seen.insert(constant.clone()), "two families are {constant}");
        if let Some(gate) = gate {
            out.push_str(&format!("    {gate}\n"));
        }
        out.push_str(&format!("    &super::{constant},\n"));
    }
    out.push_str("];\n");
    let target = Path::new(&std::env::var("OUT_DIR").unwrap()).join("families.rs");
    if std::fs::read_to_string(&target).ok().as_deref() != Some(out.as_str()) {
        std::fs::write(target, out).expect("write families.rs");
    }
}
