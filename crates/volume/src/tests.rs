use std::io::{Read, Seek, SeekFrom};
use std::path::PathBuf;

use crate::*;

fn scratch(tag: &str) -> PathBuf {
    asterune_testkit::scratch(&format!("volume-{tag}"))
}

fn bytes(len: usize, noisy: bool) -> Vec<u8> {
    let mut state = 0x1234_5678u32;
    (0..len)
        .map(|index| {
            if noisy {
                state ^= state << 13;
                state ^= state >> 17;
                state ^= state << 5;
                state as u8
            } else {
                (index % 251) as u8
            }
        })
        .collect()
}

fn writer(key: Option<Key>) -> Writer {
    Writer::new(WriteOptions {
        key,
        level: 3,
        volume_limit: None,
    })
}

#[test]
fn round_trips_open_and_sealed() {
    for sealed in [false, true] {
        let dir = scratch(if sealed { "sealed" } else { "open" });
        let key = sealed.then(|| Key::generate().unwrap());
        let mut volume = writer(key.clone());
        let big = bytes(BLOCK_SIZE as usize * 3 + 17, true);
        let text = bytes(BLOCK_SIZE as usize + 5, false);
        volume
            .add_bytes("game.astg", text.clone(), Packing::Compress)
            .unwrap();
        volume
            .add_bytes("assets/video/intro.mp4", big.clone(), Packing::Store)
            .unwrap();
        volume
            .add_bytes("assets/empty.txt", Vec::new(), Packing::Compress)
            .unwrap();
        let from_disk = dir.join("loose.bin");
        std::fs::write(&from_disk, &big).unwrap();
        volume
            .add_file("assets/copy.bin", from_disk, Packing::Compress)
            .unwrap();
        let path = dir.join("Game.astv");
        let written = volume.write(&Target::File(path.clone())).unwrap();
        assert_eq!(written.volumes, vec![path.clone()]);
        assert_eq!(
            written.deduplicated, 1,
            "the copy shares the video's blocks"
        );
        assert_eq!(written.sealed, sealed);

        let opened = Volume::open(&path, key.as_ref()).unwrap();
        assert_eq!(opened.is_sealed(), sealed);
        assert_eq!(opened.len(), 4);
        assert_eq!(opened.read("game.astg").unwrap(), text);
        assert_eq!(opened.read("/assets/video/intro.mp4").unwrap(), big);
        assert_eq!(opened.read("assets\\copy.bin").unwrap(), big);
        assert!(opened.read("assets/empty.txt").unwrap().is_empty());
        assert!(matches!(opened.read("nothing"), Err(Error::NotFound(_))));
        assert!(matches!(
            opened.read_limited("game.astg", 10),
            Err(Error::TooLarge { .. })
        ));
        let listed: Vec<String> = opened.list("assets").into_iter().map(|e| e.path).collect();
        assert_eq!(
            listed,
            [
                "assets/copy.bin",
                "assets/empty.txt",
                "assets/video/intro.mp4"
            ]
        );
        assert!(opened.is_dir("assets/video"));
        assert!(!opened.is_dir("assets/vid"));

        let mut reader = opened.reader("assets/video/intro.mp4").unwrap();
        let at = BLOCK_SIZE as u64 * 2 - 3;
        reader.seek(SeekFrom::Start(at)).unwrap();
        let mut part = [0u8; 10];
        reader.read_exact(&mut part).unwrap();
        assert_eq!(
            &part,
            &big[at as usize..at as usize + 10],
            "reads across a block edge"
        );
        reader.seek(SeekFrom::End(-4)).unwrap();
        let mut tail = Vec::new();
        reader.read_to_end(&mut tail).unwrap();
        assert_eq!(tail, &big[big.len() - 4..]);
        std::fs::remove_dir_all(dir).unwrap();
    }
}

