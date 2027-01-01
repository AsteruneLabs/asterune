use super::*;

fn scratch(tag: &str) -> PathBuf {
    asterune_testkit::scratch(&format!("plugins-{tag}"))
}

fn write_plugin(dir: &Path, manifest: &str, entry: &str) {
    std::fs::create_dir_all(dir.join("editor")).unwrap();
    std::fs::write(dir.join(manifest::FILE), manifest).unwrap();
    std::fs::write(dir.join("editor/init.astra"), entry).unwrap();
}

fn plugin_json(id: &str, version: &str, editor: &str) -> String {
    format!(
        r#"{{ "name": "{id}", "version": "{version}", "asterune": "*", "roles": ["editor"], "editor": {{ {editor} }} }}"#
    )
}

#[test]
fn source_scan_is_bounded_with_unrelated_files() {
    let dir = scratch("scan-limit");
    for index in 0..=SOURCE_SCAN_LIMIT {
        std::fs::write(dir.join(format!("{index}.txt")), "").unwrap();
    }
    assert!(read_sources(&dir).unwrap_err().contains("entries"));
    fingerprint(&dir);
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn minimal_manifest_reads_with_defaults() {
    let manifest = manifest::parse(
        r#"{ "name": "@acme/align", "version": "0.1.0", "asterune": "*", "roles": ["editor"] }"#,
    )
    .unwrap();
    assert_eq!(manifest.id, "@acme/align");
    assert_eq!(manifest.name, "align");
    assert_eq!(manifest.main, "editor/init.astra");
    assert_eq!(manifest.api, manifest::API_VERSION);
    assert!(manifest.permissions.is_empty());
    assert!(manifest.warnings.is_empty(), "{:?}", manifest.warnings);
}

#[test]
fn manifest_errors_suggest_corrections() {
    let editor = |block: &str| manifest::parse(&plugin_json("@a/b", "1.0.0", block)).unwrap_err();
    let missing =
        manifest::parse(r#"{ "version": "1.0.0", "asterune": "*", "roles": ["editor"] }"#)
            .unwrap_err();
    assert!(missing.contains("has no \"name\""), "{missing}");
    let bad_id = manifest::parse(&plugin_json("Acme Align", "1.0.0", "")).unwrap_err();
    assert!(bad_id.contains("is not a package name"), "{bad_id}");
    let runtime =
        manifest::parse(r#"{ "name": "@a/b", "version": "1.0.0", "asterune": "*" }"#).unwrap_err();
    assert!(
        runtime.contains("missing \"editor\" in \"roles\""),
        "{runtime}"
    );
    let syntax = manifest::parse("{\n  \"name\": \"@a/b\",\n  \"version\" 1\n}").unwrap_err();
    assert!(syntax.starts_with("package.json line 3"), "{syntax}");
    let level = editor(r#""permissions": { "document": "all" }"#);
    assert!(level.contains("\"read\""), "{level}");
    let unknown = editor(r#""permissions": { "network": true }"#);
    assert!(
        unknown.contains("Unknown permission in editor.permissions: network"),
        "{unknown}"
    );
    let escape = editor(r#""main": "../x.astra""#);
    assert!(escape.contains("inside editor/"), "{escape}");
    let outside = editor(r#""main": "src/init.astra""#);
    assert!(outside.contains("inside editor/"), "{outside}");
    let nested = manifest::parse(&plugin_json(
        "@a/b",
        "1.0.0",
        r#""main": "editor/tools/main.astra""#,
    ))
    .unwrap();
    assert_eq!(nested.main, "editor/tools/main.astra");
    let future = editor(r#""api": 99"#);
    assert!(future.contains("Update Studio"), "{future}");
}

#[test]
fn unknown_plugin_keys_warn_and_scripts_imply_write() {
    let manifest = manifest::parse(&plugin_json(
        "@a/b",
        "1.0.0",
        r#""licence": "MIT", "permissions": { "scripts": true }"#,
    ))
    .unwrap();
    assert_eq!(manifest.permissions.document, DocumentAccess::Write);
    assert!(manifest.permissions.scripts);
    assert_eq!(manifest.warnings.len(), 2, "{:?}", manifest.warnings);
}

#[test]
fn ids_are_checked_and_suggested() {
    assert!(manifest::valid_id("@acme/align-tools"));
    assert!(!manifest::valid_id("acme.align-tools"));
    assert!(!manifest::valid_id("@1acme/x"));
    assert!(!manifest::valid_id("@acme/-x"));
    assert!(!manifest::valid_id("@Acme/x"));
    assert_eq!(
        manifest::suggest_id("Ada L.", "Align Tools!"),
        "@ada-l/align-tools"
    );
    assert_eq!(manifest::suggest_id("", "Thing"), "@my/thing");
    assert_eq!(manifest::suggest_id("42", "3D"), "@my-42/plugin-3d");
}

#[test]
fn file_permission_covers_open_and_save() {
    let permissions = Permissions {
        files: true,
        ..Permissions::default()
    };
    let rows = permissions.describe();
    assert_eq!(rows.len(), 1);
    assert_eq!(rows[0]["id"], "files");
    assert_eq!(rows[0]["label"], "Open and save files");
    assert_eq!(
        rows[0]["detail"],
        "Read files you select and save files to locations you choose."
    );
}

#[test]
fn permission_expansion_requires_reapproval() {
    let read = Permissions {
        document: DocumentAccess::Read,
        ..Permissions::default()
    };
    let write = Permissions {
        document: DocumentAccess::Write,
        ..Permissions::default()
    };
    assert!(!needs_approval(&Permissions::default(), None));
    assert!(needs_approval(&read, None));
    assert!(!needs_approval(&read, Some(&write.digest())));
    assert!(needs_approval(&write, Some(&read.digest())));
    let scripts = Permissions {
        scripts: true,
        ..write
    };
    assert!(needs_approval(&scripts, Some(&write.digest())));
    assert_eq!(Permissions::from_digest(&scripts.digest()), Some(scripts));
}

#[test]
fn plugin_sources_include_only_astra() {
    let root = scratch("sources");
    write_plugin(
        &root,
        &plugin_json("@a/b", "1.0.0", ""),
        "return function() end",
    );
    std::fs::create_dir_all(root.join("editor/ui")).unwrap();
    std::fs::write(root.join("editor/ui/init.astra"), "return {}").unwrap();
    std::fs::create_dir_all(root.join(".asterune/astra/packages/@asterune/studio-api")).unwrap();
    std::fs::write(
        root.join(".asterune/astra/packages/@asterune/studio-api/init.astra"),
        "stub",
    )
    .unwrap();
    std::fs::create_dir_all(root.join("Shared")).unwrap();
    std::fs::write(root.join("Shared/Util.astra"), "return {}").unwrap();
    std::fs::write(root.join("loose.astra"), "return {}").unwrap();
    std::fs::create_dir_all(root.join(".git")).unwrap();
    std::fs::write(root.join(".git/hook.astra"), "nope").unwrap();
    std::fs::write(root.join("README.md"), "hi").unwrap();
    let sources = read_sources(&root).unwrap();
    let names: Vec<&str> = sources.keys().map(String::as_str).collect();
    assert_eq!(names, vec!["editor/init.astra", "editor/ui/init.astra"]);
    let _ = std::fs::remove_dir_all(root);
}

#[test]
fn fingerprints_follow_saves() {
    let root = scratch("fingerprint");
    write_plugin(&root, &plugin_json("@a/b", "1.0.0", ""), "return 1");
    let before = fingerprint(&root);
    assert_eq!(before, fingerprint(&root));
    std::fs::write(root.join("editor/init.astra"), "return 22").unwrap();
    assert_ne!(before, fingerprint(&root));
    let _ = std::fs::remove_dir_all(root);
}

#[test]
fn duplicate_plugin_id_selects_preferred_copy() {
    let project = scratch("discover");
    let linked = scratch("linked");
    std::fs::write(
        project.join("asterune.json"),
        r#"{ "format": 1, "projectId": "p-1", "name": "P", "packages": {
             "@acme/align": { "path": "packages/acme/align" }, "@acme/broken": { "path": "packages/acme/broken" },
             "@acme/runtime-only": { "path": "packages/acme/runtime-only" } } }"#,
    )
    .unwrap();
    std::fs::create_dir_all(project.join("scenes")).unwrap();
    std::fs::write(project.join("scenes/main.json"), r#"{ "class": "Folder" }"#).unwrap();
    for (name, roles, editor) in [
        ("align", "editor", r#""name": "Align""#),
        (
            "broken",
            "editor",
            r#""permissions": { "document": "all" }"#,
        ),
        ("runtime-only", "runtime", r#""name": "Hidden""#),
    ] {
        let dir = project.join("packages/acme").join(name);
        let manifest = plugin_json(&format!("@acme/{name}"), "1.0.0", editor)
            .replace(r#"["editor"]"#, &format!(r#"["{roles}"]"#));
        write_plugin(&dir, &manifest, "return function() end");
    }
    asterune_game_core::packages::update_project(&project, None).unwrap();
    write_plugin(
        &linked,
        &plugin_json("@acme/align", "1.0.0", r#""name": "Align (dev)""#),
        "return function() end",
    );
    let store = Store {
        linked: vec![linked.clone()],
        ..Store::default()
    };
    let found = discover(Some(&project), &store);
    let align: Vec<&Found> = found.iter().filter(|f| f.id == "@acme/align").collect();
    assert_eq!(align.len(), 2);
    assert_eq!(align[0].origin, Origin::Linked);
    assert_eq!(align[0].shadowed_by, None);
    assert_eq!(align[1].origin, Origin::Project);
    assert_eq!(align[1].shadowed_by, Some(Origin::Linked));
    assert!(
        found.iter().all(|f| f.id != "@acme/runtime-only"),
        "a package without the editor role brings no plugin"
    );
    let broken = found.iter().find(|f| f.id == "broken").unwrap();
    assert!(broken.manifest.as_ref().unwrap_err().contains("\"read\""));
    assert!(align[1].key.starts_with("project:"));
    let _ = std::fs::remove_dir_all(project);
    let _ = std::fs::remove_dir_all(linked);
}

#[test]
fn new_plugins_scaffold_and_parse() {
    let parent = scratch("scaffold");
    let (root, id) = scaffold::create(
        &parent,
        "Level \"Tools\"",
        "Ada",
        &Permissions {
            document: DocumentAccess::Write,
            ..Permissions::default()
        },
    )
    .unwrap();
    assert_eq!(id, "@ada/level-tools");
    assert_eq!(root, parent.join("level-tools"));
    let manifest = read_manifest(&root).unwrap();
    assert_eq!(manifest.id, id);
    assert_eq!(manifest.name, "Level \"Tools\"");
    assert_eq!(manifest.authors, ["Ada"]);
    assert_eq!(
        manifest.permissions,
        Permissions {
            document: DocumentAccess::Write,
            ..Permissions::default()
        }
    );
    assert!(manifest.warnings.is_empty(), "{:?}", manifest.warnings);
    let entry = std::fs::read_to_string(root.join("editor/init.astra")).unwrap();
    assert!(entry.contains("title = \"Level \\\"Tools\\\"\""), "{entry}");
    let api = asterune_astra_project::manifest::read(&root.join(scaffold::api_dir()))
        .unwrap()
        .expect("the API's package");
    assert_eq!(api.name, "@asterune/studio-api");
    assert!(root.join(scaffold::api_dir()).join("ui.astra").is_file());
    assert!(root.join(".vscode/extensions.json").is_file());
    let again = scaffold::create(&parent, "Level \"Tools\"", "Ada", &Permissions::default());
    assert!(again.unwrap_err().contains("already exists"));
    let sources = read_sources(&root).unwrap();
    assert_eq!(
        sources.len(),
        1,
        "types are not loaded: {:?}",
        sources.keys()
    );
    let _ = std::fs::remove_dir_all(parent);
}

#[test]
fn git_url_validation_precedes_execution() {
    assert!(git::acceptable_url("https://github.com/acme/align").is_ok());
    assert!(git::acceptable_url("git@github.com:acme/align.git").is_ok());
    let local = asterune_platform::fs::temp_dir().join("align");
    assert!(git::acceptable_url(local.to_str().unwrap()).is_ok());
    assert!(git::acceptable_url("--upload-pack=evil").is_err());
    assert!(git::acceptable_url("align").is_err());
    assert!(git::acceptable_url("").is_err());
}

fn have_git() -> bool {
    std::process::Command::new("git")
        .arg("--version")
        .output()
        .is_ok_and(|output| output.status.success())
}

fn commit_all(dir: &Path, message: &str) {
    let run = |args: &[&str]| {
        let status = std::process::Command::new("git")
            .args(args)
            .current_dir(dir)
            .env("GIT_AUTHOR_NAME", "Test")
            .env("GIT_AUTHOR_EMAIL", "test@example.com")
            .env("GIT_COMMITTER_NAME", "Test")
            .env("GIT_COMMITTER_EMAIL", "test@example.com")
            .output()
            .unwrap();
        assert!(status.status.success(), "git {args:?}: {status:?}");
    };
    run(&["add", "-A"]);
    run(&["commit", "-q", "-m", message]);
}

#[test]
fn git_package_installs_and_updates_in_place() {
    if !have_git() {
        eprintln!("git is not installed; skipping");
        return;
    }
    let repository = scratch("repository");
    let packages = scratch("packages");
    let status = std::process::Command::new("git")
        .args(["init", "-q", "-b", "main"])
        .current_dir(&repository)
        .output()
        .unwrap();
    assert!(status.status.success());
    write_plugin(
        &repository,
        &plugin_json("@acme/align", "1.0.0", r#""name": "Align""#),
        "return function() end",
    );
    commit_all(&repository, "first");
    let url = repository.display().to_string();
    let mut job = git::install(1, &url, None, None, None, Some(packages.clone())).unwrap();
    let events = git::finish(&mut job);
    let last = events.last().unwrap();
    assert_eq!(last["stage"], "done", "{events:?}");
    assert_eq!(last["id"], "@acme/align");
    let package = job.installed().unwrap().clone();
    assert_eq!(package.url, url);
    assert_eq!(package.commit.len(), 40);
    assert!(packages.join("@acme/align/package.json").is_file());

    std::fs::write(
        repository.join(manifest::FILE),
        plugin_json("@acme/align", "1.1.0", r#""name": "Align""#),
    )
    .unwrap();
    commit_all(&repository, "second");
    let mut update = git::install(
        2,
        &url,
        None,
        Some("@acme/align"),
        None,
        Some(packages.clone()),
    )
    .unwrap();
    let events = git::finish(&mut update);
    assert_eq!(events.last().unwrap()["stage"], "done", "{events:?}");
    assert_ne!(update.installed().unwrap().commit, package.commit);
    let text = std::fs::read_to_string(packages.join("@acme/align/package.json")).unwrap();
    assert!(text.contains("1.1.0"));
    let leftovers: Vec<_> = std::fs::read_dir(&packages)
        .unwrap()
        .filter_map(Result::ok)
        .map(|entry| entry.file_name().to_string_lossy().into_owned())
        .collect();
    assert_eq!(leftovers, vec!["@acme".to_owned()]);

    let mut wrong = git::install(
        3,
        &url,
        None,
        Some("@acme/other"),
        None,
        Some(packages.clone()),
    )
    .unwrap();
    let events = git::finish(&mut wrong);
    let last = events.last().unwrap();
    assert_eq!(last["stage"], "failed");
    assert!(
        last["message"]
            .as_str()
            .unwrap()
            .contains("package ID changed")
    );

    let mut missing = git::install(
        4,
        &packages.join("nowhere").display().to_string(),
        None,
        None,
        None,
        Some(packages.clone()),
    )
    .unwrap();
    let events = git::finish(&mut missing);
    assert_eq!(events.last().unwrap()["stage"], "failed", "{events:?}");
    let _ = std::fs::remove_dir_all(repository);
    let _ = std::fs::remove_dir_all(packages);
}

#[cfg(unix)]
#[test]
fn source_links_reject_cycles_escapes_and_duplicates() {
    use std::os::unix::fs::symlink;
    let root = scratch("links");
    let outside = scratch("outside");
    write_plugin(&root, &plugin_json("@a/b", "1.0.0", ""), "return 1");
    std::fs::write(outside.join("secret.astra"), "return 2").unwrap();
    symlink(&root, root.join("editor/loop")).unwrap();
    symlink(&outside, root.join("editor/outside")).unwrap();
    symlink(
        root.join("editor/init.astra"),
        root.join("editor/alias.astra"),
    )
    .unwrap();
    let before = fingerprint(&root);
    assert_eq!(before, fingerprint(&root));
    let sources = read_sources(&root).unwrap();
    assert_eq!(
        sources.keys().collect::<Vec<_>>(),
        vec!["editor/init.astra"]
    );
    std::fs::write(root.join("editor/init.astra"), "return 33").unwrap();
    assert_ne!(before, fingerprint(&root));
    std::fs::remove_dir_all(root).unwrap();
    std::fs::remove_dir_all(outside).unwrap();
}

#[test]
fn concurrent_git_installs_keep_own_working_directories() {
    if !have_git() {
        return;
    }
    let repository = scratch("concurrent-repo");
    let packages = scratch("concurrent-packages");
    assert!(
        std::process::Command::new("git")
            .args(["init", "-q", "-b", "main"])
            .current_dir(&repository)
            .status()
            .unwrap()
            .success()
    );
    write_plugin(&repository, &plugin_json("@a/b", "1.0.0", ""), "return 1");
    commit_all(&repository, "initial");
    let mut jobs: Vec<_> = (0..4)
        .map(|serial| {
            git::install(
                serial,
                repository.to_str().unwrap(),
                None,
                None,
                None,
                Some(packages.clone()),
            )
            .unwrap()
        })
        .collect();
    for job in &mut jobs {
        let events = git::finish(job);
        assert_eq!(events.last().unwrap()["stage"], "done", "{events:?}");
    }
    assert_eq!(std::fs::read_dir(&packages).unwrap().count(), 1);
    assert!(packages.join("@a/b/editor/init.astra").is_file());
    std::fs::remove_dir_all(repository).unwrap();
    std::fs::remove_dir_all(packages).unwrap();
}

#[test]
fn scaffold_escapes_newlines_in_astra_names() {
    let parent = scratch("newline");
    let (root, _) =
        scaffold::create(&parent, "Line\nBreak", "Ada", &Permissions::default()).unwrap();
    let source = std::fs::read_to_string(root.join("editor/init.astra")).unwrap();
    assert!(source.contains("Line\\nBreak"));
    assert!(!source.contains("Line\nBreak"));
    std::fs::remove_dir_all(parent).unwrap();
}

fn head_of(dir: &Path) -> String {
    let output = std::process::Command::new("git")
        .args(["rev-parse", "HEAD"])
        .current_dir(dir)
        .output()
        .unwrap();
    String::from_utf8_lossy(&output.stdout).trim().to_owned()
}

#[test]
fn previews_updates_and_roll_backs() {
    if !have_git() {
        eprintln!("git is not installed; skipping");
        return;
    }
    let base = scratch("pins");
    let repository = base.join("repository");
    let packages = base.join("plugin-packages");
    std::fs::create_dir_all(&repository).unwrap();
    let init = std::process::Command::new("git")
        .args(["init", "-q", "-b", "main"])
        .current_dir(&repository)
        .output()
        .unwrap();
    assert!(init.status.success());
    let version = |number: &str, permissions: &str| {
        write_plugin(
            &repository,
            &plugin_json(
                "@acme/pins",
                number,
                &format!(r#""name": "Pins"{permissions}"#),
            ),
            "return function() end",
        );
    };
    version("1.0.0", "");
    commit_all(&repository, "one");
    version("2.0.0", "");
    commit_all(&repository, "two");
    let second = head_of(&repository);
    let url = repository.display().to_string();

    let mut install = git::install(2, &url, None, None, None, Some(packages.clone())).unwrap();
    git::finish(&mut install);
    let package = install.installed().unwrap().clone();
    assert_eq!(package.commit, second);
    version("3.0.0", r#", "permissions": { "document": "write" }"#);
    commit_all(&repository, "three");
    let third = head_of(&repository);
    let mut check = git::preview(3, &url, None, "@acme/pins", packages.clone()).unwrap();
    let events = git::finish(&mut check);
    assert_eq!(events.last().unwrap()["stage"], "preview", "{events:?}");
    let preview = check.previewed().unwrap().clone();
    assert_eq!(preview.commit, third);
    assert_eq!(preview.manifest.version, "3.0.0");
    assert_eq!(preview.manifest.permissions.document, DocumentAccess::Write);
    let text = std::fs::read_to_string(packages.join("@acme/pins").join(manifest::FILE)).unwrap();
    assert!(text.contains("2.0.0"), "a preview leaves the package alone");
    let updated = git::apply_preview(&preview, &packages).unwrap();
    assert_eq!(updated.commit, third);
    assert_eq!(updated.previous.as_ref().unwrap().version, "2.0.0");
    assert_eq!(updated.previous.as_ref().unwrap().commit, second);

    let back = git::roll_back(&updated, &packages).unwrap();
    assert_eq!(back.commit, second);
    assert_eq!(back.previous.as_ref().unwrap().version, "3.0.0");
    let text = std::fs::read_to_string(packages.join("@acme/pins").join(manifest::FILE)).unwrap();
    assert!(text.contains("2.0.0"), "{text}");
    let leftovers: Vec<_> = std::fs::read_dir(&packages)
        .unwrap()
        .filter_map(Result::ok)
        .map(|entry| entry.file_name().to_string_lossy().into_owned())
        .collect();
    assert_eq!(leftovers, vec!["@acme".to_owned()]);
    let _ = std::fs::remove_dir_all(&base);
}

#[test]
fn sdk_template_and_examples_avoid_type_escapes() {
    let parent = scratch("first-party");
    let (made, _) = scaffold::create(&parent, "Fresh", "Ada", &Permissions::default()).unwrap();
    let examples = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../engine/dev/plugins");
    let mut folders: Vec<PathBuf> = std::fs::read_dir(&examples)
        .expect("the example plugins")
        .map(|entry| entry.expect("an entry").path())
        .filter(|path| path.join(manifest::FILE).is_file())
        .collect();
    folders.sort();
    assert!(folders.len() >= 5, "{folders:?}");
    folders.insert(0, made);
    let mut found = Vec::new();
    for folder in &folders {
        let name = folder.file_name().unwrap().to_string_lossy().into_owned();
        for finding in validate::escapes(folder).unwrap() {
            found.push(format!(
                "{name}: {}: {}",
                finding.location().unwrap_or_default(),
                finding.message
            ));
        }
    }
    let _ = std::fs::remove_dir_all(parent);
    found.dedup();
    assert!(
        found.is_empty(),
        "{} escapes:\n{}",
        found.len(),
        found.join("\n")
    );
}
