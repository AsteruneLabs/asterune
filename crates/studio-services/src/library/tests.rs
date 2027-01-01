use super::*;

fn write(
    root: &Path,
    prepared: &Prepared,
    folder: &[String],
    name: Option<&str>,
    conflict: Conflict,
) -> Result<Imported> {
    let mut home = vec![prepared.kind.directory().to_owned()];
    home.extend(folder.iter().cloned());
    super::write(root, prepared, &home, name, conflict)
}

fn import_material(root: &Path, request: &MaterialRequest, conflict: Conflict) -> Result<Imported> {
    let mut request = request.clone();
    request
        .folder
        .insert(0, AssetKind::Material.directory().to_owned());
    super::import_material(root, &request, conflict)
}

fn scratch(name: &str) -> PathBuf {
    asterune_testkit::scratch(&format!("library-{name}"))
}

fn png(width: u32, height: u32, alpha: u8) -> Vec<u8> {
    let image = image::RgbaImage::from_fn(width, height, |x, y| {
        image::Rgba([(x % 256) as u8, (y % 256) as u8, 90, alpha])
    });
    let mut bytes = Vec::new();
    image
        .write_to(
            &mut std::io::Cursor::new(&mut bytes),
            image::ImageFormat::Png,
        )
        .unwrap();
    bytes
}

#[test]
fn light_profile_and_grade_import_preserves_valid_files() {
    let dir = scratch("lighting-import");
    let ies = dir.join("Down.IES");
    let ies_bytes = include_bytes!("../../../../engine/assets/textures/lighting/ies/downlight.ies");
    std::fs::write(&ies, ies_bytes).unwrap();
    let prepared = prepare(&ies).unwrap();
    assert_eq!(prepared.kind, AssetKind::LightProfile);
    assert_eq!(prepared.bytes, ies_bytes.to_vec());
    let cube = dir.join("Flat.cube");
    std::fs::write(
        &cube,
        "LUT_3D_SIZE 2\n0 0 0\n1 0 0\n0 1 0\n1 1 0\n0 0 1\n1 0 1\n0 1 1\n1 1 1\n",
    )
    .unwrap();
    let prepared = prepare(&cube).unwrap();
    assert_eq!(prepared.kind, AssetKind::ColorGrade);
    let root = dir.join("assets");
    let done = write(&root, &prepared, &[], None, Conflict::KeepBoth).unwrap();
    assert_eq!(done.path.content_id(), "asset://Lighting/Flat.cube");
    let listing = list(&root);
    let listed = listing
        .assets
        .iter()
        .find(|asset| asset.kind == AssetKind::ColorGrade)
        .unwrap();
    assert_eq!(listed.width, Some(2));
    assert!(listed.problem.is_none());

    let broken = dir.join("Broken.cube");
    std::fs::write(&broken, "LUT_3D_SIZE 3\n0 0 0\n").unwrap();
    assert!(
        prepare(&broken).is_err(),
        "a table the effect cannot read is refused"
    );
    let fake = dir.join("Fake.ies");
    std::fs::write(&fake, "no tilt line at all").unwrap();
    assert!(prepare(&fake).is_err());
}

fn wav(seconds: f32) -> Vec<u8> {
    let rate = 8000u32;
    let samples = (rate as f32 * seconds) as u32;
    let mut bytes = Vec::new();
    bytes.extend_from_slice(b"RIFF");
    bytes.extend_from_slice(&(36 + samples * 2).to_le_bytes());
    bytes.extend_from_slice(b"WAVEfmt ");
    bytes.extend_from_slice(&16u32.to_le_bytes());
    bytes.extend_from_slice(&1u16.to_le_bytes());
    bytes.extend_from_slice(&1u16.to_le_bytes());
    bytes.extend_from_slice(&rate.to_le_bytes());
    bytes.extend_from_slice(&(rate * 2).to_le_bytes());
    bytes.extend_from_slice(&2u16.to_le_bytes());
    bytes.extend_from_slice(&16u16.to_le_bytes());
    bytes.extend_from_slice(b"data");
    bytes.extend_from_slice(&(samples * 2).to_le_bytes());
    for index in 0..samples {
        let value = ((index as f32 * 0.1).sin() * 8000.0) as i16;
        bytes.extend_from_slice(&value.to_le_bytes());
    }
    bytes
}

