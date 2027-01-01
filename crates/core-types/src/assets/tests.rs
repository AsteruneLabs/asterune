use super::*;

fn scratch(name: &str) -> PathBuf {
    asterune_testkit::scratch(&format!("assets-{name}"))
}

#[test]
fn asset_path_parses_components() {
    let path = AssetPath::parse("asset://images/ui/icons/Close.png").unwrap();
    assert_eq!(path.kind(), AssetKind::Image);
    assert_eq!(path.folders(), ["images", "ui", "icons"]);
    assert_eq!(path.name(), "Close.png");
    assert_eq!(path.stem(), "Close");
    assert_eq!(path.folder(), "images/ui/icons");
    assert_eq!(path.content_id(), "asset://images/ui/icons/Close.png");
    assert_eq!(AssetPath::parse("images/ui/icons/Close.png").unwrap(), path);
    let material = AssetPath::parse("asset://materials/walls/MossyBrick/").unwrap();
    assert_eq!(material.kind(), AssetKind::Material);
    assert_eq!(material.content_id(), "asset://materials/walls/MossyBrick");
}

#[test]
fn asset_kind_is_independent_of_folder() {
    let sound = AssetPath::parse("asset://Level 1/Forest/wind.ogg").unwrap();
    assert_eq!(sound.kind(), AssetKind::Audio);
    assert_eq!(sound.folder(), "Level 1/Forest");
    let image = AssetPath::parse("asset://audio/cover.png").unwrap();
    assert_eq!(
        image.kind(),
        AssetKind::Image,
        "the extension says what it is"
    );
    let root = AssetPath::parse("asset://logo.webp").unwrap();
    assert_eq!(root.folder(), "");
    assert_eq!(root.relative(), "logo.webp");
    let material = AssetPath::parse("asset://Level 1/Bark.old").unwrap();
    assert_eq!(material.kind(), AssetKind::Material);
    assert!(AssetPath::new(AssetKind::Material, &["x"], "Stone.png").is_err());
    assert!(
        AssetPath::parse("asset://images/logo.png.meta.json").is_err(),
        "a sidecar is not an asset"
    );
}

#[test]
fn asset_path_rejects_traversal() {
    for hostile in [
        "asset://images/../../.ssh/id_ed25519",
        "asset://images/ui/../../../etc/passwd.png",
        "asset:///etc/passwd.png",
        "asset://images//logo.png",
        "asset://images\\..\\secret.png",
        "asset://images/./logo.png",
        "asset://images/.hidden.png",
        "asset://audio/C:/Windows/win.ini.ogg",
        "asset://images/nul.png",
        "asset://images/COM1.png",
        "asset://images/folder./logo.png",
        "asset://images/ folder/logo.png",
        "asset://images/bad\u{0}name.png",
        "asset://",
    ] {
        assert!(
            AssetPath::parse(hostile).is_err(),
            "{hostile} should be refused"
        );
    }
}

#[test]
fn asset_path_requires_kind_extension() {
    assert!(AssetPath::new(AssetKind::Image, &["images"], "run.exe").is_err());
    assert!(AssetPath::new(AssetKind::Image, &["images"], "logo.svg").is_err());
    assert!(AssetPath::new(AssetKind::Audio, &["audio"], "logo.png").is_err());
    assert!(AssetPath::new(AssetKind::Image, &["images"], "logo").is_err());
    assert!(
        AssetPath::parse("asset://images/Logo.PNG").is_ok(),
        "case is not a format"
    );
    assert!(AssetPath::parse("asset://audio/theme.ogg").is_ok());
}

#[test]
fn asset_path_accepts_unicode() {
    assert!(AssetPath::parse("asset://images/Übung/Straße (2).png").is_ok());
    assert!(AssetPath::parse("asset://audio/効果音/爆発.ogg").is_ok());
}

