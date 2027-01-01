use std::io::{ErrorKind, Read, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};

use super::*;

macro_rules! same_as_disk {
    ($name:ident, |$fs:ident, $root:ident| $steps:block) => {
        #[test]
        fn $name() {
            let disk = {
                use std::fs as $fs;
                let folder = std::env::temp_dir().join(format!(
                    "asterune-platform-{}-{}",
                    stringify!($name),
                    std::process::id()
                ));
                let _ = std::fs::remove_dir_all(&folder);
                std::fs::create_dir_all(&folder).unwrap();
                let $root: &Path = &folder;
                let outcome = $steps;
                std::fs::remove_dir_all(&folder).unwrap();
                outcome
            };
            let memory = {
                use super::super::memory as $fs;
                let folder = PathBuf::from("/").join(stringify!($name));
                create_dir_all(&folder).unwrap();
                let $root: &Path = &folder;
                $steps
            };
            assert_eq!(memory, disk);
        }
    };
}

fn kind<T>(result: std::io::Result<T>) -> Option<ErrorKind> {
    result.err().map(|error| error.kind())
}

same_as_disk!(errors_match_disk, |fs, root| {
    fs::write(root.join("file"), b"x").unwrap();
    fs::create_dir_all(root.join("dir/inner")).unwrap();
    [
        kind(fs::read(root.join("none"))),
        kind(fs::write(root.join("none/file"), b"x")),
        kind(fs::write(root.join("file/below"), b"x")),
        kind(fs::write(root.join("dir"), b"x")),
        kind(fs::create_dir(root.join("dir"))),
        kind(fs::create_dir(root.join("none/dir"))),
        kind(fs::remove_dir(root.join("dir"))),
        kind(fs::remove_dir(root.join("file"))),
        kind(fs::remove_file(root.join("none"))),
        kind(fs::rename(root.join("none"), root.join("other"))),
        kind(fs::rename(root.join("dir"), root.join("dir/inner/dir"))),
        kind(fs::read_dir(root.join("file"))),
        kind(fs::File::open(root.join("none"))),
        kind(fs::File::create_new(root.join("file"))),
    ]
});

same_as_disk!(renamed_folder_keeps_files, |fs, root| {
    fs::create_dir_all(root.join("a/b")).unwrap();
    fs::write(root.join("a/b/file"), b"kept").unwrap();
    fs::write(root.join("a.txt"), b"beside").unwrap();
    fs::rename(root.join("a"), root.join("c")).unwrap();
    let mut names: Vec<_> = fs::read_dir(root)
        .unwrap()
        .map(|entry| entry.unwrap().file_name())
        .collect();
    names.sort();
    (
        names,
        fs::read(root.join("c/b/file")).unwrap(),
        fs::metadata(root.join("a/b/file")).is_ok(),
    )
});

same_as_disk!(open_file_reads_writes_and_seeks, |fs, root| {
    let path = root.join("file");
    let mut file = fs::File::create_new(&path).unwrap();
    file.write_all(b"hello world").unwrap();
    file.seek(SeekFrom::Start(6)).unwrap();
    file.write_all(b"there!").unwrap();
    let past_start = kind(file.seek(SeekFrom::Current(-100)));
    file.seek(SeekFrom::End(-6)).unwrap();
    let mut tail = String::new();
    file.read_to_string(&mut tail).unwrap();
    let mut log = fs::File::options().append(true).open(&path).unwrap();
    log.write_all(b"+").unwrap();
    let unreadable = log.read(&mut [0; 1]).is_err();
    (
        fs::read_to_string(&path).unwrap(),
        tail,
        past_start,
        unreadable,
        fs::metadata(&path).unwrap().len(),
    )
});

same_as_disk!(tree_removal_preserves_siblings, |fs, root| {
    fs::create_dir_all(root.join("a/b")).unwrap();
    fs::write(root.join("a/b/file"), b"").unwrap();
    fs::write(root.join("ab"), b"").unwrap();
    fs::remove_dir_all(root.join("a")).unwrap();
    (
        fs::metadata(root.join("a")).is_ok(),
        fs::metadata(root.join("ab")).is_ok(),
    )
});

