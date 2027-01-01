use super::*;

#[test]
fn canonicalize_resolves_named_directory() {
    let dir = asterune_testkit::scratch("fs-canonicalize");
    let file = dir.join("a.txt");
    std::fs::write(&file, b"x").unwrap();
    let found = canonicalize(dir.join(".").join("a.txt")).unwrap();
    assert!(found.is_absolute());
    assert_eq!(std::fs::read(&found).unwrap(), b"x");
    assert!(
        !found.to_string_lossy().starts_with(r"\\?\"),
        "{}",
        found.display()
    );
    std::fs::remove_dir_all(dir).unwrap();
}

#[cfg(windows)]
#[test]
fn verbatim_prefix_removal_preserves_path_semantics() {
    let plain = |text: &str| simplified(PathBuf::from(text));
    assert_eq!(
        plain(r"\\?\C:\Users\me\Game"),
        PathBuf::from(r"C:\Users\me\Game")
    );
    assert_eq!(plain(r"\\?\C:\"), PathBuf::from(r"C:\"));
    assert_eq!(
        plain(r"\\?\UNC\server\share\dir"),
        PathBuf::from(r"\\server\share\dir")
    );
    for kept in [
        r"\\?\C:\dir\trailing.",
        r"\\?\C:\dir\trailing ",
        r"\\?\C:\dir\con",
        r"\\?\C:\dir\NUL.txt",
        r"\\?\C:\dir\com1",
        r"\\?\C:\dir\lpt²",
        r"\\?\C:\dir\..\up",
        r"\\?\GLOBALROOT\Device\x",
    ] {
        assert_eq!(plain(kept), PathBuf::from(kept), "{kept}");
    }
    assert_eq!(
        plain(r"\\?\C:\dir\console"),
        PathBuf::from(r"C:\dir\console")
    );
    assert_eq!(plain(r"\\?\C:\dir\com10"), PathBuf::from(r"C:\dir\com10"));
    let long = format!(r"\\?\C:\{}", "a".repeat(300));
    assert_eq!(plain(&long), PathBuf::from(&long));
}

#[cfg(windows)]
#[test]
fn native_uses_backslashes_only() {
    assert_eq!(
        native(Path::new(r"C:\Users\me/Game/assets")),
        PathBuf::from(r"C:\Users\me\Game\assets")
    );
    assert_eq!(
        native(Path::new(r"\\?\C:\Users\me")),
        PathBuf::from(r"C:\Users\me")
    );
    assert_eq!(
        native(Path::new(r"\\server\share/dir")),
        PathBuf::from(r"\\server\share\dir")
    );
}

#[test]
fn file_urls_resolve_to_paths() {
    assert_eq!(from_file_url("https://example.com/x"), None);
    assert_eq!(from_file_url("/tmp/x"), None);
    if cfg!(windows) {
        assert_eq!(
            from_file_url("file:///C:/Videos/clip.mp4"),
            Some("C:/Videos/clip.mp4")
        );
        assert!(Path::new(from_file_url("file:///C:/Videos/clip.mp4").unwrap()).is_absolute());
    } else {
        assert_eq!(from_file_url("file:///tmp/clip.mp4"), Some("/tmp/clip.mp4"));
    }
}
