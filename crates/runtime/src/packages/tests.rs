use std::collections::BTreeSet;
use std::path::{Path, PathBuf};
use std::process::Command;

use super::*;

thread_local! {
    static PACKAGE_ROOT: std::cell::RefCell<Option<PathBuf>> = const { std::cell::RefCell::new(None) };
}

pub(super) fn package_root() -> Option<PathBuf> {
    PACKAGE_ROOT.with_borrow(Clone::clone)
}

struct PackageRoot(Option<PathBuf>);

impl PackageRoot {
    fn install(root: &Path) -> Self {
        Self(PACKAGE_ROOT.replace(Some(root.to_owned())))
    }
}

impl Drop for PackageRoot {
    fn drop(&mut self) {
        PACKAGE_ROOT.set(self.0.take());
    }
}

fn scratch(name: &str) -> PathBuf {
    asterune_testkit::scratch(&format!("packages-{name}"))
}

fn write(path: &Path, text: &str) {
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    std::fs::write(path, text).unwrap();
}

fn project(root: &Path, language: &str, packages: &str) {
    write(
        &root.join("asterune.json"),
        &format!(
            r#"{{ "format": 1, "projectId": "p-1", "name": "P", "start": "main", "runtime": {{ "language": "{language}" }}, "packages": {packages} }}"#
        ),
    );
    write(&root.join("scenes/main.json"), r#"{ "class": "Folder" }"#);
}

fn package(root: &Path, name: &str, version: &str, extra: &str) {
    write(
        &root.join("package.json"),
        &format!(r#"{{ "name": "{name}", "version": "{version}", "asterune": "*"{extra} }}"#),
    );
    write(
        &root.join("Shared/Thing.astra"),
        &format!("return '{name} {version}'\n"),
    );
}

fn git(dir: &Path, args: &[&str]) {
    let status = Command::new("git")
        .arg("-C")
        .arg(dir)
        .args(args)
        .env("GIT_AUTHOR_NAME", "t")
        .env("GIT_AUTHOR_EMAIL", "t@example.com")
        .env("GIT_COMMITTER_NAME", "t")
        .env("GIT_COMMITTER_EMAIL", "t@example.com")
        .status()
        .unwrap();
    assert!(status.success(), "git {args:?}");
}

#[test]
fn manifests_and_dependencies_read_strictly() {
    let manifest = PackageManifest::from_json_text(
        r#"{ "name": "@me/grapple", "version": "1.2.0", "asterune": "*", "dependencies": { "@asterune/character": "^0.1",
             "@me/rope": { "git": "https://example.com/rope.git", "version": "^2" } },
             "languages": ["rust", "astra"], "permissions": ["http"] }"#,
        "t",
    )
    .unwrap();
    assert_eq!(manifest.name.to_string(), "@me/grapple");
    assert_eq!(manifest.roles, [Role::Runtime], "runtime unless said");
    assert_eq!(manifest.languages, [Language::Astra, Language::Rust]);
    let rope = &manifest.dependencies[&PackageName::parse("@me/rope").unwrap()];
    assert!(matches!(
        &rope.source,
        Source::Git {
            reference: GitRef::Newest,
            ..
        }
    ));
    let again = PackageManifest::from_json_text(&manifest.to_json().to_string(), "t").unwrap();
    assert_eq!(again, manifest);

    for (text, wanted) in [
        (
            r#"{ "name": "me/x", "version": "1.0.0" }"#,
            "not a package name",
        ),
        (
            r#"{ "name": "@me/x", "version": "one", "asterune": "*" }"#,
            "not a version",
        ),
        (
            r#"{ "name": "@me/x", "version": "1.0.0", "asterune": "*", "main": "x" }"#,
            "\"main\" is not read",
        ),
        (
            r#"{ "name": "@me/x", "version": "1.0.0", "asterune": "*", "dependencies": { "@me/y": "^1" } }"#,
            "needs a source",
        ),
        (
            r#"{ "name": "@me/x", "version": "1.0.0", "asterune": "*", "permissions": ["root"] }"#,
            "not one of the permissions",
        ),
        (
            r#"{ "name": "@me/x", "version": "1.0.0" }"#,
            "has no \"asterune\"",
        ),
        (
            r#"{ "name": "@me/x", "version": "1.0.0", "asterune": "soon" }"#,
            "not a version range",
        ),
        (
            r#"{ "name": "@me/x", "version": "1.0.0", "asterune": "*", "astra": { "mode": "loose" } }"#,
            "astra.mode",
        ),
        (
            r#"{ "name": "@me/x", "version": "1.0.0", "asterune": "*", "editor": true }"#,
            "\"editor\" is an object",
        ),
        (
            r#"{ "name": "@me/x", "version": "1.0.0", "asterune": "*", "astra": { "roots": { "src": "Shared/X" } } }"#,
            "the engine's own packages",
        ),
    ] {
        let error = PackageManifest::from_json_text(text, "t").unwrap_err();
        assert!(error.0.contains(wanted), "{text}: {error}");
    }
}

#[test]
fn path_packages_resolve_in_dependency_order_and_lock() {
    let root = scratch("paths");
    let game = root.join("game");
    project(
        &game,
        "astra",
        r#"{ "@me/grapple": { "path": "../grapple", "version": "^1" } }"#,
    );
    package(
        &root.join("grapple"),
        "@me/grapple",
        "1.2.0",
        r#", "dependencies": { "@me/rope": { "path": "../rope" } }"#,
    );
    package(&root.join("rope"), "@me/rope", "2.0.1", "");

    let resolution = update_project(&game, None).unwrap();
    let names: Vec<String> = resolution
        .packages
        .iter()
        .map(|package| package.manifest.name.to_string())
        .collect();
    assert_eq!(
        names,
        ["@me/rope", "@me/grapple"],
        "a package after what it needs"
    );
    let lock = Lock::read(&game).unwrap().unwrap();
    assert_eq!(
        lock.get(&PackageName::parse("@me/rope").unwrap())
            .unwrap()
            .source,
        LockedSource::Path("../rope".into())
    );
    assert_eq!(
        Lock::from_json_text(&lock.to_json_text(), "t").unwrap(),
        lock
    );

    let locked = resolve_project(&game).unwrap();
    assert_eq!(locked.lock(), lock);

    let mut requirements = project_requirements(&game).unwrap();
    requirements.insert(
        PackageName::parse("@me/rope").unwrap(),
        Dependency {
            source: Source::Path("../rope".into()),
            range: Some(semver::VersionReq::parse("^3").unwrap()),
            off: Vec::new(),
        },
    );
    write_requirements(&game, &requirements).unwrap();
    assert!(
        resolve_project(&game)
            .unwrap_err()
            .0
            .contains("outside the ^3 the project asks for")
    );
    let error = update_project(&game, None).unwrap_err();
    assert!(
        error.0.contains("wants ^3") && error.0.contains("2.0.1"),
        "{error}"
    );
    std::fs::remove_dir_all(root).unwrap();
}

