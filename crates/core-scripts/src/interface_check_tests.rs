use std::path::{Path, PathBuf};

use asterune_astra_project::discover::{Registry, discover};
use asterune_astra_project::program::program;
use asterune_luau_lang::{DocId, Severity};

fn checkout() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../..")
}

fn registry() -> Registry {
    let mut packages = Vec::new();
    for dir in ["engine/assets/scripts", "engine/packages/asterune"] {
        let found = discover(&checkout().join(dir));
        assert!(found.errors.is_empty(), "{:?}", found.errors);
        packages.extend(found.packages);
    }
    Registry::new(packages)
}

#[test]
fn interface_packages_check_strictly() {
    let registry = registry();
    let mut found = Vec::new();
    for name in ["@asterune/game-ui", "@asterune/core"] {
        let package = registry.find(name).expect("a package of the interface");
        let mut next = 0;
        let program = program(package, &registry, &mut |_: &Path| {
            next += 1;
            DocId(next)
        });
        let workspace = program.workspace(asterune_luau_lang::api::shared_engine_env(), &|file| {
            std::fs::read_to_string(file).expect("a readable module")
        });
        assert!(program.own().count() > 0, "{name} has modules");
        for document in program.own() {
            let analysis = workspace.analysis(document.doc).expect("checked");
            found.extend(
                analysis
                    .diagnostics
                    .iter()
                    .filter(|diagnostic| diagnostic.severity != Severity::Hint)
                    .map(|diagnostic| {
                        let line = analysis.parsed.lines.position(diagnostic.span.start).line + 1;
                        format!("{}:{line}: {}", document.name, diagnostic.message)
                    }),
            );
        }
    }
    assert!(found.is_empty(), "{}", found.join("\n"));
}

#[test]
fn in_game_interface_requires_no_studio_library() {
    let registry = registry();
    for name in [
        "@asterune/game-ui",
        "@asterune/core",
        "@asterune/hud",
        "@asterune/vr",
    ] {
        let package = registry.find(name).expect("a package of the interface");
        for file in package.files() {
            let source = std::fs::read_to_string(file).expect("a readable module");
            assert!(
                !source.contains("@asterune/ui\"") && !source.contains("AsteruneUI"),
                "{} uses Studio's library",
                file.display()
            );
        }
    }
}