#[test]
fn image_import_reencodes() {
    let dir = scratch("reencode");
    let source = dir.join("Logo Final!.png");
    let mut bytes = png(8, 8, 128);
    bytes.extend_from_slice(b"<script>alert(1)</script>");
    std::fs::write(&source, &bytes).unwrap();
    let prepared = prepare(&source).unwrap();
    assert_eq!(prepared.kind, AssetKind::Image);
    assert_eq!(prepared.extension, "png");
    assert_eq!(prepared.suggested_name, "Logo Final");
    assert!(
        !prepared
            .bytes
            .windows(8)
            .any(|window| window == b"<script>")
    );

    let root = dir.join("assets");
    let imported = write(&root, &prepared, &["ui".into()], None, Conflict::KeepBoth).unwrap();
    assert_eq!(
        imported.path.content_id(),
        "asset://Images/ui/Logo Final.png"
    );
    let again = write(&root, &prepared, &["ui".into()], None, Conflict::KeepBoth).unwrap();
    assert_eq!(again.path.name(), "Logo Final (2).png");
    assert_ne!(again.id, imported.id);
    let replaced = write(&root, &prepared, &["ui".into()], None, Conflict::Replace).unwrap();
    assert!(replaced.replaced);
    assert_eq!(
        replaced.id, imported.id,
        "replacing keeps the id sync follows"
    );
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn large_image_scaled_to_limit() {
    let dir = scratch("scale");
    let source = dir.join("big.png");
    std::fs::write(&source, png(MAX_IMAGE_EDGE * 2, 16, 255)).unwrap();
    let prepared = prepare(&source).unwrap();
    assert_eq!(prepared.size, Some((MAX_IMAGE_EDGE, 8)));
    assert_eq!(prepared.original_size, Some((MAX_IMAGE_EDGE * 2, 16)));
    assert!(!prepared.notes.is_empty());
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn mislabelled_file_rejected_or_renamed() {
    let dir = scratch("lies");
    let script = dir.join("totally-a-picture.png");
    std::fs::write(&script, b"#!/bin/sh\necho hi\n").unwrap();
    assert!(prepare(&script).is_err());
    let fake_sound = dir.join("song.mp3");
    std::fs::write(&fake_sound, png(4, 4, 255)).unwrap();
    assert!(
        prepare(&fake_sound).is_err(),
        "a PNG named .mp3 is not a sound"
    );
    let wav_named_ogg = dir.join("hit.ogg");
    std::fs::write(&wav_named_ogg, wav(0.25)).unwrap();
    let prepared = prepare(&wav_named_ogg).unwrap();
    assert_eq!(prepared.extension, "wav", "stored as what the bytes say");
    assert!(!prepared.notes.is_empty());
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn sound_import_verified() {
    let dir = scratch("sound");
    let source = dir.join("Hit.wav");
    let bytes = wav(0.5);
    std::fs::write(&source, &bytes).unwrap();
    let prepared = prepare(&source).unwrap();
    assert_eq!(prepared.kind, AssetKind::Audio);
    assert!((prepared.seconds.unwrap() - 0.5).abs() < 0.01);
    assert_eq!(prepared.bytes, bytes);
    let imported = write(
        &dir.join("assets"),
        &prepared,
        &[],
        None,
        Conflict::KeepBoth,
    )
    .unwrap();
    assert_eq!(imported.path.content_id(), "asset://Audio/Hit.wav");
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn video_import_checks_playback_and_preserves_bytes() {
    let dir = scratch("video");
    let fixtures = PathBuf::from(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../video/tests/fixtures"
    ));
    let source = dir.join("Intro Clip.webm");
    std::fs::copy(fixtures.join("av1-opus.webm"), &source).unwrap();
    let prepared = prepare(&source).unwrap();
    assert_eq!(prepared.kind, AssetKind::Video);
    assert_eq!(prepared.extension, "webm");
    assert_eq!(prepared.size, Some((64, 48)));
    assert!((prepared.seconds.unwrap() - 1.0).abs() < 0.1);
    assert_eq!(prepared.channels, Some(1));
    assert!(prepared.bytes.is_empty(), "a video is copied, not held");
    let imported = write(
        &dir.join("assets"),
        &prepared,
        &[],
        None,
        Conflict::KeepBoth,
    )
    .unwrap();
    assert_eq!(imported.path.content_id(), "asset://Videos/Intro Clip.webm");
    let copied = std::fs::read(imported.path.join(&dir.join("assets"))).unwrap();
    assert_eq!(copied, std::fs::read(&source).unwrap());
    assert_eq!(imported.bytes, copied.len() as u64);

    let vp9 = dir.join("Old.webm");
    std::fs::copy(fixtures.join("vp9.webm"), &vp9).unwrap();
    let error = format!("{:#}", prepare(&vp9).unwrap_err());
    assert!(error.contains("VP9"), "{error}");
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn texture_map_roles_from_names() {
    let files: Vec<PathBuf> = [
        "Bricks076_1K-PNG_Color.png",
        "Bricks076_1K-PNG_NormalGL.png",
        "Bricks076_1K-PNG_Roughness.png",
        "Bricks076_1K-PNG_AmbientOcclusion.png",
        "Bricks076_1K-PNG_Displacement.png",
        "metal_plate_metal_2k.jpg",
    ]
    .iter()
    .map(PathBuf::from)
    .collect();
    let maps = guess_material_maps(&files);
    assert_eq!(maps["color"], PathBuf::from("Bricks076_1K-PNG_Color.png"));
    assert_eq!(
        maps["normal"],
        PathBuf::from("Bricks076_1K-PNG_NormalGL.png")
    );
    assert_eq!(
        maps["roughness"],
        PathBuf::from("Bricks076_1K-PNG_Roughness.png")
    );
    assert_eq!(
        maps["occlusion"],
        PathBuf::from("Bricks076_1K-PNG_AmbientOcclusion.png")
    );
    assert_eq!(
        maps["height"],
        PathBuf::from("Bricks076_1K-PNG_Displacement.png")
    );
    assert_eq!(maps["metalness"], PathBuf::from("metal_plate_metal_2k.jpg"));
    assert_eq!(
        guess_material_maps(&[PathBuf::from("wall.png")])["color"],
        PathBuf::from("wall.png")
    );
}

#[test]
fn material_import_atomic() {
    let dir = scratch("material");
    std::fs::write(dir.join("color.png"), png(64, 64, 255)).unwrap();
    std::fs::write(dir.join("normal.png"), png(64, 64, 255)).unwrap();
    std::fs::write(dir.join("broken.png"), b"not a picture").unwrap();
    let root = dir.join("assets");
    assert!(prepare_map(&dir.join("broken.png")).is_err());
    let mut request = MaterialRequest {
        name: "Mossy Brick".into(),
        folder: vec!["walls".into()],
        base: "Brick".into(),
        maps: BTreeMap::from([(
            "color".to_owned(),
            prepare_map(&dir.join("color.png")).unwrap(),
        )]),
        tuning: MaterialTuning::default(),
    };
    let mut refused = request.clone();
    refused.base = "Nonsense".into();
    assert!(import_material(&root, &refused, Conflict::KeepBoth).is_err());
    assert!(
        assets::scan(&root).assets.is_empty(),
        "a refused material leaves nothing behind"
    );
    let leftovers: Vec<_> = std::fs::read_dir(root.join("Materials/walls"))
        .map(|entries| entries.filter_map(Result::ok).collect())
        .unwrap_or_default();
    assert!(leftovers.is_empty(), "{leftovers:?}");

    request.maps.insert(
        "normal".to_owned(),
        prepare_map(&dir.join("normal.png")).unwrap(),
    );
    let imported = import_material(&root, &request, Conflict::KeepBoth).unwrap();
    assert_eq!(
        imported.path.content_id(),
        "asset://Materials/walls/Mossy Brick"
    );
    let listing = list(&root);
    assert_eq!(listing.materials, 1);
    assert_eq!(listing.assets[0].base.as_deref(), Some("Brick"));
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn relocate_preserves_ids() {
    let dir = scratch("move");
    let root = dir.join("assets");
    let source = dir.join("a.png");
    std::fs::write(&source, png(4, 4, 255)).unwrap();
    let imported = write(
        &root,
        &prepare(&source).unwrap(),
        &["ui".into()],
        None,
        Conflict::KeepBoth,
    )
    .unwrap();
    let source = AssetIndex::read(&root).unwrap().assets[&imported.path.relative()]
        .source
        .clone();
    assert!(!source.is_empty(), "the import says where it came from");
    relocate(&root, "Images/ui", "Images/hud").unwrap();
    let index = AssetIndex::read(&root).unwrap();
    assert_eq!(
        index.assets["Images/hud/a.png"].source, source,
        "the sidecar went with the folder"
    );
    relocate(&root, "Images/hud/a.png", "Level 1/a.png").unwrap();
    let index = AssetIndex::read(&root).unwrap();
    assert_eq!(
        index.assets["Level 1/a.png"].source, source,
        "an image may go in any folder"
    );
    assert!(root.join("Level 1/a.png.meta.json").is_file());
    relocate(&root, "Level 1/a.png", "Images/hud/a.png").unwrap();
    assert!(relocate(&root, "Images/hud", "Images/hud/inner").is_err());
    assert!(relocate(&root, "Images/hud/a.png", "Images/hud/a.exe").is_err());
    assert!(relocate(&root, "Images/hud/a.png", "Images/hud/a.ogg").is_err());
    assert!(relocate(&root, "Images/../../x", "Images/y").is_err());
    relocate(&root, "Images", "Pictures").unwrap();
    assert!(
        AssetIndex::read(&root)
            .unwrap()
            .assets
            .contains_key("Pictures/hud/a.png")
    );
    delete(&root, "Pictures/hud").unwrap();
    assert!(AssetIndex::read(&root).unwrap().assets.is_empty());
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn folder_move_preserves_styles() {
    let dir = scratch("styles");
    let root = dir.join("assets");
    let mut seeded = seed_default_folders(&root).unwrap();
    seeded.sort();
    assert_eq!(seeded, ["Audio", "Fonts", "Images", "Materials", "Videos"]);
    assert!(
        seed_default_folders(&root).unwrap().is_empty(),
        "a library with folders is left alone"
    );
    create_folder(&root, "Images/ui").unwrap();
    set_folder_style(&root, "Images/ui", Some("layout"), Some("rose")).unwrap();
    let listing = list(&root);
    assert_eq!(
        listing.styles["Images"].icon.as_deref(),
        Some("folder/images")
    );
    assert_eq!(listing.styles["Images/ui"].color.as_deref(), Some("rose"));
    assert!(
        listing.skipped.is_empty(),
        "the style file is not an asset: {:?}",
        listing.skipped
    );
    relocate(&root, "Images/ui", "HUD").unwrap();
    assert_eq!(list(&root).styles["HUD"].icon.as_deref(), Some("layout"));
    set_folder_style(&root, "HUD", None, None).unwrap();
    assert!(!list(&root).styles.contains_key("HUD"));
    assert!(set_folder_style(&root, "HUD", Some("../x"), None).is_err());
    assert!(set_folder_style(&root, "", Some("folder"), None).is_err());
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn list_assigns_and_prunes_ids() {
    let dir = scratch("list");
    let root = dir.join("assets");
    std::fs::create_dir_all(root.join("images")).unwrap();
    std::fs::write(root.join("images/dropped.png"), png(2, 3, 255)).unwrap();
    let listing = list(&root);
    assert_eq!(listing.assets.len(), 1);
    assert_eq!(
        (listing.assets[0].width, listing.assets[0].height),
        (Some(2), Some(3))
    );
    let id = listing.assets[0].id.clone().expect("given an id");
    assert_eq!(
        list(&root).assets[0].id.as_deref(),
        Some(id.as_str()),
        "and keeps it"
    );
    std::fs::remove_file(root.join("images/dropped.png")).unwrap();
    list(&root);
    assert!(AssetIndex::read(&root).unwrap().assets.is_empty());
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn asset_rename_rewrites_references_in_one_step() {
    use asterune_game_core::instance::ClassId;
    let mut document = StudioDocument::blank();
    let world_root = document
        .arena()
        .iter()
        .find(|node| node.class == ClassId::World)
        .map(|node| node.id)
        .unwrap();
    let part = document
        .insert_object(
            asterune_game_core::instance::object::Recipe::Block,
            Some(world_root),
        )
        .unwrap();
    let decal = document
        .insert_instance(ClassId::Decal, Some(part))
        .unwrap();
    document
        .set_reflected_property(
            decal,
            "Texture",
            Variant::ContentId("asset://images/ui/logo.png".into()),
        )
        .unwrap();
    document
        .set_reflected_property(
            part,
            "Renderable.MaterialAsset",
            Variant::String("asset://materials/Mossy".into()),
        )
        .unwrap();
    assert_eq!(
        count_references(document.arena(), "images/ui").properties,
        1
    );
    assert_eq!(
        count_references(document.arena(), "materials/Mossy").properties,
        1
    );

    let changed = rewrite_references(&mut document, "images/ui", "images/hud").unwrap();
    assert_eq!(changed, 1);
    let texture = reflection::slots(document.arena(), decal)
        .into_iter()
        .find(|slot| slot.name == "Texture")
        .unwrap()
        .value;
    assert_eq!(
        texture,
        Variant::ContentId("asset://images/hud/logo.png".into())
    );
    assert_eq!(
        rewrite_references(&mut document, "images/hu", "images/x").unwrap(),
        0
    );
    document.undo().unwrap();
    assert_eq!(
        count_references(document.arena(), "images/ui").properties,
        1
    );

    let mut cache = SlotCache::default();
    let paths = ["images/ui".to_owned(), "images/hud".to_owned()];
    let tally = |document: &StudioDocument, cache: &mut SlotCache| {
        tally_references_with(document.arena(), &paths, cache)
            .iter()
            .map(|uses| uses.properties)
            .collect::<Vec<_>>()
    };
    assert_eq!(tally(&document, &mut cache), [1, 0]);
    rewrite_references(&mut document, "images/ui", "images/hud").unwrap();
    assert_eq!(tally(&document, &mut cache), [0, 1]);
    document.undo().unwrap();
    assert_eq!(tally(&document, &mut cache), [1, 0]);
    document.redo().unwrap();
    assert_eq!(tally(&document, &mut cache), [0, 1]);
}

#[test]
fn unreadable_sidecar_preserved() {
    let dir = scratch("bad-index");
    let root = dir.join("assets");
    std::fs::create_dir_all(root.join("images")).unwrap();
    std::fs::write(root.join("images/dropped.png"), png(2, 2, 255)).unwrap();
    let sidecar = root.join("images/dropped.png.meta.json");
    let broken = "{\n  \"source\": ".to_owned();
    std::fs::write(&sidecar, &broken).unwrap();
    let listing = list(&root);
    assert_eq!(listing.assets.len(), 1, "the files still list");
    assert!(
        listing
            .entry_problems
            .iter()
            .any(|(path, _)| path == "images/dropped.png"),
        "and the reason is said: {:?}",
        listing.entry_problems
    );
    assert_eq!(
        std::fs::read_to_string(&sidecar).unwrap(),
        broken,
        "the sidecar somebody has to repair is untouched"
    );
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn asset_and_sidecar_change_together() {
    let dir = scratch("together");
    let root = dir.join("assets");
    let source = dir.join("logo.png");
    std::fs::write(&source, png(4, 4, 255)).unwrap();
    let imported = write(
        &root,
        &prepare(&source).unwrap(),
        &[],
        None,
        Conflict::KeepBoth,
    )
    .unwrap();
    let sidecar = root.join("Images/logo.png.meta.json");
    assert!(sidecar.is_file(), "the import wrote where it came from");
    assert_eq!(imported.id, "Images/logo.png", "an asset is its path");
    delete(&root, "Images/logo.png").unwrap();
    assert!(!root.join("Images/logo.png").exists());
    assert!(!sidecar.exists(), "the sidecar goes with its asset");
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn keep_both_shortens_long_name() {
    let dir = scratch("long-name");
    let root = dir.join("assets");
    let stem: String = std::iter::repeat_n('a', MAX_NAME_CHARS).collect();
    let source = dir.join(format!("{stem}.png"));
    std::fs::write(&source, png(4, 4, 255)).unwrap();
    let prepared = prepare(&source).unwrap();
    let first = write(&root, &prepared, &[], Some(&stem), Conflict::KeepBoth).unwrap();
    let second = write(&root, &prepared, &[], Some(&stem), Conflict::KeepBoth).unwrap();
    assert_ne!(first.path, second.path);
    for imported in [&first, &second] {
        assert!(
            imported.path.name().chars().count() <= MAX_NAME_CHARS,
            "{} is {} characters",
            imported.path.name(),
            imported.path.name().chars().count()
        );
    }
    assert!(second.path.name().ends_with(" (2).png"), "{}", second.path);
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn listing_warns_on_unknown_material_keys() {
    let dir = scratch("unknown-keys");
    let root = dir.join("assets");
    let material = root.join("Materials/Moss");
    std::fs::create_dir_all(&material).unwrap();
    std::fs::write(material.join("color.png"), png(8, 8, 255)).unwrap();
    std::fs::write(
        material.join("material.json"),
        r#"{ "format": 1, "base": "Rock", "maps": { "color": "color.png", "rougness": "r.png" } }"#,
    )
    .unwrap();
    let listing = list(&root);
    let [listed] = &listing.assets[..] else {
        panic!("{} assets", listing.assets.len());
    };
    assert_eq!(listed.problem, None);
    assert_eq!(listed.maps, ["color"]);
    let warning = listed.warning.as_deref().unwrap_or_default();
    assert!(warning.contains("maps.rougness"), "{warning:?}");
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn material_retune_keeps_sidecar() {
    let dir = scratch("retune");
    let root = dir.join("assets");
    std::fs::write(dir.join("color.png"), png(8, 8, 255)).unwrap();
    let request = MaterialRequest {
        name: "Cobblestone".into(),
        folder: Vec::new(),
        base: "Brick".into(),
        maps: BTreeMap::from([(
            "color".to_owned(),
            prepare_map(&dir.join("color.png")).unwrap(),
        )]),
        tuning: MaterialTuning::default(),
    };
    let imported = import_material(&root, &request, Conflict::KeepBoth).unwrap();
    let before = AssetIndex::read(&root)
        .unwrap()
        .assets
        .get(&imported.path.relative())
        .cloned();

    let tuning = MaterialTuning {
        tiling: request.tuning.tiling * 2.0,
        ..request.tuning
    };
    tune_material(&root, &imported.path, Some("Cobblestone"), tuning).unwrap();
    let after = AssetIndex::read(&root)
        .unwrap()
        .assets
        .get(&imported.path.relative())
        .cloned();
    assert_eq!(
        after, before,
        "a retune is the same asset, from the same place"
    );
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn max_depth_asset_move_and_delete() {
    let dir = scratch("deep");
    let root = dir.join("assets");
    let folders: Vec<String> = ["a", "b", "c", "d", "e", "f", "g", "h"]
        .iter()
        .map(|name| (*name).to_owned())
        .collect();
    let source = dir.join("logo.png");
    std::fs::write(&source, png(4, 4, 255)).unwrap();
    let imported = write(
        &root,
        &prepare(&source).unwrap(),
        &folders,
        None,
        Conflict::KeepBoth,
    )
    .unwrap();
    assert_eq!(imported.path.relative(), "Images/a/b/c/d/e/f/g/h/logo.png");

    relocate(
        &root,
        "Images/a/b/c/d/e/f/g/h/logo.png",
        "Images/a/b/c/d/e/f/g/h/badge.png",
    )
    .unwrap();
    let index = AssetIndex::read(&root).unwrap();
    assert!(
        index
            .assets
            .contains_key("Images/a/b/c/d/e/f/g/h/badge.png"),
        "the sidecar goes with it"
    );
    let _ = &imported;
    delete(&root, "Images/a/b/c/d/e/f/g/h/badge.png").unwrap();
    assert!(AssetIndex::read(&root).unwrap().assets.is_empty());
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn move_exceeding_depth_rejected() {
    let dir = scratch("bury");
    let root = dir.join("assets");
    let source = dir.join("logo.png");
    std::fs::write(&source, png(4, 4, 255)).unwrap();
    let folders: Vec<String> = ["a", "b", "c", "d", "e", "f"]
        .iter()
        .map(|name| (*name).to_owned())
        .collect();
    write(
        &root,
        &prepare(&source).unwrap(),
        &folders,
        None,
        Conflict::KeepBoth,
    )
    .unwrap();
    let error = relocate(&root, "Images/a", "Images/x/y/z/a").unwrap_err();
    assert!(format!("{error:#}").contains("Cannot place"), "{error:#}");
    assert!(
        root.join("Images/a/b/c/d/e/f/logo.png").is_file(),
        "and nothing moved"
    );
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn relocate_accepts_scheme_paths() {
    let dir = scratch("scheme");
    let root = dir.join("assets");
    let source = dir.join("logo.png");
    std::fs::write(&source, png(4, 4, 255)).unwrap();
    let imported = write(
        &root,
        &prepare(&source).unwrap(),
        &[],
        None,
        Conflict::KeepBoth,
    )
    .unwrap();
    relocate(&root, "asset://Images/logo.png", "asset://Images/badge.png").unwrap();
    let index = AssetIndex::read(&root).unwrap();
    assert!(index.assets.contains_key("Images/badge.png"));
    assert!(!index.assets.contains_key("Images/logo.png"));
    let _ = &imported;
    delete(&root, "asset://Images/badge.png").unwrap();
    assert!(AssetIndex::read(&root).unwrap().assets.is_empty());
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn too_deep_folder_rejected() {
    let dir = scratch("deep-refusal");
    let root = dir.join("assets");
    let source = dir.join("logo.png");
    std::fs::write(&source, png(4, 4, 255)).unwrap();
    let prepared = prepare(&source).unwrap();
    let folders: Vec<String> = (0..=assets::MAX_FOLDER_DEPTH)
        .map(|index| format!("f{index}"))
        .collect();
    assert!(write(&root, &prepared, &folders, None, Conflict::KeepBoth).is_err());
    assert!(
        !root.join("images/f0").exists(),
        "not one of them was created"
    );
    assert!(
        write(
            &root,
            &prepared,
            &["ui".into(), "CON".into()],
            None,
            Conflict::KeepBoth
        )
        .is_err()
    );
    assert!(!root.join("images/ui/CON").exists());
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn folder_inside_material_rejected() {
    let dir = scratch("inside-material");
    let root = dir.join("assets");
    let directory = root.join("materials/walls/Brick");
    std::fs::create_dir_all(&directory).unwrap();
    std::fs::write(
        directory.join(assets::MATERIAL_FILE),
        br#"{"format":1,"base":"Brick","maps":{"color":"color.png"}}"#,
    )
    .unwrap();
    assert!(create_folder(&root, "materials/walls/Brick/inner").is_err());
    assert!(!directory.join("inner").exists());
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn material_limit_enforced() {
    let dir = scratch("materials-limit");
    let root = dir.join("assets");
    for index in 0..MAX_MATERIALS {
        let directory = root.join(format!("materials/bulk/M{index}"));
        std::fs::create_dir_all(&directory).unwrap();
        std::fs::write(
            directory.join(assets::MATERIAL_FILE),
            br#"{"format":1,"base":"Brick","maps":{"color":"color.png"}}"#,
        )
        .unwrap();
    }
    std::fs::write(dir.join("color.png"), png(16, 16, 255)).unwrap();
    let request = MaterialRequest {
        name: "One More".into(),
        folder: vec!["walls".into()],
        base: "Brick".into(),
        maps: BTreeMap::from([(
            "color".to_owned(),
            prepare_map(&dir.join("color.png")).unwrap(),
        )]),
        tuning: MaterialTuning::default(),
    };
    let error = import_material(&root, &request, Conflict::KeepBoth).unwrap_err();
    assert!(
        format!("{error:#}").contains("Project material limit"),
        "{error:#}"
    );
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn incomplete_scan_preserves_sidecars() {
    let dir = scratch("partial");
    let root = dir.join("assets");
    let source = dir.join("logo.png");
    std::fs::write(&source, png(4, 4, 255)).unwrap();
    for name in ["a", "b", "c"] {
        write(
            &root,
            &prepare(&source).unwrap(),
            &[],
            Some(name),
            Conflict::KeepBoth,
        )
        .unwrap();
    }
    std::fs::remove_file(root.join("Images/b.png")).unwrap();
    let partial = assets::scan_bounded(&root, 1, assets::MAX_WALK_ENTRIES);
    assert!(!partial.completeness.is_authoritative());
    reconcile(&root, &partial).unwrap();
    assert!(
        root.join("Images/b.png.meta.json").is_file(),
        "a scan that did not see everything removes nothing"
    );

    let whole = assets::scan(&root);
    assert!(whole.completeness.is_authoritative());
    let (index, _) = reconcile(&root, &whole).unwrap();
    assert!(!index.assets.contains_key("Images/b.png"));
    assert!(
        !root.join("Images/b.png.meta.json").exists(),
        "the sidecar of what is gone goes"
    );
    assert!(index.assets.contains_key("Images/a.png"));
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn unreadable_entry_kept() {
    let dir = scratch("entry");
    let root = dir.join("assets");
    std::fs::create_dir_all(root.join("images")).unwrap();
    std::fs::write(root.join("images/logo.png"), png(2, 2, 255)).unwrap();
    std::fs::write(
        root.join("images/logo.png.meta.json"),
        r#"{ "id": "not-an-id" }"#,
    )
    .unwrap();

    let listing = list(&root);
    assert!(
        listing
            .entry_problems
            .iter()
            .any(|(path, _)| path == "images/logo.png"),
        "it is reported: {:?}",
        listing.entry_problems
    );

    let source = dir.join("extra.png");
    std::fs::write(&source, png(4, 4, 255)).unwrap();
    write(
        &root,
        &prepare(&source).unwrap(),
        &[],
        None,
        Conflict::KeepBoth,
    )
    .unwrap();
    let written = std::fs::read_to_string(root.join("images/logo.png.meta.json")).unwrap();
    assert!(
        written.contains("not-an-id"),
        "the sidecar nobody could read survived an unrelated import: {written}"
    );
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn asset_is_listed_by_path() {
    let dir = scratch("unwritable");
    let root = dir.join("assets");
    std::fs::create_dir_all(root.join("images")).unwrap();
    std::fs::write(root.join("images/dropped.png"), png(2, 2, 255)).unwrap();
    let listing = list(&root);
    assert_eq!(listing.assets.len(), 1);
    assert_eq!(listing.assets[0].id.as_deref(), Some("images/dropped.png"));
    assert!(
        !root.join("images/dropped.png.meta.json").exists(),
        "nothing to say, nothing written"
    );
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn rename_matches_case_insensitive_references() {
    use asterune_game_core::instance::ClassId;
    let mut document = StudioDocument::blank();
    let world_root = document
        .arena()
        .iter()
        .find(|node| node.class == ClassId::World)
        .map(|node| node.id)
        .unwrap();
    let part = document
        .insert_object(
            asterune_game_core::instance::object::Recipe::Block,
            Some(world_root),
        )
        .unwrap();
    let decal = document
        .insert_instance(ClassId::Decal, Some(part))
        .unwrap();
    document
        .set_reflected_property(
            decal,
            "Texture",
            Variant::ContentId("asset://images/ui/logo.png".into()),
        )
        .unwrap();
    assert_eq!(
        count_references(document.arena(), "images/UI/Logo.png").properties,
        1
    );
    let changed =
        rewrite_references(&mut document, "images/UI/Logo.png", "images/ui/Brand.png").unwrap();
    assert_eq!(changed, 1);
    let texture = reflection::slots(document.arena(), decal)
        .into_iter()
        .find(|slot| slot.name == "Texture")
        .unwrap()
        .value;
    assert_eq!(
        texture,
        Variant::ContentId("asset://images/ui/Brand.png".into())
    );
}

#[test]
fn script_asset_reference_counted_not_rewritten() {
    use asterune_game_core::instance::ClassId;
    let mut document = StudioDocument::blank();
    let world_root = document
        .arena()
        .iter()
        .find(|node| node.class == ClassId::World)
        .map(|node| node.id)
        .unwrap();
    let script = document
        .insert_instance(ClassId::Script, Some(world_root))
        .unwrap();
    document
        .set_reflected_property(
            script,
            "Source",
            Variant::String(
                "local icon = \"asset://images/ui/logo.png\"\nprint(icon)\n".to_owned(),
            ),
        )
        .unwrap();
    let uses = count_references(document.arena(), "images/ui/logo.png");
    assert_eq!(uses.properties, 0);
    assert_eq!(uses.scripts, 1, "the script is counted");
    assert_eq!(
        rewrite_references(&mut document, "images/ui/logo.png", "images/ui/badge.png").unwrap(),
        0,
        "and the script is not rewritten"
    );
}

#[test]
fn home_folder_preserves_library_case() {
    let dir = scratch("home-case");
    let root = dir.join("assets");
    assert_eq!(
        home_folder(&root, AssetKind::Image, "ui"),
        vec!["Images", "ui"],
        "a new library's kind folders are capitalised"
    );
    std::fs::create_dir_all(root.join("images")).unwrap();
    assert_eq!(
        home_folder(&root, AssetKind::Image, ""),
        vec!["images"],
        "an older project's lower-case folder is reused, not doubled"
    );
    assert_eq!(
        home_folder(&root, AssetKind::Image, "IMAGES/icons"),
        vec!["images", "icons"],
        "a kind's folder named in any case is that folder"
    );
    assert_eq!(home_folder(&root, AssetKind::Audio, ""), vec!["Audio"]);
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn tally_of_matches_names_entry() {
    let paths: Vec<String> = [
        "images/Logo.png",
        "asset://Graphs/Rock",
        "images/logo.PNG",
        "Sounds/Hit.ogg",
    ]
    .map(str::to_owned)
    .to_vec();
    let values: Vec<String> = [
        "asset://images/Logo.png",
        "  ASSET://IMAGES/LOGO.PNG ",
        "asset://images/Logo.pngx",
        "asset://Graphs/Rock#BaseColor",
        "asset://graphs/rock?Seed=2",
        "asset://Graphs/Rock/Layer",
        "asset://Graphs/Rocky",
        "asset://Sounds/Hit.ogg",
        "example://images/Logo.png",
        "",
    ]
    .map(str::to_owned)
    .to_vec();
    let scripts = values[..4].iter().cloned().map(ScriptReference::Id);
    let tally = tally_of(&paths, values.iter(), scripts.collect::<Vec<_>>().iter());
    for (index, path) in paths.iter().enumerate() {
        let target = format!("asset://{}", path.trim_start_matches("asset://"));
        let named = |values: &[String]| {
            values
                .iter()
                .filter(|value| asterune_core_types::assets::names_entry(value, &target))
                .count()
        };
        assert_eq!(tally[index].properties, named(&values), "{path}");
        assert_eq!(tally[index].scripts, named(&values[..4]), "{path}");
    }
    assert_eq!(tally[0].properties, 2);
    assert_eq!(tally[1].properties, 3);
}

#[test]
fn script_strings_resolve_potential_asset_references() {
    let paths = [
        "Images/exit.png",
        "Images/exit_1.png",
        "Images/Exit_2.png",
        "Images/entry.png",
        "Materials/Brick",
        "Materials/Brick2",
    ]
    .map(str::to_owned);
    let cases: [(&str, &[usize]); 9] = [
        ("'asset://Images/exit.png'", &[0]),
        ("'asset://Images/exit_' .. n", &[1, 2]),
        ("\"asset://Images/exit_\"..n", &[1, 2]),
        ("`asset://Images/exit{n}.png`", &[0, 1, 2]),
        ("string.format('asset://Images/exit_%d.png', n)", &[1, 2]),
        ("local signs = 'asset://Images/exit'", &[0, 1, 2]),
        ("'asset://Images/' .. name", &[0, 1, 2, 3]),
        ("'asset://Materials/Brick'", &[4]),
        ("'asset://Materials/Brick' .. n", &[4, 5]),
    ];
    for (source, expected) in cases {
        let mut world = asterune_game_core::World::new();
        world.instances_mut().allocate(
            asterune_game_core::instance::ClassId::ModuleScript,
            "Signs",
            asterune_game_core::instance::InstanceComponent::Script(
                asterune_game_core::instance::ScriptComponent {
                    source: source.to_owned(),
                    ..Default::default()
                },
            ),
        );
        let named: Vec<usize> = tally_references(world.instances(), &paths)
            .iter()
            .enumerate()
            .filter(|(_, uses)| uses.scripts == 1)
            .map(|(index, _)| index)
            .collect();
        assert_eq!(named, expected, "{source}");
    }
}

#[test]
fn default_folder_icons_exist() {
    for (kind, icon, _) in DEFAULT_FOLDERS {
        assert!(
            project_assets::assets::icons::VECTOR_SOURCES
                .iter()
                .any(|(name, _)| *name == icon),
            "{kind:?} wears {icon}, which is not an icon"
        );
    }
}
