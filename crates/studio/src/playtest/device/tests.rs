use super::*;
use std::fs;
use std::path::PathBuf;

fn scratch(tag: &str) -> PathBuf {
    asterune_testkit::scratch(&format!("device-assets-{tag}"))
}

#[test]
fn packages_visible_files_in_path_order_including_uncatalogued_content() {
    let root = scratch("visible");
    fs::create_dir_all(root.join("nested/empty")).unwrap();
    fs::create_dir_all(root.join(".cache")).unwrap();
    for (name, bytes) in [
        ("z.model", "model"),
        ("nested/raw.data", "raw"),
        (".index.json", "hidden"),
        (".cache/image.png", "hidden subtree"),
    ] {
        fs::write(root.join(name), bytes).unwrap();
    }
    let mut files = Vec::new();
    assert!(asset_files(&root, &mut files).unwrap());
    assert_eq!(files.len(), 2);
    for ((name, source), (expected, bytes)) in files.iter().zip([
        ("assets/nested/raw.data", "raw"),
        ("assets/z.model", "model"),
    ]) {
        assert_eq!(name, expected);
        let Source::Path(path) = source else {
            panic!("asset should be a file source")
        };
        assert_eq!(fs::read_to_string(path).unwrap(), bytes);
    }
    fs::remove_dir_all(root).unwrap();
}

#[test]
fn missing_library_is_optional_but_invalid_library_is_error() {
    let root = scratch("roots");
    let mut files = Vec::new();
    assert!(!asset_files(&root.join("missing"), &mut files).unwrap());
    fs::write(root.join("file"), b"not a directory").unwrap();
    let error = asset_files(&root.join("file"), &mut files).unwrap_err();
    assert!(error.to_string().contains("file"), "{error:#}");
    assert!(files.is_empty());
    assert!(asset_files(&root, &mut files).unwrap());
    fs::remove_dir_all(root).unwrap();
}

#[cfg(unix)]
#[test]
fn read_errors_abort_packaging_after_files_already_seen() {
    use std::os::unix::fs::PermissionsExt;
    let root = scratch("unreadable");
    fs::write(root.join("a.png"), b"first").unwrap();
    let denied = root.join("denied");
    fs::create_dir(&denied).unwrap();
    fs::set_permissions(&denied, fs::Permissions::from_mode(0o0)).unwrap();
    if fs::read_dir(&denied).is_err() {
        let mut files = Vec::new();
        let error = asset_files(&root, &mut files).unwrap_err();
        assert_eq!(
            files.len(),
            1,
            "packaging encountered a file before the error"
        );
        assert!(
            error.to_string().contains(&denied.display().to_string()),
            "{error:#}"
        );
    }
    fs::set_permissions(&denied, fs::Permissions::from_mode(0o700)).unwrap();
    fs::remove_dir_all(root).unwrap();
}

#[cfg(unix)]
#[test]
fn rejects_links_including_cycles_broken_links_and_linked_root() {
    use std::os::unix::fs::symlink;
    let root = scratch("links");
    let tree = root.join("assets");
    fs::create_dir(&tree).unwrap();
    for target in [&tree, &root.join("missing")] {
        let link = tree.join("link");
        symlink(target, &link).unwrap();
        let error = asset_files(&tree, &mut Vec::new()).unwrap_err();
        assert!(error.to_string().contains("symbolic link"), "{error:#}");
        assert!(error.to_string().contains(&link.display().to_string()));
        fs::remove_file(link).unwrap();
    }
    let link = root.join("linked-root");
    symlink(&tree, &link).unwrap();
    assert!(asset_files(&link, &mut Vec::new()).is_err());
    fs::remove_dir_all(root).unwrap();
}

#[cfg(unix)]
#[test]
fn special_entries_are_not_sent_as_file_sources() {
    let root = scratch("special");
    let _socket = asterune_testkit::socket_fixture(&root.join("socket.png")).unwrap();
    let mut files = Vec::new();
    assert!(asset_files(&root, &mut files).unwrap());
    assert!(files.is_empty());
    fs::remove_dir_all(root).unwrap();
}