#[test]
fn engine_provides_builtin_packages() {
    let root = scratch("built-in");
    let game = root.join("game");
    project(
        &game,
        "astra",
        r#"{ "@me/hud": { "path": "../hud" }, "@asterune/ui": "*" }"#,
    );
    package(
        &root.join("hud"),
        "@me/hud",
        "1.0.0",
        r#", "dependencies": { "@asterune/core": ">=26" }"#,
    );
    let resolution = update_project(&game, None).unwrap();
    let names: Vec<String> = resolution
        .packages
        .iter()
        .map(|package| package.manifest.name.to_string())
        .collect();
    assert_eq!(
        names,
        ["@me/hud"],
        "the engine's own packages are neither fetched nor locked"
    );
    resolve_project(&game).unwrap();

    package(
        &root.join("hud"),
        "@me/hud",
        "1.0.0",
        r#", "dependencies": { "@asterune/core": "^1" }"#,
    );
    let error = update_project(&game, None).unwrap_err();
    assert!(
        error.0.contains("@asterune/core") && error.0.contains("wants ^1"),
        "{error}"
    );
    package(
        &root.join("hud"),
        "@me/hud",
        "1.0.0",
        r#", "dependencies": { "@asterune/studio-api": "^2" }"#,
    );
    update_project(&game, None).unwrap();
    package(
        &root.join("hud"),
        "@me/hud",
        "1.0.0",
        r#", "dependencies": { "@asterune/studio-api": "^26" }"#,
    );
    let error = update_project(&game, None).unwrap_err();
    assert!(
        error.0.contains("@asterune/studio-api") && error.0.contains("wants ^26"),
        "{error}"
    );
    package(
        &root.join("hud"),
        "@me/hud",
        "1.0.0",
        r#", "dependencies": { "@asterune/core": { "path": "../core" } }"#,
    );
    let error = update_project(&game, None).unwrap_err();
    assert!(error.0.contains("comes with the engine"), "{error}");
    std::fs::remove_dir_all(root).unwrap();
}

#[test]
fn studio_api_version_is_package_version() {
    let file = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../engine/assets/studio/plugins/types/package.json");
    let json: serde_json::Value =
        serde_json::from_str(&std::fs::read_to_string(file).unwrap()).unwrap();
    let name = crate::packages::manifest::PackageName::parse("@asterune/studio-api").unwrap();
    assert_eq!(
        json["version"],
        crate::packages::manifest::built_in_version(&name).to_string()
    );
}

#[test]
fn builtin_list_matches_engine_asset_packages() {
    fn walk(dir: &Path, out: &mut Vec<String>) {
        for entry in std::fs::read_dir(dir).unwrap().flatten() {
            let path = entry.path();
            if path.is_dir() {
                walk(&path, out);
            } else if path.file_name().is_some_and(|name| name == "package.json") {
                let text = std::fs::read_to_string(&path).unwrap();
                let json: serde_json::Value = serde_json::from_str(&text).unwrap();
                out.push(json["name"].as_str().unwrap().to_owned());
            }
        }
    }
    let assets = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../engine/assets");
    let mut found = Vec::new();
    walk(&assets, &mut found);
    found.retain(|name| name != "@you/my-plugin");
    found.sort();
    assert_eq!(found, crate::packages::manifest::BUILT_IN);
}