same_as_disk!(lock_refused_until_released, |fs, root| {
    let path = root.join("lock");
    fs::write(&path, b"").unwrap();
    let open = || fs::File::open(&path).unwrap();
    let refused =
        |result: Result<(), fs::TryLockError>| matches!(result, Err(fs::TryLockError::WouldBlock));
    let (first, second) = (open(), open());
    first.try_lock().unwrap();
    let mut seen = vec![
        refused(second.try_lock()),
        refused(second.try_lock_shared()),
    ];
    drop(first);
    let third = open();
    seen.extend([
        refused(second.try_lock_shared()),
        refused(third.try_lock_shared()),
        refused(open().try_lock()),
    ]);
    second.unlock().unwrap();
    seen.push(refused(open().try_lock()));
    third.unlock().unwrap();
    seen.push(refused(open().try_lock()));
    seen
});

same_as_disk!(hard_link_preserves_contents_after_unlink, |fs, root| {
    fs::write(root.join("a"), b"x").unwrap();
    fs::hard_link(root.join("a"), root.join("b")).unwrap();
    let again = kind(fs::hard_link(root.join("a"), root.join("b")));
    fs::remove_file(root.join("a")).unwrap();
    (again, fs::read(root.join("b")).unwrap())
});

#[test]
fn changes_name_written_and_removed_files_once() {
    put("/saves/old", b"1".to_vec()).unwrap();
    put("/saves/kept", b"2".to_vec()).unwrap();
    write("/saves/new", b"3").unwrap();
    write("/saves/new", b"4").unwrap();
    rename("/saves/old", "/saves/moved").unwrap();
    put("/saves-not", Vec::new()).unwrap();
    write("/saves-not", b"5").unwrap();
    let written = |path: &str, bytes: &[u8]| Change::Written(path.into(), Arc::new(bytes.to_vec()));
    assert_eq!(
        take_changes("/saves"),
        [
            written("/saves/moved", b"1"),
            written("/saves/new", b"4"),
            Change::Removed("/saves/old".into()),
        ]
    );
    assert_eq!(take_changes("/saves"), []);
}

#[test]
fn rejected_changes_retry_with_latest_state() {
    create_dir_all("/refused").unwrap();
    write("/refused/edited", b"1").unwrap();
    write("/refused/removed", b"2").unwrap();
    let taken = take_changes("/refused");
    write("/refused/edited", b"3").unwrap();
    remove_file("/refused/removed").unwrap();
    take_changes("/refused");
    not_kept(taken.iter().map(|change| change.path().to_owned()));
    assert_eq!(
        take_changes("/refused"),
        [
            Change::Made("/refused".into()),
            Change::Written("/refused/edited".into(), Arc::new(b"3".to_vec())),
            Change::Removed("/refused/removed".into()),
        ]
    );
}

#[test]
fn changes_report_created_and_removed_folders() {
    put("/folders/old/file", b"1".to_vec()).unwrap();
    put_dir("/folders/kept").unwrap();
    assert_eq!(take_changes("/folders"), []);

    create_dir("/folders/empty").unwrap();
    create_dir_all("/folders/deep/er").unwrap();
    rename("/folders/old", "/folders/new").unwrap();
    remove_dir("/folders/kept").unwrap();
    let made = |path: &str| Change::Made(path.into());
    let removed = |path: &str| Change::Removed(path.into());
    assert_eq!(
        take_changes("/folders"),
        [
            made("/folders/deep"),
            made("/folders/deep/er"),
            made("/folders/empty"),
            removed("/folders/kept"),
            made("/folders/new"),
            Change::Written("/folders/new/file".into(), Arc::new(b"1".to_vec())),
            removed("/folders/old"),
            removed("/folders/old/file"),
        ]
    );
}

#[test]
fn finished_changes_wait_for_writers() {
    create_dir_all("/open").unwrap();
    take_changes("/open");
    let written = |bytes: &[u8]| {
        vec![Change::Written(
            "/open/file".into(),
            Arc::new(bytes.to_vec()),
        )]
    };
    let mut first = File::create("/open/file").unwrap();
    let mut second = File::options().append(true).open("/open/file").unwrap();
    first.write_all(b"half").unwrap();
    drop(first);
    assert_eq!(take_finished("/open"), []);
    second.write_all(b" whole").unwrap();
    drop(second);

    let reader = File::open("/open/file").unwrap();
    assert_eq!(take_finished("/open"), written(b"half whole"));
    drop(reader);
    assert_eq!(take_finished("/open"), []);
}