#[test]
fn asset_path_limits_folder_depth() {
    let deep = format!("asset://{}logo.png", "a/".repeat(MAX_FOLDER_DEPTH + 1));
    assert!(AssetPath::parse(&deep).is_err());
    let fine = format!("asset://{}logo.png", "a/".repeat(MAX_FOLDER_DEPTH));
    assert!(AssetPath::parse(&fine).is_ok());
}

#[test]
fn parse_entry_allows_max_depth_plus_name() {
    let deepest = format!("{}logo.png", "a/".repeat(MAX_FOLDER_DEPTH));
    assert!(parse_folder(&deepest).is_err(), "not a folder path");
    let segments = parse_entry(&deepest).unwrap();
    assert_eq!(segments.len(), MAX_FOLDER_DEPTH + 1);
    assert_eq!(segments.last().unwrap(), "logo.png");
    let further = format!("{}logo.png", "a/".repeat(MAX_FOLDER_DEPTH + 1));
    assert!(parse_entry(&further).is_err());
    assert_eq!(
        parse_entry("asset://images/ui/logo.png").unwrap(),
        vec!["images".to_owned(), "ui".to_owned(), "logo.png".to_owned()]
    );
    assert_eq!(parse_folder("").unwrap(), Vec::<String>::new());
}

#[test]
fn asset_path_match_is_case_insensitive() {
    assert!(names_entry(
        "asset://images/ui/logo.png",
        "asset://images/UI/Logo.png"
    ));
    assert!(names_entry(
        "asset://images/UI/icons/close.png",
        "asset://images/ui"
    ));
    assert!(!names_entry(
        "asset://images/ui-old/logo.png",
        "asset://images/ui"
    ));
    assert!(!names_entry(
        "asset://images/ui",
        "asset://images/ui/logo.png"
    ));
}

#[test]
fn sanitize_name_strips_invalid_characters() {
    assert_eq!(sanitize_name("Logo (Final)!"), "Logo (Final)");
    assert_eq!(sanitize_name("my/evil\\..name"), "my-evil-name");
    assert_eq!(sanitize_name(".hidden"), "hidden");
    assert_eq!(sanitize_name("???"), "asset");
    assert_eq!(sanitize_name("nul"), "asset");
    assert!(validate_name(&sanitize_name(&"x".repeat(500))).is_ok());
}

#[test]
fn resolve_rejects_links() {
    let root = scratch("resolve");
    std::fs::create_dir_all(root.join("images/ui")).unwrap();
    std::fs::write(root.join("images/ui/logo.png"), b"png").unwrap();
    let path = AssetPath::parse("asset://images/ui/logo.png").unwrap();
    assert_eq!(
        resolve(&root, &path).unwrap(),
        root.join("images/ui/logo.png")
    );

    let missing = AssetPath::parse("asset://images/ui/gone.png").unwrap();
    assert!(matches!(
        resolve(&root, &missing),
        Err(AssetError::Missing(_))
    ));

    #[cfg(unix)]
    {
        let outside = scratch("resolve-outside");
        std::fs::write(outside.join("secret.png"), b"secret").unwrap();
        std::os::unix::fs::symlink(&outside, root.join("images/linked")).unwrap();
        let linked = AssetPath::parse("asset://images/linked/secret.png").unwrap();
        assert!(matches!(
            resolve(&root, &linked),
            Err(AssetError::Refused(_))
        ));
        std::os::unix::fs::symlink(outside.join("secret.png"), root.join("images/file.png"))
            .unwrap();
        let file = AssetPath::parse("asset://images/file.png").unwrap();
        assert!(matches!(resolve(&root, &file), Err(AssetError::Refused(_))));
        std::fs::remove_dir_all(outside).unwrap();
    }
    std::fs::remove_dir_all(root).unwrap();
}

#[test]
fn read_limited_enforces_limit() {
    let root = scratch("limit");
    let file = root.join("big.bin");
    std::fs::write(&file, vec![0u8; 100]).unwrap();
    assert!(matches!(
        read_limited(&file, 99),
        Err(AssetError::TooLarge { .. })
    ));
    assert_eq!(read_limited(&file, 100).unwrap().len(), 100);
    std::fs::remove_dir_all(root).unwrap();
}

