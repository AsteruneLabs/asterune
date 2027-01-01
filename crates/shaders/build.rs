use std::path::{Path, PathBuf};

fn main() {
    println!("cargo::rustc-check-cfg=cfg(live_shaders)");
    println!("cargo::rerun-if-changed=build.rs");
    println!("cargo::rerun-if-env-changed=ASTERUNE_EMBED_SHADERS");
    let out = PathBuf::from(std::env::var_os("OUT_DIR").unwrap());
    if live(&out) {
        println!("cargo::rustc-cfg=live_shaders");
        std::fs::write(out.join("builtin_shaders.rs"), "&[]\n").unwrap();
    } else {
        builtin_shaders(&out);
    }
}

fn live(out: &Path) -> bool {
    if std::env::var("ASTERUNE_EMBED_SHADERS").is_ok_and(|value| value == "1") {
        return false;
    }
    let desktop = matches!(
        std::env::var("CARGO_CFG_TARGET_OS").as_deref(),
        Ok("linux" | "windows" | "macos")
    );
    let profile = out
        .ancestors()
        .skip_while(|dir| dir.file_name().and_then(|name| name.to_str()) != Some("build"))
        .nth(1)
        .and_then(Path::file_name)
        .and_then(|name| name.to_str());
    desktop && matches!(profile, Some("debug" | "release"))
}

fn builtin_shaders(out: &Path) {
    let root = PathBuf::from(std::env::var_os("CARGO_MANIFEST_DIR").unwrap())
        .join("../render/src/shaders");
    let root = root.canonicalize().unwrap_or(root);
    println!("cargo::rerun-if-changed={}", root.display());
    let mut found = Vec::new();
    let mut stack = vec![root.clone()];
    while let Some(dir) = stack.pop() {
        println!("cargo::rerun-if-changed={}", dir.display());
        let Ok(entries) = std::fs::read_dir(&dir) else {
            continue;
        };
        for entry in entries.flatten() {
            let path = entry.path();
            if path.is_dir() {
                stack.push(path);
            } else if path.extension().is_some_and(|ext| ext == "wgsl") {
                let id = path
                    .strip_prefix(&root)
                    .unwrap()
                    .with_extension("")
                    .to_string_lossy()
                    .replace('\\', "/");
                found.push((id, path));
            }
        }
    }
    found.sort();
    let mut text = String::from("&[\n");
    for (id, path) in found {
        text.push_str(&format!(
            "    ({id:?}, include_str!({:?})),\n",
            path.display().to_string()
        ));
    }
    text.push_str("]\n");
    std::fs::write(out.join("builtin_shaders.rs"), text).unwrap();
}