fn around(files: &[(&str, &str)]) {
    shared::AROUND.set(
        files
            .iter()
            .map(|(path, text)| (PathBuf::from(path), text.as_bytes().to_vec()))
            .collect(),
    );
}

#[test]
fn missing_local_file_reads_from_host_page() {
    around(&[
        ("/around-read/a.txt", "theirs"),
        ("/around-read/b.txt", "b"),
    ]);
    put("/around-read/b.txt", b"mine".to_vec()).unwrap();

    assert_eq!(read("/around-read/a.txt").unwrap(), b"theirs");
    assert_eq!(read("/around-read/b.txt").unwrap(), b"mine");
    let mut file = File::open("/around-read/a.txt").unwrap();
    file.seek(SeekFrom::End(-2)).unwrap();
    let mut end = String::new();
    file.read_to_string(&mut end).unwrap();
    assert_eq!(end, "rs");
    assert_eq!(
        read("/around-read/c.txt").unwrap_err().kind(),
        io::ErrorKind::NotFound
    );
}

#[test]
fn folder_lists_both_pages_files_once() {
    around(&[
        ("/around-list/a", ""),
        ("/around-list/sub/deep", ""),
        ("/around-list/b", "12"),
    ]);
    put("/around-list/b", b"123".to_vec()).unwrap();
    put("/around-list/c", Vec::new()).unwrap();

    let found: Vec<_> = read_dir("/around-list")
        .unwrap()
        .map(|entry| entry.unwrap())
        .map(|entry| {
            let metadata = entry.metadata().unwrap();
            let name = entry.file_name().into_string().unwrap();
            (name, metadata.is_dir(), metadata.len())
        })
        .collect();
    assert_eq!(
        found,
        [
            ("a".to_owned(), false, 0),
            ("b".to_owned(), false, 3),
            ("c".to_owned(), false, 0),
            ("sub".to_owned(), true, 0),
        ]
    );
}

#[test]
fn local_write_preserves_host_files() {
    around(&[("/around-write/a", "theirs")]);
    write("/around-write/new", "mine").unwrap();
    let mut file = OpenOptions::new()
        .append(true)
        .open("/around-write/a")
        .unwrap();
    file.write_all(b" and mine").unwrap();

    assert_eq!(read("/around-write/a").unwrap(), b"theirs and mine");
    assert_eq!(
        shared::contents(Path::new("/around-write/a")).unwrap(),
        b"theirs"
    );
    let changed = take_changes("/around-write");
    assert_eq!(changed.len(), 2, "{changed:?}");
}

#[test]
fn temporary_file_deletion_propagates_to_host() {
    let file = std::env::temp_dir().join("around-remove");
    around(&[(file.to_str().unwrap(), "theirs")]);
    remove_file(&file).unwrap();
    assert!(shared::contents(&file).is_none());
    assert_eq!(
        remove_file(&file).unwrap_err().kind(),
        io::ErrorKind::NotFound
    );
}

#[test]
fn borrowed_file_deletion_preserves_host_copy() {
    around(&[
        ("/around-hide/read", "theirs"),
        ("/around-hide/written", "theirs"),
    ]);
    write("/around-hide/written", "mine").unwrap();
    for file in ["/around-hide/read", "/around-hide/written"] {
        remove_file(file).unwrap();
        assert_eq!(shared::contents(Path::new(file)).unwrap(), b"theirs");
        let missing = [
            read(file).unwrap_err(),
            metadata(file).unwrap_err(),
            File::open(file).unwrap_err(),
            remove_file(file).unwrap_err(),
        ];
        assert!(
            missing
                .iter()
                .all(|error| error.kind() == io::ErrorKind::NotFound),
            "{file}: {missing:?}"
        );
    }
    assert_eq!(read_dir("/around-hide").unwrap().count(), 0);

    write("/around-hide/read", "new").unwrap();
    assert_eq!(read("/around-hide/read").unwrap(), b"new");
}