#[test]
fn conflicts_name_both_requirers() {
    let root = scratch("conflicts");
    let game = root.join("game");
    project(
        &game,
        "astra",
        r#"{ "@me/a": { "path": "../a" }, "@me/b": { "path": "../b" } }"#,
    );
    package(
        &root.join("a"),
        "@me/a",
        "1.0.0",
        r#", "dependencies": { "@me/c": { "path": "../c", "version": "^1" } }"#,
    );
    package(
        &root.join("b"),
        "@me/b",
        "1.0.0",
        r#", "dependencies": { "@me/c": { "path": "../c", "version": "^2" } }"#,
    );
    package(&root.join("c"), "@me/c", "1.4.0", "");
    let error = update_project(&game, None).unwrap_err();
    assert!(
        error.0.contains("@me/a 1.0.0 wants ^1") && error.0.contains("@me/b 1.0.0 wants ^2"),
        "{error}"
    );

    package(&root.join("c2"), "@me/c", "1.4.0", "");
    package(
        &root.join("b"),
        "@me/b",
        "1.0.0",
        r#", "dependencies": { "@me/c": { "path": "../c2" } }"#,
    );
    let error = update_project(&game, None).unwrap_err();
    assert!(error.0.contains("a project uses one"), "{error}");

    project(&game, "astra", r#"{ "@me/r": { "path": "../r" } }"#);
    package(
        &root.join("r"),
        "@me/r",
        "1.0.0",
        r#", "languages": ["rust"]"#,
    );
    assert!(
        update_project(&game, None)
            .unwrap_err()
            .0
            .contains("ships only Rust")
    );
    project(&game, "rust", r#"{ "@me/r": { "path": "../r" } }"#);
    update_project(&game, None).unwrap();
    std::fs::remove_dir_all(root).unwrap();
}

#[test]
fn git_and_bundled_packages_come_from_cache_and_engine() {
    let root = scratch("git");
    let cache = root.join("cache");
    let bundled = root.join("bundled");
    let _paths = PackageRoot::install(&root);
    let repo = root.join("rope");
    std::fs::create_dir_all(&repo).unwrap();
    git(&repo, &["init", "--quiet", "-b", "main"]);
    for version in ["1.0.0", "1.3.0", "2.0.0"] {
        package(&repo, "@me/rope", version, "");
        git(&repo, &["add", "-A"]);
        git(&repo, &["commit", "--quiet", "-m", version]);
        git(&repo, &["tag", &format!("v{version}")]);
    }
    package(
        &bundled.join("asterune/character"),
        "@asterune/character",
        "0.1.0",
        "",
    );

    let game = root.join("game");
    let url = serde_json::to_string(&repo).unwrap();
    let url = url.trim_matches('"');
    project(
        &game,
        "astra",
        &format!(
            r#"{{ "@me/rope": {{ "git": "{url}", "version": "^1" }}, "@asterune/character": "^0.1" }}"#
        ),
    );
    let resolution = update_project(&game, None).unwrap();
    let rope = resolution
        .get(&PackageName::parse("@me/rope").unwrap())
        .unwrap();
    assert_eq!(
        rope.manifest.version.to_string(),
        "1.3.0",
        "the newest tag in range"
    );
    assert!(rope.root.starts_with(&cache), "kept in the cache");
    assert!(!rope.root.join(".git").exists());
    assert_eq!(store::content_hash(&rope.root).unwrap(), rope.locked.hash);
    let character = resolution
        .get(&PackageName::parse("@asterune/character").unwrap())
        .unwrap();
    assert_eq!(character.locked.source, LockedSource::Bundled);

    package(&repo, "@me/rope", "1.4.0", "");
    git(&repo, &["commit", "--quiet", "-am", "1.4.0"]);
    git(&repo, &["tag", "v1.4.0"]);
    let kept = update_project(&game, Some(&BTreeSet::new())).unwrap();
    assert_eq!(
        kept.get(&rope.manifest.name)
            .unwrap()
            .manifest
            .version
            .to_string(),
        "1.3.0"
    );
    let refreshed =
        update_project(&game, Some(&BTreeSet::from([rope.manifest.name.clone()]))).unwrap();
    assert_eq!(
        refreshed
            .get(&rope.manifest.name)
            .unwrap()
            .manifest
            .version
            .to_string(),
        "1.4.0"
    );

    package(
        &root.join("tie"),
        "@me/tie",
        "1.0.0",
        &format!(
            r#", "dependencies": {{ "@me/rope": {{ "git": "{url}", "version": ">=1.0.0, <1.4.0" }} }}"#
        ),
    );
    project(
        &game,
        "astra",
        &format!(
            r#"{{ "@me/rope": {{ "git": "{url}", "version": "^1" }}, "@me/tie": {{ "path": "../tie" }}, "@asterune/character": "^0.1" }}"#
        ),
    );
    let narrowed = update_project(&game, Some(&BTreeSet::new())).unwrap();
    assert_eq!(
        narrowed
            .get(&rope.manifest.name)
            .unwrap()
            .manifest
            .version
            .to_string(),
        "1.3.0"
    );

    std::fs::remove_dir_all(&repo).unwrap();
    resolve_project(&game).unwrap();
    std::fs::remove_dir_all(&cache).unwrap();
    assert!(
        resolve_project(&game)
            .unwrap_err()
            .0
            .contains("asterune package fetch")
    );
    std::fs::remove_dir_all(root).unwrap();
}

#[test]
fn ejecting_comparing_and_update_report() {
    let root = scratch("eject");
    let game = root.join("game");
    project(&game, "astra", r#"{ "@me/kit": { "path": "../kit" } }"#);
    let kit = root.join("kit");
    package(&kit, "@me/kit", "1.0.0", "");
    write(
        &kit.join("scenes/Pit/scene.json"),
        r#"{ "class": "Folder" }"#,
    );
    write(
        &kit.join("scenes/Pit/Spike.json"),
        r#"{ "class": "Folder", "id": "bbbbbbbbbbbbb" }"#,
    );
    const NAMED: &str = "ab0123456789abcdef0123456789abcd";
    const UNNAMED: &str = "cd0123456789abcdef0123456789abcd";
    write(
        &kit.join("scenes/Pit/Floor.json"),
        &format!(
            r#"{{ "class": "Folder", "id": "ddddddddddddd", "attributes": {{ "Mesh": "{NAMED}" }} }}"#
        ),
    );
    write(&kit.join(format!("blobs/ab/{NAMED}.mesh")), "mesh");
    write(&kit.join(format!("blobs/cd/{UNNAMED}.mesh")), "mesh");
    write(
        &kit.join("scenes/Pit/Rock.json"),
        r#"{ "class": "Folder", "id": "ccccccccccccc", "scene": { "source": "Boulder" } }"#,
    );
    write(&kit.join("scenes/Boulder.json"), r#"{ "class": "Folder" }"#);
    write(
        &game.join("scenes/main/Pit.json"),
        r#"{ "class": "Folder", "id": "aaaaaaaaaaaaa", "scene": { "source": "@me/kit:Pit",
             "overrides": { "bbbbbbbbbbbbb": { "name": "BigSpike" } } } }"#,
    );
    std::fs::remove_file(game.join("scenes/main.json")).unwrap();
    write(
        &game.join("scenes/main/scene.json"),
        r#"{ "class": "Folder" }"#,
    );
    update_project(&game, None).unwrap();
    assert!(eject::update_report(&game).unwrap().is_empty());
    assert_eq!(
        eject::scene_overrides(&game, &PackageName::parse("@me/kit").unwrap(), "Pit")
            .unwrap()
            .len(),
        1
    );

    std::fs::remove_file(kit.join("scenes/Pit/Spike.json")).unwrap();
    package(&kit, "@me/kit", "1.1.0", "");
    update_project(&game, None).unwrap();
    let report = eject::update_report(&game).unwrap();
    assert_eq!(report.len(), 1, "{report:?}");
    assert!(report[0].contains("bbbbbbbbbbbbb"), "{report:?}");

    let piece = eject::Piece::parse("@me/kit:Pit").unwrap();
    let ejected = eject::eject(&game, &piece, Some("pits/Pit")).unwrap();
    assert!(
        ejected
            .written
            .iter()
            .any(|file| file == "scenes/pits/Pit/scene.json"),
        "{ejected:?}"
    );
    assert!(
        game.join(format!("blobs/ab/{NAMED}.mesh")).is_file(),
        "the meshes it names come with it: {ejected:?}"
    );
    assert!(
        !game.join(format!("blobs/cd/{UNNAMED}.mesh")).exists(),
        "and no others"
    );
    assert_eq!(ejected.rewritten, ["scenes/main/Pit.json"]);
    let rock = std::fs::read_to_string(game.join("scenes/pits/Pit/Rock.json")).unwrap();
    assert!(rock.contains("\"source\": \"@me/kit:Boulder\""), "{rock}");
    let main = std::fs::read_to_string(game.join("scenes/main/Pit.json")).unwrap();
    assert!(main.contains("\"source\": \"pits/Pit\""));
    assert!(
        eject::eject(&game, &piece, Some("pits/Pit"))
            .unwrap_err()
            .0
            .contains("already")
    );
    crate::layout::read_scene_world(&game, "main").unwrap();

    let hook = eject::Piece::parse("@me/kit/Shared/Thing.astra").unwrap();
    let ejected = eject::eject(&game, &hook, None).unwrap();
    assert_eq!(ejected.written, ["Shared/Packages/@me/kit/Thing.astra"]);
    let package_name = PackageName::parse("@me/kit").unwrap();
    let (theirs, ours) = eject::compare_file(&game, &package_name, "Shared/Thing.astra").unwrap();
    assert_eq!(Some(theirs.clone()), ours);
    write(
        &game.join("Shared/Packages/@me/kit/Thing.astra"),
        "return 'mine'\n",
    );
    let (_, ours) = eject::compare_file(&game, &package_name, "Shared/Thing.astra").unwrap();
    assert_eq!(ours.as_deref(), Some("return 'mine'\n"));
    assert_eq!(
        eject::project_path(&package_name, "features/hud/Client/Bar.client.astra").unwrap(),
        "Client/Features/@me/kit/hud/Bar.client.astra"
    );
    assert!(eject::Piece::parse("@me/kit/../secrets").is_err());
    crate::blobs::flush_background();
    std::fs::remove_dir_all(root).unwrap();
}

#[test]
fn scene_copy_preserves_project_scenes() {
    let root = scratch("eject-grouping");
    let game = root.join("game");
    project(&game, "astra", r#"{ "@me/kit": { "path": "../kit" } }"#);
    let kit = root.join("kit");
    package(&kit, "@me/kit", "1.0.0", "");
    write(
        &kit.join("scenes/props/scene.json"),
        r#"{ "class": "Folder" }"#,
    );
    write(
        &kit.join("scenes/props/Foo.json"),
        r#"{ "class": "Folder", "name": "Theirs" }"#,
    );
    write(&kit.join("scenes/Cave.json"), r#"{ "class": "Folder" }"#);
    write(&kit.join("scenes/Cave.data/abc/region-0.region"), "terrain");
    write(
        &game.join("scenes/props/Foo.json"),
        r#"{ "class": "Folder", "name": "Ours" }"#,
    );
    update_project(&game, None).unwrap();
    assert!(
        !crate::layout::scene_keys(&game)
            .unwrap()
            .iter()
            .any(|key| key == "props")
    );
    let piece = eject::Piece::parse("@me/kit:props").unwrap();
    assert!(
        eject::eject(&game, &piece, None)
            .unwrap_err()
            .0
            .contains("already")
    );
    assert!(
        std::fs::read_to_string(game.join("scenes/props/Foo.json"))
            .unwrap()
            .contains("Ours")
    );
    assert!(!game.join("scenes/props/scene.json").exists());
    assert!(
        crate::layout::scene_keys(&game)
            .unwrap()
            .iter()
            .any(|key| key == "props/Foo"),
        "still found"
    );
    assert!(crate::layout::scene_key_free(&game, "props-copy"));
    assert!(
        !crate::layout::scene_key_free(&game, "props/Foo/Inner"),
        "inside a file scene's name"
    );

    let cave = eject::Piece::parse("@me/kit:Cave").unwrap();
    let ejected = eject::eject(&game, &cave, None).unwrap();
    assert!(
        ejected
            .written
            .iter()
            .any(|file| file == "scenes/Cave.data/abc/region-0.region"),
        "{ejected:?}"
    );
    std::fs::remove_dir_all(root).unwrap();
}

#[test]
fn package_build_includes_project_content() {
    let root = scratch("make");
    let game = root.join("game");
    project(&game, "astra", "{}");
    std::fs::remove_file(game.join("scenes/main.json")).unwrap();
    write(
        &game.join("scenes/main/scene.json"),
        r#"{ "class": "Folder" }"#,
    );
    write(
        &game.join("scenes/main/Door.json"),
        r#"{ "class": "Folder", "id": "aaaaaaaaaaaaa", "scene": { "source": "props/Door" } }"#,
    );
    write(
        &game.join("scenes/props/Door.json"),
        r#"{ "class": "Folder" }"#,
    );
    write(&game.join("Shared/Doors/Hinge.astra"), "return {}\n");
    let name = PackageName::parse("@me/doors").unwrap();
    let made = authoring::make_package(
        &game,
        &name,
        &["props/Door".into()],
        &["Shared/Doors".into()],
    )
    .unwrap();
    assert_eq!(made.folder, "packages/me/doors");
    assert!(
        game.join("packages/me/doors/scenes/props/Door.json")
            .is_file()
    );
    assert!(
        game.join("packages/me/doors/Shared/Doors/Hinge.astra")
            .is_file()
    );
    assert_eq!(made.rewritten, ["scenes/main/Door.json"]);
    let lock = Lock::read(&game).unwrap().unwrap();
    assert_eq!(
        lock.packages[0].source,
        LockedSource::Path("packages/me/doors".into())
    );
    let (world, _) = crate::layout::read_scene_world(&game, "main").unwrap();
    assert!(world.instances().iter().any(|node| node.name == "Door"));
    let manifest = authoring::check_package(&game.join("packages/me/doors")).unwrap();
    assert_eq!(manifest.version.to_string(), "0.1.0");
    assert!(authoring::make_package(&game, &name, &[], &["Shared/Nope".into()]).is_err());
    assert!(
        authoring::make_package(
            &game,
            &PackageName::parse("@me/other").unwrap(),
            &["main".into()],
            &[]
        )
        .unwrap_err()
        .0
        .contains("starts in")
    );
    write(
        &game.join("packages/me/doors/package.json"),
        r#"{ "name": "@me/doors", "version": "0.1.0", "asterune": "*", "features": { "hud": { "ui": ["Hud"] } } }"#,
    );
    assert!(
        authoring::check_package(&game.join("packages/me/doors"))
            .unwrap_err()
            .0
            .contains("'Hud'")
    );
    crate::blobs::flush_background();
    std::fs::remove_dir_all(root).unwrap();
}

#[test]
fn package_move_rewrites_requires() {
    let root = scratch("make-requires");
    let game = root.join("game");
    project(&game, "astra", "{}");
    write(&game.join("Shared/Util.astra"), "return {}\n");
    write(
        &game.join("Shared/Combat/init.astra"),
        "local Weapons = require(\"./Combat/Weapons\")\nlocal Util = require(\"./Util\")\nlocal Self = require(\"@shared/Combat/Weapons\")\nreturn Weapons\n",
    );
    write(
        &game.join("Shared/Combat/Weapons.astra"),
        "local Util = require(\"../Util\")\nlocal Armor = require(\"./Armor\")\nreturn {}\n",
    );
    write(&game.join("Shared/Combat/Armor.astra"), "return {}\n");
    write(
        &game.join("Server/Main.server.astra"),
        "local Combat = require(\"@shared/Combat\")\nlocal Weapons = require('@shared/Combat/Weapons')\nlocal Util = require(\"@shared/Util\")\nlocal Old = require(game.Shared.Combat)\n",
    );
    write(
        &game.join("Shared/Beside.astra"),
        "return require(\"./Combat/Armor\")\n",
    );
    let name = PackageName::parse("@me/combat").unwrap();
    let plan = authoring::plan_make(&game, &name, &[], &["Shared/Combat".into()]).unwrap();
    assert_eq!(
        plan.moves,
        [(
            "Shared/Combat".to_owned(),
            "packages/me/combat/Shared/Combat".to_owned()
        )]
    );
    let mut said: Vec<(String, usize, String, String)> = plan
        .requires
        .rewrites
        .iter()
        .map(|rewrite| {
            (
                rewrite.file.clone(),
                rewrite.line,
                rewrite.from.clone(),
                rewrite.to.clone(),
            )
        })
        .collect();
    said.sort();
    let owned = |file: &str, line: usize, from: &str, to: &str| {
        (file.to_owned(), line, from.to_owned(), to.to_owned())
    };
    let mut expected = vec![
        owned(
            "packages/me/combat/Shared/Combat/Weapons.astra",
            1,
            "../Util",
            "@shared/Util",
        ),
        owned(
            "packages/me/combat/Shared/Combat/init.astra",
            2,
            "./Util",
            "@shared/Util",
        ),
        owned(
            "packages/me/combat/Shared/Combat/init.astra",
            3,
            "@shared/Combat/Weapons",
            "@me/combat/Combat/Weapons",
        ),
        owned(
            "Server/Main.server.astra",
            1,
            "@shared/Combat",
            "@me/combat/Combat",
        ),
        owned(
            "Server/Main.server.astra",
            2,
            "@shared/Combat/Weapons",
            "@me/combat/Combat/Weapons",
        ),
        owned(
            "Shared/Beside.astra",
            1,
            "./Combat/Armor",
            "@me/combat/Combat/Armor",
        ),
    ];
    expected.sort();
    assert_eq!(said, expected);
    assert_eq!(plan.requires.by_hand.len(), 1);
    assert_eq!(plan.requires.by_hand[0].file, "Server/Main.server.astra");
    assert!(
        game.join("Shared/Combat/init.astra").is_file(),
        "a plan writes nothing"
    );

    let made = authoring::make_planned(&game, &plan).unwrap();
    assert_eq!(made.requires.len(), 6);
    let read = |path: &str| std::fs::read_to_string(game.join(path)).unwrap();
    assert_eq!(
        read("Server/Main.server.astra"),
        "local Combat = require(\"@me/combat/Combat\")\nlocal Weapons = require('@me/combat/Combat/Weapons')\nlocal Util = require(\"@shared/Util\")\nlocal Old = require(game.Shared.Combat)\n"
    );
    assert_eq!(
        read("packages/me/combat/Shared/Combat/Weapons.astra"),
        "local Util = require(\"@shared/Util\")\nlocal Armor = require(\"./Armor\")\nreturn {}\n"
    );
    assert!(
        read("packages/me/combat/Shared/Combat/init.astra")
            .starts_with("local Weapons = require(\"./Combat/Weapons\")")
    );
    std::fs::remove_dir_all(root).unwrap();
}

#[test]
fn package_is_published_by_tagging_version() {
    let root = scratch("publish");
    let kit = root.join("kit");
    package(&kit, "@me/kit", "1.0.0", "");
    let run: authoring::Run = &|command| {
        command
            .env("GIT_COMMITTER_NAME", "t")
            .env("GIT_COMMITTER_EMAIL", "t@example.com")
            .env("GIT_AUTHOR_NAME", "t")
            .env("GIT_AUTHOR_EMAIL", "t@example.com")
            .output()
    };
    let plan = authoring::plan_publish(&kit, run).unwrap();
    assert!(plan.refused.unwrap().contains("repository"));
    git(&root, &["init", "-q"]);
    let refused = authoring::plan_publish(&kit, run).unwrap().refused.unwrap();
    assert!(refused.contains("not at its root"), "{refused}");
    git(&kit, &["init", "-q"]);
    assert!(
        authoring::plan_publish(&kit, run)
            .unwrap()
            .refused
            .unwrap()
            .contains("not committed")
    );
    git(&kit, &["add", "-A"]);
    git(&kit, &["commit", "-q", "-m", "first"]);
    let plan = authoring::plan_publish(&kit, run).unwrap();
    assert_eq!(
        (plan.tag.as_str(), plan.tests, plan.refused),
        ("v1.0.0", false, None)
    );
    assert_eq!(authoring::publish(&kit, true, run).unwrap(), "v1.0.0");
    assert!(
        authoring::plan_publish(&kit, run)
            .unwrap()
            .refused
            .unwrap()
            .contains("tagged already")
    );
    assert!(authoring::publish(&kit, true, run).is_err());
    std::fs::remove_dir_all(root).unwrap();
}

#[test]
fn package_scripts_and_features_toggle_in_project_files() {
    let root = scratch("switches");
    let game = root.join("game");
    let kit = root.join("kit");
    package(
        &kit,
        "@me/kit",
        "1.0.0",
        r#", "features": { "walk": { "description": "Walks", "slots": [] } }"#,
    );
    write(&kit.join("Client/Steps.client.astra"), "-- steps\n");
    project(&game, "astra", r#"{ "@me/kit": { "path": "../kit" } }"#);
    update_project(&game, None).unwrap();
    let name = PackageName::parse("@me/kit").unwrap();
    switches::set_off(&game, &name, "Client/Steps", true).unwrap();
    assert_eq!(
        project_requirements(&game).unwrap()[&name].off,
        ["Client/Steps"]
    );
    assert!(
        switches::set_off(&game, &name, "Client/Nope", true)
            .unwrap_err()
            .0
            .contains("no script")
    );
    switches::set_off(&game, &name, "Client/Steps", false).unwrap();
    assert!(project_requirements(&game).unwrap()[&name].off.is_empty());
    write(&kit.join("Server/Tick.script.astra"), "-- tick\n");
    switches::set_off(&game, &name, "Server/Tick", true).unwrap();
    assert_eq!(
        project_requirements(&game).unwrap()[&name].off,
        ["Server/Tick"]
    );
    switches::set_off(&game, &name, "Server/Tick", false).unwrap();

    switches::set_feature(&game, "@me/kit:walk", true, None).unwrap();
    let manifest: serde_json::Value =
        serde_json::from_str(&std::fs::read_to_string(game.join("asterune.json")).unwrap())
            .unwrap();
    assert_eq!(manifest["features"], serde_json::json!(["@me/kit:walk"]));
    assert!(
        switches::set_feature(&game, "@me/kit:fly", true, None).is_err(),
        "no such feature"
    );
    switches::set_feature(&game, "@me/kit:walk", false, None).unwrap();
    let manifest: serde_json::Value =
        serde_json::from_str(&std::fs::read_to_string(game.join("asterune.json")).unwrap())
            .unwrap();
    assert!(manifest.get("features").is_none());
    switches::set_feature(&game, "@me/kit:walk", true, Some("main")).unwrap();
    let scene: serde_json::Value =
        serde_json::from_str(&std::fs::read_to_string(game.join("scenes/main.json")).unwrap())
            .unwrap();
    assert_eq!(
        scene["about"]["features"],
        serde_json::json!(["@me/kit:walk"])
    );
    std::fs::remove_dir_all(root).unwrap();
}

#[test]
fn package_init_is_entry_module() {
    let root = crate::packages::store::bundled_dir(
        &crate::packages::manifest::PackageName::parse("@asterune/character").unwrap(),
    );
    let world = crate::layout::read_package_world(&root, "@asterune/character").unwrap();
    let shared = world
        .data_model
        .get_service(crate::instance::ClassId::Shared)
        .unwrap();
    let init = world
        .instances()
        .find_first_child(shared, "init", false)
        .expect("the entry module");
    assert_eq!(
        world.instances().get(init).unwrap().class,
        crate::instance::ClassId::ModuleScript
    );
}

#[test]
fn native_overrides_and_disabled_pieces_parse_strictly() {
    let manifest = PackageManifest::from_json_text(
        r#"{ "name": "@asterune/kit", "version": "0.1.0", "asterune": "*",
             "native": { "Client/Walk": "kit/Walk", "Server/Spawn": "kit/Spawn" } }"#,
        "t",
    )
    .unwrap();
    assert_eq!(
        manifest.native.get("Client/Walk").map(String::as_str),
        Some("kit/Walk")
    );
    assert_eq!(
        PackageManifest::from_json_text(&manifest.to_json().to_string(), "t").unwrap(),
        manifest
    );
    for bad in [
        r#"{ "Walk": "kit/Walk" }"#,
        r#"{ "Client/../x": "kit/Walk" }"#,
        r#"{ "Client/Walk": "" }"#,
    ] {
        let text = format!(
            r#"{{ "name": "@me/kit", "version": "0.1.0", "asterune": "*", "native": {bad} }}"#
        );
        assert!(
            PackageManifest::from_json_text(&text, "t").is_err(),
            "{bad}"
        );
    }

    let character = PackageName::parse("@asterune/character").unwrap();
    let dependency = Dependency::from_json(
        &character,
        &serde_json::json!({ "version": "^0.1", "off": ["Client/CharacterSounds", "Client/Camera"] }),
        "t",
    )
    .unwrap();
    assert_eq!(dependency.source, Source::Bundled);
    assert_eq!(
        dependency.off,
        ["Client/Camera", "Client/CharacterSounds"],
        "sorted, each once"
    );
    assert_eq!(
        Dependency::from_json(&character, &dependency.to_json(), "t").unwrap(),
        dependency
    );
    let plain = Dependency::from_json(&character, &serde_json::json!("^0.1"), "t").unwrap();
    assert_eq!(
        plain.to_json(),
        serde_json::json!("^0.1"),
        "nothing off: the plain range"
    );
    assert!(
        Dependency::from_json(&character, &serde_json::json!({ "off": ["Sounds"] }), "t").is_err()
    );
    let error = Dependency::from_json(
        &character,
        &serde_json::json!({ "git": "https://example.com/x.git", "tag": "v1" }),
        "t",
    )
    .unwrap_err();
    assert!(error.0.contains("engine's own"), "{error}");
}

#[test]
fn updates_removals_and_additions_are_previewed_first() {
    let root = scratch("preview");
    let game = root.join("game");
    project(&game, "astra", r#"{ "@me/kit": { "path": "../kit" } }"#);
    let kit = root.join("kit");
    package(&kit, "@me/kit", "1.0.0", "");
    write(
        &kit.join("scenes/Pit/scene.json"),
        r#"{ "class": "Folder" }"#,
    );
    write(
        &kit.join("scenes/Pit/Spike.json"),
        r#"{ "class": "Folder", "id": "bbbbbbbbbbbbb" }"#,
    );
    std::fs::remove_file(game.join("scenes/main.json")).unwrap();
    write(
        &game.join("scenes/main/scene.json"),
        r#"{ "class": "Folder" }"#,
    );
    write(
        &game.join("scenes/main/Pit.json"),
        r#"{ "class": "Folder", "id": "aaaaaaaaaaaaa", "scene": { "source": "@me/kit:Pit",
             "overrides": { "bbbbbbbbbbbbb": { "name": "BigSpike" } } } }"#,
    );
    update_project(&game, None).unwrap();
    let name = PackageName::parse("@me/kit").unwrap();
    assert!(
        preview::preview_update(&game, None, None)
            .unwrap()
            .changes
            .is_empty(),
        "up to date"
    );

    std::fs::remove_file(kit.join("scenes/Pit/Spike.json")).unwrap();
    package(&kit, "@me/kit", "1.1.0", r#", "permissions": ["http"]"#);
    write(
        &kit.join("CHANGELOG.md"),
        "# Changelog\n\n## [1.1.0] - 2026-12-01\n\n- No more spikes.\n\n## [1.0.0]\n\n- First.\n",
    );
    let newer = preview::newer_versions(&game).unwrap();
    assert_eq!(newer.len(), 1);
    assert_eq!(
        (
            newer[0].locked.to_string(),
            newer[0].newest.to_string(),
            newer[0].in_range
        ),
        ("1.0.0".into(), "1.1.0".into(), true)
    );
    let preview =
        preview::preview_update(&game, Some(&BTreeSet::from([name.clone()])), None).unwrap();
    assert_eq!(preview.changes.len(), 1, "{:?}", preview.changes);
    let change = &preview.changes[0];
    assert_eq!(
        change.from.as_ref().map(ToString::to_string).as_deref(),
        Some("1.0.0")
    );
    assert_eq!(
        change.to.as_ref().map(ToString::to_string).as_deref(),
        Some("1.1.0")
    );
    let changelog = change.changelog.as_deref().unwrap();
    assert!(
        changelog.contains("No more spikes") && !changelog.contains("First."),
        "{changelog}"
    );
    assert_eq!(change.new_permissions, [Permission::Http]);
    assert_eq!(preview.lost.len(), 1, "{:?}", preview.lost);
    assert!(preview.lost[0].contains("bbbbbbbbbbbbb"));
    assert_eq!(
        Lock::read(&game)
            .unwrap()
            .unwrap()
            .get(&name)
            .unwrap()
            .version
            .to_string(),
        "1.0.0"
    );
    assert!(eject::update_report(&game).unwrap().is_empty());
    preview::apply_update(&game, &preview).unwrap();
    assert_eq!(
        Lock::read(&game)
            .unwrap()
            .unwrap()
            .get(&name)
            .unwrap()
            .version
            .to_string(),
        "1.1.0"
    );
    assert_eq!(
        eject::update_report(&game).unwrap().len(),
        1,
        "now it is the report"
    );
    let again = preview::preview_update(&game, None, None).unwrap();
    assert!(
        again.changes.is_empty() && again.lost.is_empty(),
        "{again:?}"
    );

    write(
        &game.join("Shared/Uses.astra"),
        "local Kit = require(\"@me/kit\")\nreturn Kit\n",
    );
    write(
        &game.join("Shared/Packages/@me/kit/Thing.astra"),
        "return require(\"@me/kit/Thing\")\n",
    );
    let uses = preview::uses(&game, &name).unwrap();
    let hows: Vec<(&str, &str)> = uses
        .references
        .iter()
        .map(|found| (found.file.as_str(), found.how))
        .collect();
    assert_eq!(
        hows,
        [
            ("Shared/Uses.astra", "require"),
            ("scenes/main/Pit.json", "instance")
        ],
        "{uses:?}"
    );
    assert_eq!(uses.copies, ["Shared/Packages/@me/kit"]);
    assert!(uses.packages.is_empty());

    package(
        &root.join("rope"),
        "@me/rope",
        "0.2.0",
        r#", "description": "Ropes""#,
    );
    package(
        &root.join("native"),
        "@me/native",
        "1.0.0",
        r#", "languages": ["rust"]"#,
    );
    let rope = preview::offer(&game, &preview::Offer::Folder(PathBuf::from("../rope"))).unwrap();
    assert_eq!(
        (rope.manifest.description.as_str(), rope.refused.as_deref()),
        ("Ropes", None)
    );
    assert!(
        matches!(&rope.dependency.source, Source::Path(path) if path == Path::new("../rope")),
        "{:?}",
        rope.dependency
    );
    let refused = |path: &str| {
        preview::offer(&game, &preview::Offer::Folder(PathBuf::from(path)))
            .unwrap()
            .refused
            .unwrap()
    };
    assert!(refused("../kit").contains("already"));
    assert!(refused("../native").contains("only Rust"));

    let fresh = PackageName::parse("@me/grapple-hook").unwrap();
    let made = authoring::new_package(&game, &fresh, "Hooks", &[Role::Runtime], &[Language::Astra])
        .unwrap();
    assert_eq!(made.folder, "packages/me/grapple-hook");
    let entry =
        std::fs::read_to_string(game.join("packages/me/grapple-hook/Shared/init.astra")).unwrap();
    assert!(entry.contains("local GrappleHook = {}"), "{entry}");
    assert!(resolve_project(&game).unwrap().get(&fresh).is_some());
    assert!(
        authoring::new_package(&game, &fresh, "", &[Role::Runtime], &[Language::Astra]).is_err(),
        "only once"
    );
    std::fs::remove_dir_all(root).unwrap();
}

fn rope_repository(repo: &Path, versions: &[&str]) {
    std::fs::create_dir_all(repo).unwrap();
    git(repo, &["init", "--quiet", "-b", "main"]);
    for (index, version) in versions.iter().enumerate() {
        let extra = if index == 0 {
            ""
        } else {
            r#", "permissions": ["http"]"#
        };
        package(repo, "@me/rope", version, extra);
        git(repo, &["add", "-A"]);
        git(repo, &["commit", "--quiet", "-m", version]);
        git(repo, &["tag", &format!("v{version}")]);
    }
}

#[test]
fn git_install_matches_preview_and_update_selects_latest() {
    let root = scratch("git-offer");
    let _paths = PackageRoot::install(&root);
    let repo = root.join("rope");
    rope_repository(&repo, &["1.0.0", "1.1.0"]);
    let game = root.join("game");
    project(&game, "astra", "{}");
    let url = repo.to_string_lossy().into_owned();
    let rope = PackageName::parse("@me/rope").unwrap();
    let offer = preview::Offer::Git {
        url: url.clone(),
        version: semver::Version::new(1, 0, 0),
    };
    let offered = preview::offer(&game, &offer).unwrap();
    assert!(offered.manifest.permissions.is_empty());
    let added = add_offered(&game, &offered).unwrap();
    let taken = added.get(&rope).unwrap();
    assert_eq!(
        taken.manifest.version.to_string(),
        "1.0.0",
        "the version shown, not 1.1.0"
    );
    assert!(taken.manifest.permissions.is_empty());
    assert_eq!(
        project_requirements(&game).unwrap()[&rope]
            .range
            .as_ref()
            .unwrap()
            .to_string(),
        "^1.0.0"
    );

    update_project(&game, None).unwrap();
    assert_eq!(
        resolve_project(&game)
            .unwrap()
            .get(&rope)
            .unwrap()
            .manifest
            .version
            .to_string(),
        "1.1.0"
    );

    remove_requirement(&game, &rope).unwrap();
    let offered = preview::offer(&game, &offer).unwrap();
    package(
        &repo,
        "@me/rope",
        "1.0.0",
        r#", "permissions": ["storage"]"#,
    );
    git(&repo, &["commit", "--quiet", "-am", "retag"]);
    git(&repo, &["tag", "-f", "v1.0.0"]);
    assert!(
        add_offered(&game, &offered)
            .unwrap_err()
            .0
            .contains("changed since")
    );
    assert!(!project_requirements(&game).unwrap().contains_key(&rope));
    std::fs::remove_dir_all(root).unwrap();
}

#[test]
fn stale_update_is_rejected() {
    let root = scratch("stale-update");
    let game = root.join("game");
    project(&game, "astra", r#"{ "@me/kit": { "path": "../kit" } }"#);
    package(&root.join("kit"), "@me/kit", "1.0.0", "");
    package(&root.join("rope"), "@me/rope", "1.0.0", "");
    update_project(&game, None).unwrap();
    package(&root.join("kit"), "@me/kit", "1.1.0", "");
    let worked = preview::preview_update(&game, None, None).unwrap();
    assert_eq!(worked.changes.len(), 1);
    let rope = PackageName::parse("@me/rope").unwrap();
    add_requirement(
        &game,
        &rope,
        Dependency {
            source: Source::Path("../rope".into()),
            range: None,
            off: Vec::new(),
        },
    )
    .unwrap();
    assert!(
        preview::apply_update(&game, &worked)
            .unwrap_err()
            .0
            .contains("changed since")
    );
    assert!(
        resolve_project(&game).unwrap().get(&rope).is_some(),
        "the package added since still resolves"
    );
    std::fs::remove_dir_all(root).unwrap();
}

#[test]
fn lock_includes_only_declared_packages() {
    let root = scratch("lock-listed");
    let game = root.join("game");
    project(
        &game,
        "astra",
        r#"{ "@me/kit": { "path": "../kit" }, "@me/rope": { "path": "../rope" } }"#,
    );
    package(&root.join("kit"), "@me/kit", "1.0.0", "");
    package(&root.join("rope"), "@me/rope", "1.0.0", "");
    package(&root.join("rope2"), "@me/rope", "1.0.0", "");
    update_project(&game, None).unwrap();
    let rope = PackageName::parse("@me/rope").unwrap();
    project(&game, "astra", r#"{ "@me/kit": { "path": "../kit" } }"#);
    assert!(
        resolve_project(&game).unwrap().get(&rope).is_none(),
        "removed, so not run"
    );
    project(
        &game,
        "astra",
        r#"{ "@me/kit": { "path": "../kit" }, "@me/rope": { "path": "../rope2" } }"#,
    );
    let error = resolve_project(&game).unwrap_err().0;
    assert!(
        error.contains("asterune package update") && error.contains("locked from"),
        "{error}"
    );
    std::fs::remove_dir_all(root).unwrap();
}

#[test]
fn changed_git_pin_requires_update() {
    let root = scratch("git-pins");
    let _paths = PackageRoot::install(&root);
    let repo = root.join("rope");
    rope_repository(&repo, &["1.0.0", "1.1.0"]);
    let url = serde_json::to_string(&repo).unwrap();
    let url = url.trim_matches('"');
    let game = root.join("game");
    let rope = PackageName::parse("@me/rope").unwrap();
    project(
        &game,
        "astra",
        &format!(r#"{{ "@me/rope": {{ "git": "{url}", "tag": "v1.0.0" }} }}"#),
    );
    update_project(&game, None).unwrap();
    assert_eq!(
        resolve_project(&game)
            .unwrap()
            .get(&rope)
            .unwrap()
            .manifest
            .version
            .to_string(),
        "1.0.0"
    );
    project(
        &game,
        "astra",
        &format!(r#"{{ "@me/rope": {{ "git": "{url}", "tag": "v1.1.0" }} }}"#),
    );
    assert!(
        resolve_project(&game).is_err(),
        "the lock is stale for the new pin"
    );
    update_project(&game, Some(&BTreeSet::new())).unwrap();
    assert_eq!(
        resolve_project(&game)
            .unwrap()
            .get(&rope)
            .unwrap()
            .manifest
            .version
            .to_string(),
        "1.1.0",
        "the new pin"
    );

    package(
        &root.join("tie"),
        "@me/tie",
        "1.0.0",
        &format!(r#", "dependencies": {{ "@me/rope": {{ "git": "{url}", "tag": "v1.0.0" }} }}"#),
    );
    project(
        &game,
        "astra",
        &format!(
            r#"{{ "@me/rope": {{ "git": "{url}", "tag": "v1.1.0" }}, "@me/tie": {{ "path": "../tie" }} }}"#
        ),
    );
    let error = update_project(&game, None).unwrap_err().0;
    assert!(error.contains("pins"), "{error}");
    std::fs::remove_dir_all(root).unwrap();
}

#[test]
fn package_move_includes_dependencies_atomically() {
    let root = scratch("make-whole");
    let game = root.join("game");
    project(&game, "astra", "{}");
    write(&game.join("Shared/Combat/init.astra"), "return {}\n");
    write(&game.join("Shared/Combat/Weapons.astra"), "return {}\n");
    write(&game.join("Shared/Util.astra"), "return {}\n");
    write(
        &game.join("Shared/Util.meta.json"),
        r#"{ "id": "eeeeeeeeeeeee", "properties": { "Disabled": true } }"#,
    );
    write(
        &game.join("Server/Main.server.astra"),
        "local Util = require(\"@shared/Util\")\n-- require(\"@shared/Util\") stays a comment\nlocal s = [[require(\"@shared/Util\")]]\n",
    );
    const MESH: &str = "ab0123456789abcdef0123456789abcd";
    write(&game.join(format!("blobs/ab/{MESH}.mesh")), "mesh");
    write(
        &game.join("scenes/Cave.json"),
        &format!(
            r#"{{ "class": "Folder", "attributes": {{ "Mesh": "{MESH}" }}, "about": {{ "meta": {{ "source": "https://example.com" }} }} }}"#
        ),
    );
    write(
        &game.join("scenes/Cave.data/abc/region-0.region"),
        "terrain",
    );
    write(
        &game.join("scenes/main.json"),
        r#"{ "class": "Folder", "children": [ { "class": "Folder", "name": "C", "scene": {"source":"Cave"} } ] }"#,
    );
    let name = PackageName::parse("@me/kit").unwrap();
    let made = authoring::make_package(
        &game,
        &name,
        &["Cave".into(), "Cave".into()],
        &[
            "Shared/Combat".into(),
            "Shared/Combat/Weapons".into(),
            "Shared/Util.astra".into(),
        ],
    )
    .unwrap();
    let kit = game.join("packages/me/kit");
    assert!(kit.join("Shared/Combat/Weapons.astra").is_file());
    assert!(
        kit.join("Shared/Util.meta.json").is_file(),
        "the sidecar moves with its script"
    );
    assert!(
        kit.join("scenes/Cave.data/abc/region-0.region").is_file(),
        "and a file scene's data"
    );
    assert!(
        kit.join(format!("blobs/ab/{MESH}.mesh")).is_file(),
        "and the meshes it names"
    );
    let main = std::fs::read_to_string(game.join("Server/Main.server.astra")).unwrap();
    assert_eq!(
        main.matches("@me/kit/Util").count(),
        1,
        "only the code's require: {main}"
    );
    assert_eq!(made.rewritten, ["scenes/main.json"]);
    assert!(
        std::fs::read_to_string(game.join("scenes/main.json"))
            .unwrap()
            .contains("@me/kit:Cave")
    );
    crate::layout::read_scene_world(&game, "main").unwrap();
    crate::layout::read_package_scene_world(&kit, "@me/kit", "Cave", &Default::default()).unwrap();

    write(
        &game.join("scenes/Hall.json"),
        r#"{ "class": "Folder", "children": [ { "class": "Folder", "scene": { "source": "Room" } } ] }"#,
    );
    write(&game.join("scenes/Room.json"), r#"{ "class": "Folder" }"#);
    let other = PackageName::parse("@me/hall").unwrap();
    assert!(
        authoring::make_package(&game, &other, &["Hall".into()], &[])
            .unwrap_err()
            .0
            .contains("'Room'")
    );

    write(&game.join("Shared/Net.astra"), "return {}\n");
    write(
        &game.join("Server/Uses.server.astra"),
        "require(\"@shared/Net\")\n",
    );
    let plan = authoring::plan_make(
        &game,
        &other,
        &["Hall".into(), "Room".into()],
        &["Shared/Net".into()],
    )
    .unwrap();
    std::fs::remove_file(game.join("scenes/Room.json")).unwrap();
    assert!(
        authoring::make_planned(&game, &plan)
            .unwrap_err()
            .0
            .contains("gone")
    );
    assert!(game.join("Shared/Net.astra").is_file() && game.join("scenes/Hall.json").is_file());

    write(&game.join("scenes/Room.json"), r#"{ "class": "Folder" }"#);
    let plan = authoring::plan_make(
        &game,
        &other,
        &["Hall".into(), "Room".into()],
        &["Shared/Net".into()],
    )
    .unwrap();
    let mut requirements = project_requirements(&game).unwrap();
    requirements.insert(
        PackageName::parse("@me/broken").unwrap(),
        Dependency {
            source: Source::Path("../nowhere".into()),
            range: None,
            off: Vec::new(),
        },
    );
    write_requirements(&game, &requirements).unwrap();
    let manifest_before = std::fs::read_to_string(game.join("asterune.json")).unwrap();
    let lock_before = std::fs::read_to_string(game.join("asterune.lock")).unwrap();
    authoring::make_planned(&game, &plan).unwrap_err();
    assert!(
        game.join("Shared/Net.astra").is_file()
            && game.join("scenes/Hall.json").is_file()
            && game.join("scenes/Room.json").is_file()
    );
    assert!(!game.join("packages/me/hall").exists());
    assert_eq!(
        std::fs::read_to_string(game.join("asterune.json")).unwrap(),
        manifest_before
    );
    assert_eq!(
        std::fs::read_to_string(game.join("asterune.lock")).unwrap(),
        lock_before
    );
    assert_eq!(
        std::fs::read_to_string(game.join("Server/Uses.server.astra")).unwrap(),
        "require(\"@shared/Net\")\n"
    );
    crate::blobs::flush_background();
    std::fs::remove_dir_all(root).unwrap();
}

#[test]
fn cycle_through_package_scenes_is_error() {
    let root = scratch("package-cycle");
    let game = root.join("game");
    project(
        &game,
        "astra",
        r#"{ "@me/a": { "path": "../a" }, "@me/b": { "path": "../b" } }"#,
    );
    package(&root.join("a"), "@me/a", "1.0.0", "");
    package(&root.join("b"), "@me/b", "1.0.0", "");
    write(
        &root.join("a/scenes/X.json"),
        r#"{ "class": "Folder", "children": [ { "class": "Folder", "name": "B", "scene": { "source": "@me/b:Y" } } ] }"#,
    );
    write(
        &root.join("b/scenes/Y.json"),
        r#"{ "class": "Folder", "children": [ { "class": "Folder", "name": "A", "scene": { "source": "@me/a:X" } } ] }"#,
    );
    update_project(&game, None).unwrap();
    write(
        &game.join("scenes/Start.json"),
        r#"{ "class": "Folder", "children": [ { "class": "Folder", "name": "X", "scene": { "source": "@me/a:X" } } ] }"#,
    );
    let (_, files, _) = crate::layout::read_scene_world_with(
        &game,
        "Start",
        &crate::layout::ReadOptions {
            cache: false,
            ..Default::default()
        },
    )
    .unwrap();
    assert!(
        files
            .warnings
            .iter()
            .any(|warning| warning.contains("instances itself")
                && warning.contains("@me/a:X → @me/b:Y → @me/a:X")),
        "{:?}",
        files.warnings
    );
    crate::blobs::flush_background();
    std::fs::remove_dir_all(root).unwrap();
}

fn stored_id(files: &crate::layout::SceneFiles, file: &str) -> u64 {
    files
        .stored
        .iter()
        .find(|(_, stored)| stored.path.ends_with(file))
        .map(|(&id, _)| id)
        .unwrap_or_else(|| panic!("nothing stored at {file}"))
}

fn names_in(root: &Path, key: &str) -> Vec<String> {
    let (world, files) = crate::layout::read_scene_world(root, key).unwrap();
    assert!(
        !files
            .warnings
            .iter()
            .any(|warning| warning.contains("an override names")),
        "{:?}",
        files.warnings
    );
    world
        .instances()
        .iter()
        .map(|node| node.name.clone())
        .collect()
}

#[test]
fn moved_or_copied_scene_keeps_overrides() {
    let root = scratch("move-overrides");
    let game = root.join("game");
    project(&game, "astra", "{}");
    std::fs::remove_file(game.join("scenes/main.json")).unwrap();
    write(
        &game.join("scenes/main/scene.json"),
        r#"{ "class": "Folder" }"#,
    );
    write(
        &game.join("scenes/props/Gate/scene.json"),
        r#"{ "class": "Folder" }"#,
    );
    write(&game.join("scenes/props/Gate/Lever.astra"), "return {}\n");
    let (_, files) = crate::layout::read_scene_world(&game, "props/Gate").unwrap();
    let lever = crate::serialize::json::encode_id(stored_id(&files, "Lever.astra"));
    write(
        &game.join("scenes/main/Gate.json"),
        &format!(
            r#"{{ "class": "Folder", "id": "aaaaaaaaaaaaa", "scene": {{ "source": "props/Gate",
                 "overrides": {{ "{lever}": {{ "name": "BigLever" }} }} }} }}"#
        ),
    );
    assert!(names_in(&game, "main").contains(&"BigLever".to_owned()));
    let renamed =
        crate::layout::references::rename_scene(&game, "props/Gate", "props/Gates").unwrap();
    assert_eq!(renamed.rewritten, ["scenes/main/Gate.json"]);
    assert!(
        names_in(&game, "main").contains(&"BigLever".to_owned()),
        "the override holds on the renamed scene"
    );
    crate::layout::references::rename_scene(&game, "props/Gates", "props/Gate").unwrap();

    let name = PackageName::parse("@me/gates").unwrap();
    authoring::make_package(&game, &name, &["props/Gate".into()], &[]).unwrap();
    assert!(
        names_in(&game, "main").contains(&"BigLever".to_owned()),
        "the override holds on the package's scene"
    );

    let piece = eject::Piece::parse("@me/gates:props/Gate").unwrap();
    eject::eject(&game, &piece, Some("props/Gate2")).unwrap();
    let main = std::fs::read_to_string(game.join("scenes/main/Gate.json")).unwrap();
    assert!(main.contains("\"source\": \"props/Gate2\""), "{main}");
    assert!(
        names_in(&game, "main").contains(&"BigLever".to_owned()),
        "and on the project's copy"
    );
    crate::blobs::flush_background();
    std::fs::remove_dir_all(root).unwrap();
}

#[test]
fn installed_root_prefers_packages_beside_exe() {
    let root = scratch("installed-beside");
    let exe = root.join("app-1/asterune-studio.exe");
    std::fs::create_dir_all(root.join("app-1/packages")).unwrap();
    std::fs::create_dir_all(root.join("share/asterune/packages")).unwrap();
    assert_eq!(
        store::installed_root(&exe),
        Some(root.join("app-1/packages"))
    );
}

#[test]
fn installed_root_falls_back_to_share() {
    let root = scratch("installed-share");
    let exe = root.join("bin/asterune-studio");
    std::fs::create_dir_all(root.join("bin")).unwrap();
    std::fs::create_dir_all(root.join("share/asterune/packages")).unwrap();
    assert_eq!(
        store::installed_root(&exe),
        Some(root.join("share/asterune/packages"))
    );
}

#[test]
fn installed_root_none_without_packages() {
    let root = scratch("installed-none");
    std::fs::create_dir_all(root.join("bin")).unwrap();
    assert_eq!(
        store::installed_root(&root.join("bin/asterune-studio")),
        None
    );
}

#[test]
fn package_addresses_are_never_git_options() {
    let root = scratch("git-options");
    let _install = PackageRoot::install(&root);
    let touched = root.join("touched");
    let option = format!("--upload-pack=touch {}", touched.display());
    assert!(store::version_tags(&option).is_err());
    assert!(store::fetch_git(&option, "v1.0.0", None).is_err());
    assert!(store::fetch_git("https://example.invalid/x.git", "--orphan=x", None).is_err());
    let ext = format!("ext::touch {}", touched.display());
    assert!(store::version_tags(&ext).is_err());
    assert!(!touched.exists());
}

#[test]
fn locked_hash_names_only_cached_content() {
    let root = scratch("hash-path");
    let _install = PackageRoot::install(&root);
    package(&root.join("outside"), "@me/rope", "1.0.0", "");
    std::fs::create_dir_all(root.join("cache")).unwrap();
    assert_eq!(store::cached("../outside"), None);
    let hash = store::content_hash(&root.join("outside")).unwrap();
    let kept = root.join("cache").join(hash.replace(':', "-"));
    std::fs::rename(root.join("outside"), &kept).unwrap();
    assert_eq!(store::cached(&hash), Some(kept));
}

#[cfg(unix)]
#[test]
fn package_links_exclude_external_files() {
    let root = scratch("git-links");
    let _install = PackageRoot::install(&root);
    write(&root.join("secret.txt"), "private");
    let repo = root.join("rope");
    std::fs::create_dir_all(&repo).unwrap();
    git(&repo, &["init", "--quiet", "-b", "main"]);
    package(&repo, "@me/rope", "1.0.0", "");
    std::os::unix::fs::symlink(root.join("secret.txt"), repo.join("Shared/Key.astra")).unwrap();
    git(&repo, &["add", "-A"]);
    git(&repo, &["commit", "--quiet", "-m", "1.0.0"]);
    git(&repo, &["tag", "v1.0.0"]);
    let (.., fetched) = store::fetch_git(repo.to_str().unwrap(), "v1.0.0", None).unwrap();
    let brought = std::fs::read_to_string(fetched.join("Shared/Key.astra")).unwrap();
    assert_ne!(brought, "private");
}
