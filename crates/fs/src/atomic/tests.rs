use super::*;

fn scratch(name: &str) -> PathBuf {
    asterune_testkit::scratch(&format!("atomic-{name}"))
}

#[test]
fn destination_changes_only_after_complete_write() {
    let root = scratch("replace");
    let path = root.join("world.astx");
    write(&path, b"original").unwrap();
    write_with(&path, |file| {
        file.write_all(b"first")?;
        assert_eq!(fs::read(&path)?, b"original");
        file.write_all(b"second")?;
        assert_eq!(fs::read(&path)?, b"original");
        Ok(())
    })
    .unwrap();
    assert_eq!(fs::read(&path).unwrap(), b"firstsecond");
    assert_eq!(fs::read_dir(&root).unwrap().count(), 1);
    fs::remove_dir_all(root).unwrap();
}

#[test]
fn failed_write_keeps_original_and_removes_temporary() {
    let root = scratch("failure");
    let path = root.join("prefs.json");
    write(&path, b"original").unwrap();
    let error = write_with(&path, |file| {
        file.write_all(b"partial")?;
        Err(io::Error::other("writer failed"))
    })
    .unwrap_err();
    assert_eq!(error.to_string(), "writer failed");
    assert_eq!(fs::read(&path).unwrap(), b"original");
    assert_eq!(fs::read_dir(&root).unwrap().count(), 1);
    fs::remove_dir_all(root).unwrap();
}

#[test]
fn panic_keeps_original_and_removes_temporary() {
    let root = scratch("panic");
    let path = root.join("prefs.json");
    write(&path, b"original").unwrap();
    let panic = std::panic::catch_unwind(|| {
        let _ = write_with(&path, |file| {
            file.write_all(b"partial")?;
            panic!("writer panicked");
        });
    });
    assert!(panic.is_err());
    assert_eq!(fs::read(&path).unwrap(), b"original");
    assert_eq!(fs::read_dir(&root).unwrap().count(), 1);
    fs::remove_dir_all(root).unwrap();
}

#[test]
fn failed_rename_keeps_destination_and_removes_temporary() {
    let root = scratch("rename");
    let path = root.join("directory");
    fs::create_dir(&path).unwrap();
    fs::write(path.join("keep"), b"original").unwrap();
    assert!(write(&path, b"replacement").is_err());
    assert_eq!(fs::read(path.join("keep")).unwrap(), b"original");
    assert_eq!(fs::read_dir(&root).unwrap().count(), 1);
    fs::remove_dir_all(root).unwrap();
}

#[test]
fn missing_parent_is_reported_without_creating_directories() {
    let root = scratch("missing");
    let path = root.join("missing/file");
    assert_eq!(
        write(&path, b"x").unwrap_err().kind(),
        io::ErrorKind::NotFound
    );
    assert_eq!(fs::read_dir(&root).unwrap().count(), 0);
    fs::remove_dir_all(root).unwrap();
}

#[test]
fn path_without_file_name_is_rejected() {
    assert_eq!(
        write(Path::new(""), b"x").unwrap_err().kind(),
        io::ErrorKind::InvalidInput
    );
}

#[test]
fn concurrent_writers_commit_separate_complete_files() {
    let root = scratch("concurrent");
    let path = root.join("prefs.json");
    let bodies: Vec<Vec<u8>> = (0..4u8).map(|i| vec![b'a' + i; 64 * 1024]).collect();
    std::thread::scope(|scope| {
        for body in &bodies {
            let path = &path;
            scope.spawn(move || {
                for _ in 0..25 {
                    write(path, body).unwrap();
                }
            });
        }
    });
    assert!(bodies.contains(&fs::read(&path).unwrap()));
    assert_eq!(fs::read_dir(&root).unwrap().count(), 1);
    fs::remove_dir_all(root).unwrap();
}

#[test]
fn copy_streams_and_preserves_destination_on_source_failure() {
    let root = scratch("copy");
    let source = root.join("source");
    let path = root.join("destination");
    let bytes = vec![42; 128 * 1024];
    fs::write(&source, &bytes).unwrap();
    copy(&path, &source).unwrap();
    assert_eq!(fs::read(&path).unwrap(), bytes);
    assert!(copy(&path, &root.join("missing")).is_err());
    assert_eq!(fs::read(&path).unwrap(), bytes);
    assert_eq!(fs::read_dir(&root).unwrap().count(), 2);
    fs::remove_dir_all(root).unwrap();
}