#[test]
fn sealed_volume_hides_content_and_needs_key() {
    let dir = scratch("hidden");
    let key = Key::generate().unwrap();
    let mut volume = writer(Some(key.clone()));
    let secret = b"local secret = 'the treasure is under the third pillar'".repeat(50);
    volume
        .add_bytes("game.astg", secret.clone(), Packing::Compress)
        .unwrap();
    volume
        .add_bytes("assets/secret-name.png", b"png".to_vec(), Packing::Store)
        .unwrap();
    let path = dir.join("Game.astv");
    volume.write(&Target::File(path.clone())).unwrap();
    let raw = std::fs::read(&path).unwrap();
    for needle in [&b"treasure"[..], b"secret-name", b"assets/"] {
        assert!(
            !raw.windows(needle.len()).any(|window| window == needle),
            "{:?} is readable in a sealed volume",
            String::from_utf8_lossy(needle)
        );
    }
    assert!(matches!(Volume::open(&path, None), Err(Error::Key(_))));
    let other = Key::generate().unwrap();
    assert!(matches!(
        Volume::open(&path, Some(&other)),
        Err(Error::Key(_))
    ));
    assert_eq!(
        Volume::open(&path, Some(&key))
            .unwrap()
            .read("game.astg")
            .unwrap(),
        secret
    );
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn tampering_is_caught() {
    for sealed in [false, true] {
        let dir = scratch("tamper");
        let key = sealed.then(|| Key::generate().unwrap());
        let mut volume = writer(key.clone());
        volume
            .add_bytes("game.astg", bytes(4000, true), Packing::Store)
            .unwrap();
        let path = dir.join("Game.astv");
        volume.write(&Target::File(path.clone())).unwrap();
        let mut raw = std::fs::read(&path).unwrap();
        raw[100] ^= 0x40;
        std::fs::write(&path, &raw).unwrap();
        let opened = Volume::open(&path, key.as_ref()).unwrap();
        assert!(matches!(opened.read("game.astg"), Err(Error::Corrupt(_))));
        std::fs::remove_dir_all(dir).unwrap();
    }
}

#[test]
fn same_content_seals_to_same_bytes() {
    let dir = scratch("stable");
    let key = Key::generate().unwrap();
    let make = |name: &str| {
        let mut volume = writer(Some(key.clone()));
        volume
            .add_bytes("assets/a.bin", bytes(300_000, true), Packing::Compress)
            .unwrap();
        let path = dir.join(name);
        volume.write(&Target::File(path.clone())).unwrap();
        std::fs::read(path).unwrap()
    };
    let (first, second) = (make("one.astv"), make("two.astv"));
    let body = 32..32 + 300_000;
    assert_eq!(
        first[body.clone()],
        second[body],
        "blocks are deterministic"
    );
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn splits_into_numbered_volumes() {
    let dir = scratch("split");
    let key = Key::generate().unwrap();
    let mut volume = Writer::new(WriteOptions {
        key: Some(key.clone()),
        level: 1,
        volume_limit: Some(BLOCK_SIZE as u64 + 4096),
    });
    let content = bytes(BLOCK_SIZE as usize * 3, true);
    volume
        .add_bytes("assets/music.ogg", content.clone(), Packing::Store)
        .unwrap();
    let path = dir.join("Game.astv");
    let written = volume.write(&Target::File(path.clone())).unwrap();
    assert_eq!(
        written.volumes,
        vec![
            path.clone(),
            dir.join("Game.001.astv"),
            dir.join("Game.002.astv")
        ]
    );
    let opened = Volume::open(&path, Some(&key)).unwrap();
    assert_eq!(opened.volume_count(), 3);
    assert_eq!(opened.read("assets/music.ogg").unwrap(), content);

    std::fs::remove_file(dir.join("Game.002.astv")).unwrap();
    assert!(
        Volume::open(&path, Some(&key)).is_err(),
        "a missing volume is an error"
    );
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn executable_trailer_identifies_appended_volume() {
    let dir = scratch("append");
    let program = dir.join("Game.exe");
    let code = bytes(70_000, true);
    std::fs::write(&program, &code).unwrap();
    assert!(
        Volume::find(&program, None).unwrap().is_none(),
        "a plain program carries none"
    );

    let mut volume = writer(None);
    volume
        .add_bytes("game.astg", b"the game".to_vec(), Packing::Compress)
        .unwrap();
    volume.write(&Target::Append(program.clone())).unwrap();
    let raw = std::fs::read(&program).unwrap();
    assert_eq!(&raw[..code.len()], &code[..], "the program is untouched");
    let opened = Volume::find(&program, None).unwrap().unwrap();
    assert_eq!(opened.read("game.astg").unwrap(), b"the game");
    assert_eq!(opened.archive_len() as usize, raw.len() - code.len());
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn paths_are_checked() {
    assert_eq!(normalize_path("/a\\b/c.png").unwrap(), "a/b/c.png");
    for bad in ["", "/", "a//b", "a/../b", "./a", "a/."] {
        assert!(normalize_path(bad).is_err(), "{bad:?}");
    }
    let mut volume = writer(None);
    assert!(
        volume
            .add_bytes("../escape", Vec::new(), Packing::Compress)
            .is_err()
    );
}

#[test]
fn key_slots_round_trip_and_reject_rewrite() {
    let key = Key::generate().unwrap();
    let mut program = bytes(10_000, true);
    program.extend_from_slice(&keyslot::EMPTY);
    program.extend_from_slice(&bytes(500, false));
    assert!(
        keyslot::read(&keyslot::EMPTY).is_none(),
        "an empty slot holds nothing"
    );
    let at = keyslot::locate(&program).unwrap();
    assert_eq!(at, 10_000);
    keyslot::patch(&mut program, &key, keyslot::FLAG_LOCKED).unwrap();
    let slot: [u8; keyslot::SLOT_LEN] = program[at..at + keyslot::SLOT_LEN].try_into().unwrap();
    let filled = keyslot::read(&slot).unwrap();
    assert_eq!(filled.key, key);
    assert!(filled.locked());
    assert!(
        !program.windows(32).any(|window| window == key.as_bytes()),
        "the key is not written as it is"
    );
    assert!(
        matches!(keyslot::patch(&mut program, &key, 0), Err(Error::Slot(_))),
        "filled once"
    );

    let mut twice = keyslot::EMPTY.to_vec();
    twice.extend_from_slice(&keyslot::EMPTY);
    assert!(keyslot::locate(&twice).is_err());
    assert!(keyslot::locate(&bytes(1000, true)).is_err());
}

#[test]
fn keys_round_trip_as_hex_and_hide_in_debug() {
    let key = Key::generate().unwrap();
    assert_eq!(Key::from_hex(&key.to_hex()).unwrap(), key);
    assert!(!format!("{key:?}").contains(&key.to_hex()));
    assert!(Key::from_hex("zz").is_err());
}