#[test]
fn scan_reports_assets_and_skipped() {
    let root = scratch("scan");
    std::fs::create_dir_all(root.join("images/ui")).unwrap();
    std::fs::create_dir_all(root.join("images/empty")).unwrap();
    std::fs::create_dir_all(root.join("audio")).unwrap();
    std::fs::create_dir_all(root.join("materials/walls/MossyBrick")).unwrap();
    std::fs::write(root.join("images/ui/logo.png"), b"png").unwrap();
    std::fs::write(root.join("images/notes.txt"), b"text").unwrap();
    std::fs::write(root.join("images/.DS_Store"), b"junk").unwrap();
    std::fs::write(root.join("audio/theme.ogg"), b"ogg").unwrap();
    std::fs::write(root.join("materials/walls/MossyBrick/material.json"), b"{}").unwrap();
    std::fs::write(root.join("materials/walls/MossyBrick/color.png"), b"png").unwrap();

    let library = scan(&root);
    let found: Vec<String> = library
        .assets
        .iter()
        .map(|found| found.path.relative())
        .collect();
    assert_eq!(
        found,
        vec![
            "audio/theme.ogg",
            "images/ui/logo.png",
            "materials/walls/MossyBrick"
        ]
    );
    assert_eq!(
        library.folders,
        vec![
            "audio",
            "images",
            "images/empty",
            "images/ui",
            "materials",
            "materials/walls"
        ]
    );
    assert_eq!(
        library.skipped.len(),
        1,
        "the text file, and not the hidden one"
    );
    assert_eq!(library.skipped[0].path, "images/notes.txt");
    std::fs::remove_dir_all(root).unwrap();
}

#[cfg(unix)]
#[test]
fn scan_and_resolve_reject_special_entries_with_asset_extensions() {
    let root = scratch("special-entry");
    let file = root.join("socket.png");
    let _socket = asterune_testkit::socket_fixture(&file).unwrap();
    let library = scan(&root);
    assert!(library.assets.is_empty());
    assert!(library.completeness.is_authoritative());
    assert_eq!(library.skipped.len(), 1);
    assert_eq!(library.skipped[0].path, "socket.png");
    assert_eq!(library.skipped[0].reason, "is not a regular file");
    let path = AssetPath::parse("asset://socket.png").unwrap();
    assert!(matches!(resolve(&root, &path), Err(AssetError::Refused(_))));
    std::fs::remove_dir_all(root).unwrap();
}

#[test]
fn index_round_trips_and_tracks_rename() {
    let root = scratch("index");
    let mut index = AssetIndex::default();
    index.assets.insert(
        "materials/walls/MossyBrick".into(),
        IndexEntry {
            source: "Mossy.zip".into(),
            remote: None,
        },
    );
    index.write(&root).unwrap();
    assert!(
        root.join("materials/walls/MossyBrick.meta.json").is_file(),
        "beside the asset"
    );
    let mut read = AssetIndex::read(&root).unwrap();
    assert_eq!(read, index);

    read.rename("materials/walls", "materials/outside");
    assert_eq!(
        read.assets["materials/outside/MossyBrick"].source,
        "Mossy.zip"
    );
    read.write(&root).unwrap();
    assert!(!root.join("materials/walls/MossyBrick.meta.json").exists());
    assert!(
        root.join("materials/outside/MossyBrick.meta.json")
            .is_file()
    );
    read.remove("materials/outside");
    assert!(read.assets.is_empty());
    read.write(&root).unwrap();
    assert!(AssetIndex::read(&root).unwrap().assets.is_empty());
    std::fs::remove_dir_all(root).unwrap();
}

