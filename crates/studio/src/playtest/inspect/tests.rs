use super::*;

#[test]
fn records_file_clocks_snapshots_and_refusals_by_process() {
    let records = LiveRecords::default();
    records.ingest(
        "Client",
        json!({ "kind": "clock", "frame": 12, "paused": true }),
    );
    records.ingest(
        "Client",
        json!({ "kind": "snapshot", "path": "/nowhere/a", "frame": 12 }),
    );
    records.ingest(
        "Client",
        json!({ "kind": "refused", "property": "Name", "reason": "locked" }),
    );
    let clocks = records.clocks();
    assert_eq!(clocks["Client"]["frame"], 12);
    let generation = records.generation("Client").expect("a process");
    assert_eq!(clocks["Client"]["generation"], generation);
    assert_eq!(
        records.newest("Client"),
        Some((PathBuf::from("/nowhere/a"), (generation, 1)))
    );
    assert_eq!(records.take_refused(), vec!["Name: locked".to_owned()]);
    assert!(records.take_refused().is_empty());
    records.clear();
    assert!(records.clocks().is_empty());
}

#[test]
fn embed_records_track_cursor_and_text_focus_separately() {
    let records = LiveRecords::default();
    assert!(!records.cursor_locked("Client") && !records.text_input("Client"));
    records.ingest_embed("Client", &json!({ "cursor": "locked", "text": true }));
    assert!(records.cursor_locked("Client") && records.text_input("Client"));
    records.ingest_embed("Client", &json!({ "text": false }));
    assert!(records.cursor_locked("Client") && !records.text_input("Client"));
    records.ingest_embed("Client", &json!({ "cursor": "free" }));
    assert!(!records.cursor_locked("Client"));
    records.ingest_embed("Client", &json!({ "text": true }));
    records.forget("Client");
    assert!(!records.text_input("Client"));
}

#[test]
fn mirror_follows_newest_snapshot_and_keeps_last_good_one() {
    let dir = LiveDir::create("mirror-test").unwrap();
    let mut world = asterune_game_core::world::World::new();
    let folder = world
        .create_instance(asterune_game_core::instance::ClassId::Folder)
        .unwrap();
    world
        .instances_mut()
        .set_name(folder, "Mirrored".into())
        .unwrap();
    let root = world.world_root_id();
    assert!(world.set_instance_parent(folder, Some(root)));
    let path = dir.path().join("live.astlive");
    LiveSnapshot::of(&world, 7)
        .unwrap()
        .write_to(&path)
        .unwrap();

    let records = LiveRecords::default();
    let mut mirrors = LiveMirrors::default();
    assert!(
        mirrors.mirror(&records, "Client").is_none(),
        "nothing written yet"
    );
    records.ingest(
        "Client",
        json!({ "kind": "snapshot", "path": path, "frame": 7 }),
    );
    assert!(
        mirrors.mirror(&records, "Client").is_none(),
        "loaded off the main thread: asking never waits"
    );
    mirrors.settle();
    let mirror = mirrors.mirror(&records, "Client").expect("a mirror");
    assert_eq!(mirror.frame, 7);
    assert_eq!(mirror.revision, 1);
    assert_eq!(
        mirror.document.arena().get(folder).unwrap().name,
        "Mirrored"
    );

    let broken = dir.path().join("broken.astlive");
    std::fs::write(&broken, b"garbage").unwrap();
    records.ingest(
        "Client",
        json!({ "kind": "snapshot", "path": broken, "frame": 9 }),
    );
    assert_eq!(mirrors.mirror(&records, "Client").unwrap().frame, 7);
    mirrors.settle();
    assert_eq!(mirrors.mirror(&records, "Client").unwrap().frame, 7);

    records.ingest(
        "Client",
        json!({ "kind": "snapshot", "path": path, "frame": 3 }),
    );
    let before = (records.generation("Client"), 1);
    assert!(mirrors.wait(
        &records,
        "Client",
        before,
        std::time::Duration::from_secs(10)
    ));
    let mirror = mirrors.mirror(&records, "Client").unwrap();
    assert_eq!((mirror.frame, mirror.revision), (7, 3));

    records.forget("Client");
    assert!(
        mirrors.mirror(&records, "Client").is_none(),
        "the old process's world is not shown"
    );
    records.ingest(
        "Client",
        json!({ "kind": "snapshot", "path": path, "frame": 7 }),
    );
    assert_ne!(records.generation("Client"), before.0);
    assert!(mirrors.wait(
        &records,
        "Client",
        before,
        std::time::Duration::from_secs(10)
    ));
    let mirror = mirrors.mirror(&records, "Client").unwrap();
    assert_eq!(Some(mirror.generation), records.generation("Client"));
    assert_eq!(mirror.revision, 1);
    let kept = dir.path().to_path_buf();
    drop(dir);
    assert!(!kept.exists(), "the directory goes with the run");
}

#[test]
fn main_process_is_first_client() {
    assert_eq!(
        default_label(&["Server", "Client 1", "Client 2"]).as_deref(),
        Some("Client 1")
    );
    assert_eq!(default_label(&["Server"]).as_deref(), Some("Server"));
    assert_eq!(default_label(&[]), None);
}