#[cfg(unix)]
#[test]
fn private_permissions_apply_before_writing_and_after_replacement() {
    use std::os::unix::fs::PermissionsExt;
    let root = scratch("private");
    let path = root.join("session.json");
    write(&path, b"original").unwrap();
    fs::set_permissions(&path, fs::Permissions::from_mode(0o644)).unwrap();
    Options::default()
        .private(true)
        .write_with(&path, |file| {
            assert_eq!(file.metadata()?.permissions().mode() & 0o777, 0o600);
            file.write_all(b"secret")
        })
        .unwrap();
    assert_eq!(
        fs::metadata(&path).unwrap().permissions().mode() & 0o777,
        0o600
    );
    assert_eq!(fs::read(&path).unwrap(), b"secret");
    fs::remove_dir_all(root).unwrap();
}

#[cfg(unix)]
#[test]
fn replacement_overwrites_symlink_not_target() {
    let root = scratch("symlink");
    let target = root.join("target");
    let path = root.join("link");
    fs::write(&target, b"original").unwrap();
    std::os::unix::fs::symlink(&target, &path).unwrap();
    write(&path, b"replacement").unwrap();
    assert!(!fs::symlink_metadata(&path).unwrap().is_symlink());
    assert_eq!(fs::read(&path).unwrap(), b"replacement");
    assert_eq!(fs::read(&target).unwrap(), b"original");
    fs::remove_dir_all(root).unwrap();
}

#[cfg(all(unix, not(target_vendor = "apple")))]
#[test]
fn non_utf8_file_names_are_preserved() {
    use std::ffi::OsString;
    use std::os::unix::ffi::OsStringExt;
    let root = scratch("non-utf8");
    let path = root.join(OsString::from_vec(b"file-\xff".to_vec()));
    write(&path, b"original").unwrap();
    write(&path, b"replacement").unwrap();
    assert_eq!(fs::read(&path).unwrap(), b"replacement");
    assert_eq!(fs::read_dir(&root).unwrap().count(), 1);
    fs::remove_dir_all(root).unwrap();
}

#[cfg(windows)]
#[test]
fn non_utf16_file_names_are_preserved() {
    use std::ffi::OsString;
    use std::os::windows::ffi::OsStringExt;
    let root = scratch("non-utf16");
    let name: Vec<u16> = "file-".encode_utf16().chain([0xD800]).collect();
    let path = root.join(OsString::from_wide(&name));
    write(&path, b"original").unwrap();
    write(&path, b"replacement").unwrap();
    assert_eq!(fs::read(&path).unwrap(), b"replacement");
    assert_eq!(fs::read_dir(&root).unwrap().count(), 1);
    fs::remove_dir_all(root).unwrap();
}

#[cfg(windows)]
#[test]
fn replacement_waits_for_blocking_reader() {
    use std::os::windows::fs::OpenOptionsExt;
    const FILE_SHARE_READ: u32 = 1;
    let root = scratch("held");
    let path = root.join("prefs.json");
    fs::write(&path, b"original").unwrap();
    let held = OpenOptions::new()
        .read(true)
        .share_mode(FILE_SHARE_READ)
        .open(&path)
        .unwrap();
    let releasing = std::thread::spawn(move || {
        std::thread::sleep(std::time::Duration::from_millis(200));
        drop(held);
    });
    write(&path, b"replacement").unwrap();
    releasing.join().unwrap();
    assert_eq!(fs::read(&path).unwrap(), b"replacement");
    assert_eq!(fs::read_dir(&root).unwrap().count(), 1);
    fs::remove_dir_all(root).unwrap();
}

#[test]
fn file_name_at_component_limit_can_be_replaced() {
    let root = scratch("long-name");
    let path = root.join("x".repeat(255));
    fs::write(&path, b"original").unwrap();
    write(&path, b"replacement").unwrap();
    assert_eq!(fs::read(&path).unwrap(), b"replacement");
    assert_eq!(fs::read_dir(&root).unwrap().count(), 1);
    fs::remove_dir_all(root).unwrap();
}
