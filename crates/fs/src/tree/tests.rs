use super::*;

fn scratch(name: &str) -> PathBuf {
    asterune_testkit::scratch(&format!("tree-{name}"))
}

fn entries(walk: Walk) -> Vec<(PathBuf, Kind)> {
    walk.map(|entry| {
        let entry = entry.unwrap();
        (entry.relative, entry.kind)
    })
    .collect()
}

#[test]
fn depth_first_walk_sorts_all_entries_by_filename() {
    let root = scratch("ordered");
    fs::create_dir_all(root.join("b/empty")).unwrap();
    fs::write(root.join("z"), b"last").unwrap();
    fs::write(root.join("b/a"), b"nested").unwrap();
    fs::write(root.join(".hidden"), b"first").unwrap();
    let found = entries(Walk::new(&root));
    assert_eq!(
        found,
        [
            ("", Kind::Directory),
            (".hidden", Kind::File),
            ("b", Kind::Directory),
            ("b/a", Kind::File),
            ("b/empty", Kind::Directory),
            ("z", Kind::File),
        ]
        .map(|(path, kind)| (PathBuf::from(path), kind))
    );
    fs::remove_dir_all(root).unwrap();
}

#[test]
fn hidden_policy_preserves_explicit_hidden_root() {
    let root = scratch("hidden").join(".assets");
    fs::create_dir_all(root.join(".private/deep")).unwrap();
    fs::write(root.join(".private/deep/secret"), b"secret").unwrap();
    fs::write(root.join("visible"), b"yes").unwrap();
    fs::write(root.join(".file"), b"no").unwrap();
    assert_eq!(
        entries(Walk::new(&root).skip_hidden()),
        vec![
            (PathBuf::new(), Kind::Directory),
            ("visible".into(), Kind::File)
        ]
    );
    fs::remove_dir_all(root.parent().unwrap()).unwrap();
}

#[test]
fn invalid_root_reports_path_once() {
    let root = scratch("roots");
    fs::write(root.join("file"), b"data").unwrap();
    for (name, kind) in [
        ("missing", io::ErrorKind::NotFound),
        ("file", io::ErrorKind::NotADirectory),
    ] {
        let path = root.join(name);
        let mut walk = Walk::new(&path);
        let error = walk.next().unwrap().unwrap_err();
        assert_eq!(error.path(), path);
        assert_eq!(error.io_error().kind(), kind);
        assert!(std::error::Error::source(&error).is_some());
        assert!(walk.next().is_none());
        assert!(walk.next().is_none());
    }
    fs::remove_dir_all(root).unwrap();
}

#[test]
fn entry_error_aborts_walk() {
    let root = scratch("entry-error");
    fs::write(root.join("a"), b"first").unwrap();
    fs::create_dir(root.join("b")).unwrap();
    fs::write(root.join("z"), b"last").unwrap();
    let mut walk = Walk::new(&root);
    assert_eq!(walk.next().unwrap().unwrap().path(), root);
    fs::remove_dir(root.join("b")).unwrap();
    assert_eq!(walk.next().unwrap().unwrap().relative(), Path::new("a"));
    let error = walk.next().unwrap().unwrap_err();
    assert_eq!(error.path(), root.join("b"));
    assert_eq!(error.io_error().kind(), io::ErrorKind::NotFound);
    assert!(walk.next().is_none());
    fs::remove_dir_all(root).unwrap();
}

#[cfg(unix)]
#[test]
fn unreadable_directory_is_error_with_path() {
    use std::os::unix::fs::PermissionsExt;
    let root = scratch("unreadable");
    let denied = root.join("denied");
    fs::create_dir(&denied).unwrap();
    fs::set_permissions(&denied, fs::Permissions::from_mode(0o0)).unwrap();
    if fs::read_dir(&denied).is_err() {
        let mut walk = Walk::new(&root);
        assert_eq!(walk.next().unwrap().unwrap().kind(), Kind::Directory);
        let error = walk.next().unwrap().unwrap_err();
        assert_eq!(error.path(), denied);
        assert_eq!(error.io_error().kind(), io::ErrorKind::PermissionDenied);
        assert!(walk.next().is_none());
    }
    fs::set_permissions(&denied, fs::Permissions::from_mode(0o700)).unwrap();
    fs::remove_dir_all(root).unwrap();
}

#[cfg(unix)]
#[test]
fn walk_reports_symlinks_without_following() {
    use std::os::unix::fs::symlink;
    let root = scratch("links");
    let tree = root.join("tree");
    fs::create_dir(&tree).unwrap();
    fs::write(root.join("outside"), b"outside").unwrap();
    symlink(root.join("outside"), tree.join("file")).unwrap();
    symlink(&tree, tree.join("loop")).unwrap();
    symlink(root.join("absent"), tree.join("missing")).unwrap();
    let found = entries(Walk::new(&tree));
    assert_eq!(found.len(), 4);
    assert!(found[1..].iter().all(|(_, kind)| *kind == Kind::Symlink));
    let link = root.join("linked-root");
    symlink(&tree, &link).unwrap();
    assert_eq!(
        entries(Walk::new(&link)),
        vec![(PathBuf::new(), Kind::Symlink)]
    );
    fs::remove_dir_all(root).unwrap();
}

#[cfg(windows)]
#[test]
fn walk_reports_junctions_without_following() {
    let root = scratch("junctions");
    let tree = root.join("tree");
    fs::create_dir(&tree).unwrap();
    fs::write(tree.join("file"), b"inside").unwrap();
    let status = std::process::Command::new("cmd")
        .arg("/C")
        .arg("mklink")
        .arg("/J")
        .arg(tree.join("loop"))
        .arg(&tree)
        .stdout(std::process::Stdio::null())
        .status()
        .unwrap();
    assert!(status.success());
    assert_eq!(
        entries(Walk::new(&tree)),
        vec![
            (PathBuf::new(), Kind::Directory),
            ("file".into(), Kind::File),
            ("loop".into(), Kind::Symlink),
        ]
    );
    fs::remove_dir_all(root).unwrap();
}

#[cfg(unix)]
#[test]
fn walk_classifies_special_entries_without_opening() {
    let root = scratch("special");
    let _socket = asterune_testkit::socket_fixture(&root.join("socket")).unwrap();
    assert_eq!(
        entries(Walk::new(&root)),
        vec![
            (PathBuf::new(), Kind::Directory),
            ("socket".into(), Kind::Other)
        ]
    );
    fs::remove_dir_all(root).unwrap();
}
