use std::fmt::Write;
use std::path::{Path, PathBuf};

use crate::manifest;
use crate::names::ScriptKind;
use crate::package::{self, NodeKind, Package};

pub fn load(dir: &Path) -> Package {
    match manifest::read(dir) {
        Ok(Some(manifest)) => package::scan(manifest),
        Ok(None) => panic!(
            "{}: no package.json with an \"asterune\" field",
            dir.display()
        ),
        Err(error) => panic!("{error}"),
    }
}

pub fn live() -> bool {
    let embed = &asterune_env::EMBED_SCRIPTS;
    println!("cargo::rerun-if-env-changed={}", embed.name());
    if embed.string().as_deref() == Some("1") {
        return false;
    }
    let desktop = matches!(
        std::env::var("CARGO_CFG_TARGET_OS").as_deref(),
        Ok("linux" | "windows" | "macos")
    );
    let out = std::env::var_os("OUT_DIR").unwrap_or_default();
    desktop && matches!(profile_dir(Path::new(&out)), Some("debug" | "release"))
}

fn profile_dir(out: &Path) -> Option<&str> {
    out.ancestors()
        .skip_while(|dir| dir.file_name().and_then(|name| name.to_str()) != Some("build"))
        .nth(1)?
        .file_name()?
        .to_str()
}

pub fn build_script(checkout: &Path, types: &str, packages: &[(&str, &str)], file: &str) {
    println!("cargo::rerun-if-changed=build.rs");
    let live = live();
    let mut code = String::new();
    for (dir, constant) in packages {
        let generated = generate(checkout, dir, constant, types, live);
        code.push_str(&generated.code);
        code.push('\n');
        if let Some(watched) = generated.watched {
            println!("cargo::rerun-if-changed={}", watched.display());
        }
    }
    let out = Path::new(&std::env::var("OUT_DIR").expect("cargo sets OUT_DIR")).join(file);
    if asterune_platform::fs::read_to_string(&out).ok().as_deref() != Some(code.as_str()) {
        asterune_platform::fs::write(&out, code)
            .unwrap_or_else(|error| panic!("writing {}: {error}", out.display()));
    }
}

struct Generated {
    code: String,
    watched: Option<PathBuf>,
}

fn generate(checkout: &Path, dir: &str, constant: &str, types: &str, live: bool) -> Generated {
    let folder = checkout.join(dir);
    if !live {
        return Generated {
            code: rust(&load(&folder), checkout, constant, types),
            watched: Some(folder),
        };
    }
    let checkout = checkout.display().to_string();
    Generated {
        code: format!(
            "/// Package contents embedded from `{dir}` at build time.\n\
             pub const {constant}: {types}::BundledPackage =\n    \
             {types}::BundledPackage::Live {{ checkout: {checkout:?}, dir: {dir:?} }};\n"
        ),
        watched: None,
    }
}

pub fn relative(path: &Path, checkout: &Path) -> String {
    path.strip_prefix(checkout)
        .unwrap_or(path)
        .to_string_lossy()
        .replace('\\', "/")
}

pub fn class_and_side(kind: &NodeKind) -> (&str, u8) {
    match kind {
        NodeKind::Script(ScriptKind::Script(runs_on)) => ("Script", *runs_on),
        kind => (kind.class(), 0),
    }
}