#[test]
fn empty_metadata_skips_sidecar() {
    let root = scratch("index-empty");
    let mut change = AssetIndex::begin(&root).unwrap();
    change
        .index_mut()
        .adopt("images/a.png".into(), IndexEntry::default());
    change.commit().unwrap();
    assert!(!root.join("images/a.png.meta.json").exists());
    std::fs::remove_dir_all(root).unwrap();
}

#[cfg(unix)]
#[test]
fn linked_material_json_is_folder() {
    let root = scratch("material-link");
    std::fs::create_dir_all(root.join("materials/walls/Real")).unwrap();
    std::fs::create_dir_all(root.join("materials/pretend/Inner")).unwrap();
    for material in ["materials/walls/Real", "materials/pretend/Inner"] {
        std::fs::write(
            root.join(material).join(MATERIAL_FILE),
            br#"{"format":1,"base":"Brick","maps":{"color":"color.png"}}"#,
        )
        .unwrap();
    }
    std::os::unix::fs::symlink(
        root.join("materials/walls/Real").join(MATERIAL_FILE),
        root.join("materials/pretend").join(MATERIAL_FILE),
    )
    .unwrap();

    let library = scan(&root);
    let found: Vec<String> = library
        .assets
        .iter()
        .map(|found| found.path.relative())
        .collect();
    assert_eq!(
        found,
        vec!["materials/pretend/Inner", "materials/walls/Real"],
        "the linked one is walked into, not counted"
    );
    assert!(
        library
            .skipped
            .iter()
            .any(|skipped| skipped.path == "materials/pretend/material.json"),
        "and the link itself is said to have been skipped: {:?}",
        library.skipped
    );
    std::fs::remove_dir_all(root).unwrap();
}

#[test]
fn scan_reports_incomplete() {
    let root = scratch("partial");
    std::fs::create_dir_all(root.join("images/ui")).unwrap();
    for index in 0..8 {
        std::fs::write(root.join(format!("images/ui/a{index}.png")), b"png").unwrap();
    }
    let whole = scan(&root);
    assert!(whole.completeness.is_authoritative());
    assert!(!whole.truncated());
    assert_eq!(whole.assets.len(), 8);

    let stopped = scan_bounded(&root, 4, MAX_WALK_ENTRIES);
    assert!(!stopped.completeness.is_authoritative());
    assert!(stopped.truncated());
    assert!(stopped.assets.len() < 8);
    assert!(
        stopped.completeness.reasons()[0].contains("assets and folders"),
        "{:?}",
        stopped.completeness
    );

    for index in 0..64 {
        std::fs::write(root.join(format!("images/ui/.swap{index}")), b"junk").unwrap();
    }
    let with_junk = scan_bounded(&root, 16, MAX_WALK_ENTRIES);
    assert!(
        with_junk.completeness.is_authoritative(),
        "{:?}",
        with_junk.completeness
    );
    assert_eq!(with_junk.assets.len(), 8);
    let walked = scan_bounded(&root, MAX_SCAN_ENTRIES, 8);
    assert!(!walked.completeness.is_authoritative());
    std::fs::remove_dir_all(root).unwrap();
}

#[test]
fn scan_reports_case_collisions() {
    let root = scratch("case");
    std::fs::create_dir_all(root.join("images")).unwrap();
    std::fs::write(root.join("images/Logo.png"), b"png").unwrap();
    std::fs::write(root.join("images/logo.png"), b"png").unwrap();
    let library = scan(&root);
    if std::fs::read_dir(root.join("images")).unwrap().count() == 1 {
        assert_eq!(library.assets.len(), 1);
        assert!(library.conflicts.is_empty(), "{:?}", library.conflicts);
    } else {
        assert_eq!(library.assets.len(), 2, "both are real files here");
        assert_eq!(library.conflicts.len(), 1, "{:?}", library.conflicts);
        assert!(library.conflicts[0].reason.contains("Windows"));
    }
    std::fs::remove_dir_all(root).unwrap();
}