pub fn rust(package: &Package, checkout: &Path, constant: &str, types: &str) -> String {
    let mut out = String::new();
    let _ = writeln!(out, "/// Embedded files for package `{}`.", package.name());
    let _ = writeln!(
        out,
        "pub const {constant}: {types}::BundledPackage = {types}::BundledPackage::Embedded({types}::PackageTree {{"
    );
    let dir = relative(package.dir(), checkout);
    let _ = writeln!(out, "    name: {:?},", package.name());
    let _ = writeln!(out, "    alias: {:?},", package.manifest.astra.alias);
    let _ = writeln!(out, "    dir: {dir:?},");
    let _ = writeln!(
        out,
        "    manifest: include_str!({:?}),",
        package.manifest.file().display().to_string()
    );
    let _ = writeln!(out, "    roots: &[");
    for mount in &package.mounts {
        let at: Vec<String> = mount
            .at
            .iter()
            .map(|segment| format!("({:?}, {:?})", segment.name, segment.class))
            .collect();
        let _ = writeln!(out, "        {types}::BundledRoot {{");
        let _ = writeln!(out, "            folder: {:?},", mount.folder);
        let _ = writeln!(out, "            at: &[{}],", at.join(", "));
        let _ = writeln!(out, "            nodes: &[");
        for node in &mount.nodes {
            let (class, runs_on) = class_and_side(&node.kind);
            let (file, source) = match &node.file {
                Some(file) => (
                    relative(file, checkout),
                    format!("include_str!({:?})", file.display().to_string()),
                ),
                None => (String::new(), "\"\"".to_owned()),
            };
            let _ = writeln!(
                out,
                "                {types}::BundledNode {{ path: {:?}, class: {class:?}, runs_on: {runs_on}, file: {file:?}, source: {types}::BundledText::Embedded({source}), id: {:?} }},",
                node.path_text(),
                package.id_of(mount, node),
            );
        }
        let _ = writeln!(out, "            ],");
        let _ = writeln!(out, "        }},");
    }
    let _ = writeln!(out, "    ],");
    let _ = writeln!(out, "}});");
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::package::tests::{scratch, write};

    #[test]
    fn rust_lists_each_root_and_includes_sources() {
        let dir = scratch("bundled");
        write(
            &dir,
            &[
                (
                    "pkg/package.json",
                    r#"{ "name": "@asterune/shell", "asterune": "*", "astra": { "roots": { "AstGui": "EngineUI/AstGui:ScreenGui" } } }"#,
                ),
                ("pkg/AstGui/Splash.client.astra", "print(1)"),
            ],
        );
        let package = load(&dir.join("pkg"));
        let code = rust(&package, &dir, "SHELL", "crate::bundled");
        assert!(
            code.contains("pub const SHELL: crate::bundled::BundledPackage"),
            "{code}"
        );
        assert!(
            code.contains(r#"at: &[("EngineUI", "EngineUI"), ("AstGui", "ScreenGui")]"#),
            "{code}"
        );
        assert!(code.contains(r#"path: "Splash", class: "Script", runs_on: 2, file: "pkg/AstGui/Splash.client.astra""#), "{code}");
        assert!(
            code.contains(r#"id: "@asterune/shell/AstGui/Splash""#),
            "{code}"
        );
        assert!(code.contains("Embedded(include_str!("), "{code}");
        asterune_platform::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn only_embedded_packages_are_watched() {
        let dir = scratch("bundled-watched");
        write(
            &dir,
            &[
                (
                    "pkg/package.json",
                    r#"{ "name": "@asterune/shell", "asterune": "*", "astra": { "roots": { "AstGui": "EngineUI/AstGui:ScreenGui" } } }"#,
                ),
                ("pkg/AstGui/Splash.client.astra", "print(1)"),
            ],
        );
        let embedded = generate(&dir, "pkg", "SHELL", "crate::bundled", false);
        assert_eq!(embedded.watched, Some(dir.join("pkg")));
        let live = generate(&dir, "pkg", "SHELL", "crate::bundled", true);
        assert_eq!(live.watched, None);
        assert!(!live.code.contains("Splash"), "{}", live.code);
        asterune_platform::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn profile_dir_is_above_build() {
        for (out, profile) in [
            (
                "/w/target/debug/build/asterune-studio-1a/out",
                Some("debug"),
            ),
            (
                "/w/target/x86_64-pc-windows-msvc/dist/build/a-1/out",
                Some("dist"),
            ),
            ("/w/out", None),
        ] {
            assert_eq!(profile_dir(Path::new(out)), profile);
        }
    }
}