#[test]
fn count_materials_stops_at_limit() {
    let root = scratch("count");
    for index in 0..5 {
        let directory = root.join(format!("materials/walls/M{index}"));
        std::fs::create_dir_all(&directory).unwrap();
        std::fs::write(directory.join(MATERIAL_FILE), b"{}").unwrap();
    }
    std::fs::create_dir_all(root.join("materials/empty")).unwrap();
    assert_eq!(count_materials(&root, MAX_MATERIALS + 1), 5);
    assert_eq!(count_materials(&root, 3), 3);
    std::fs::remove_dir_all(root).unwrap();
}

#[test]
fn index_update_atomic() {
    let root = scratch("index-write");
    std::fs::create_dir_all(root.join("images")).unwrap();
    let mut change = AssetIndex::begin(&root).unwrap();
    change.index_mut().assets.insert(
        "images/a.png".into(),
        IndexEntry {
            source: "a.psd".into(),
            ..Default::default()
        },
    );
    change.commit().unwrap();
    assert!(
        AssetIndex::read(&root)
            .unwrap()
            .assets
            .contains_key("images/a.png")
    );

    let mut abandoned = AssetIndex::begin(&root).unwrap();
    abandoned.index_mut().assets.clear();
    drop(abandoned);
    assert_eq!(AssetIndex::read(&root).unwrap().assets.len(), 1);

    assert!(
        std::fs::read_dir(root.join("images"))
            .unwrap()
            .all(|entry| entry
                .unwrap()
                .path()
                .extension()
                .is_none_or(|ext| ext != "tmp")),
        "committed and abandoned index updates leave no temporary files"
    );
    std::fs::remove_dir_all(root).unwrap();
}

#[test]
fn unreadable_sidecar_is_preserved() {
    let root = scratch("index-hostile");
    std::fs::create_dir_all(root.join("images")).unwrap();
    std::fs::write(root.join("images/a.png.meta.json"), r#"{"id":"no"}"#).unwrap();
    std::fs::write(root.join("images/c.png.meta.json"), "{ not json").unwrap();
    let (index, problems) = AssetIndex::read_reporting(&root).unwrap();
    assert!(index.assets.is_empty(), "nothing is trusted");
    assert_eq!(index.quarantined.len(), 2, "and nothing is lost");
    assert_eq!(problems.len(), 2);
    assert!(index.holds("images/a.png"));

    let mut change = AssetIndex::begin(&root).unwrap();
    change.index_mut().adopt(
        "images/b.png".into(),
        IndexEntry {
            source: "b.psd".into(),
            ..Default::default()
        },
    );
    change.commit().unwrap();
    assert_eq!(
        std::fs::read_to_string(root.join("images/a.png.meta.json")).unwrap(),
        r#"{"id":"no"}"#
    );
    assert_eq!(
        std::fs::read_to_string(root.join("images/c.png.meta.json")).unwrap(),
        "{ not json"
    );

    let mut change = AssetIndex::begin(&root).unwrap();
    change.index_mut().remove("images/a.png");
    change.commit().unwrap();
    let (index, _) = AssetIndex::read_reporting(&root).unwrap();
    assert!(!index.holds("images/a.png"), "a delete takes its sidecar");
    assert!(index.quarantined.contains_key("images/c.png"));

    let mut change = AssetIndex::begin(&root).unwrap();
    change.index_mut().remove("images/c.png");
    change.index_mut().adopt(
        "images/c.png".into(),
        IndexEntry {
            source: "c.psd".into(),
            ..Default::default()
        },
    );
    change.commit().unwrap();
    let (index, problems) = AssetIndex::read_reporting(&root).unwrap();
    assert!(problems.is_empty(), "{problems:?}");
    assert_eq!(index.assets["images/c.png"].source, "c.psd");
    std::fs::remove_dir_all(root).unwrap();
}

#[test]
fn material_validate_rejects_invalid_fields() {
    let good = MaterialAsset {
        format: 1,
        base: "Brick".into(),
        maps: MaterialMaps {
            color: "color.png".into(),
            normal: Some("normal.png".into()),
            ..Default::default()
        },
        tuning: MaterialTuning::default(),
        unknown: Vec::new(),
    };
    assert!(good.validate().is_ok());
    let mut escape = good.clone();
    escape.maps.color = "../../secret.png".into();
    assert!(escape.validate().is_err());
    let mut not_image = good.clone();
    not_image.maps.normal = Some("normal.exe".into());
    assert!(not_image.validate().is_err());
    let mut air = good.clone();
    air.base = "Air".into();
    assert!(air.validate().is_err());
    let mut unknown = good;
    unknown.base = "Unobtainium".into();
    assert!(unknown.validate().is_err());
}

#[test]
fn material_load_ignores_unknown_keys() {
    let root = scratch("material-unknown");
    let file = root.join("material.json");
    let text = r#"{
        "format": 1,
        "base": "Rock",
        "author": "me",
        "maps": { "color": "color.png", "roughnes": "rough.png" },
        "tuning": { "tiling": 0.5, "normalStrenght": 2.0 }
    }"#;
    std::fs::write(&file, text).unwrap();
    let asset = MaterialAsset::read(&root).unwrap();
    assert_eq!(
        (
            asset.base.as_str(),
            asset.tuning.tiling,
            &asset.maps.roughness
        ),
        ("Rock", 0.5, &None)
    );
    let said: Vec<String> = asset.unknown.iter().map(ToString::to_string).collect();
    assert_eq!(said.len(), 3, "{said:?}");
    for (key, instead) in [
        ("\"author\"", "base"),
        ("\"maps.roughnes\"", "roughness"),
        ("\"tuning.normalStrenght\"", "normalStrength"),
    ] {
        assert!(
            said.iter()
                .any(|line| line.starts_with(key) && line.contains(instead)),
            "{said:?}"
        );
    }

    asset.write(&root).unwrap();
    let written: serde_json::Value =
        serde_json::from_slice(&std::fs::read(&file).unwrap()).unwrap();
    assert_eq!(written["maps"]["roughnes"], "rough.png");
    assert_eq!(written["tuning"]["normalStrenght"], 2.0);

    let broken = text.replace("\"Rock\"", "3");
    std::fs::write(&file, broken).unwrap();
    assert!(MaterialAsset::read(&root).is_err());
    std::fs::remove_dir_all(root).unwrap();
}

#[test]
fn material_keys_are_all_known() {
    let full = MaterialAsset {
        format: 1,
        base: "Rock".into(),
        maps: MaterialMaps {
            color: "a.png".into(),
            normal: Some("a.png".into()),
            roughness: Some("a.png".into()),
            metalness: Some("a.png".into()),
            occlusion: Some("a.png".into()),
            height: Some("a.png".into()),
        },
        tuning: MaterialTuning::default(),
        unknown: Vec::new(),
    };
    let mut file = serde_json::to_value(&full).unwrap();
    let keys: usize = MATERIAL_KEYS.iter().map(|(_, keys)| keys.len()).sum();
    let has = |section: &str| file[section].as_object().unwrap().len();
    assert_eq!(
        keys,
        file.as_object().unwrap().len() + has("maps") + has("tuning")
    );
    assert_eq!(take_unknown(&mut file), []);
}

#[test]
fn material_tuning_clamped() {
    let tuning = MaterialTuning {
        tiling: f32::NAN,
        normal_strength: 1e9,
        roughness: -3.0,
        metallic: f32::INFINITY,
        color_influence: 0.5,
        brightness: 2.0,
    }
    .clamped();
    assert_eq!(tuning.tiling, MaterialTuning::default().tiling);
    assert_eq!(tuning.normal_strength, 4.0);
    assert_eq!(tuning.roughness, 0.0);
    assert_eq!(tuning.metallic, MaterialTuning::default().metallic);
    assert_eq!(tuning.color_influence, 0.5);
}
