use asterune_game_core::game::BUNDLE_VERSION;
use asterune_game_core::instance::ClassId;
use asterune_game_core::reflection::Variant;
use asterune_game_core::serialize;
use asterune_player_meta::player::VrSupport;

use super::*;
use crate::library;
use crate::project::{APPLICATION_FILE, ApplicationSettings, application};

fn scratch(name: &str) -> PathBuf {
    asterune_testkit::scratch(&format!("studio-export-{name}"))
}

#[test]
fn packaging_preserves_tree_contents_and_hashes() {
    let root = scratch("physical-tree");
    let source = root.join("source");
    fs::create_dir_all(source.join("nested/empty")).unwrap();
    fs::write(source.join("z.data"), b"last").unwrap();
    fs::write(source.join("nested/a.data"), b"nested").unwrap();
    fs::write(source.join(".hidden"), b"hidden").unwrap();
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(source.join("z.data"), fs::Permissions::from_mode(0o755)).unwrap();
    }
    let destination = root.join("copy");
    copy_dir(&source, &destination).unwrap();
    assert!(destination.join("nested/empty").is_dir());
    let report = report::output_files(&destination).unwrap();
    let archived = archive::entries_under(&destination, "Game").unwrap();
    assert_eq!(report.len(), 3);
    assert_eq!(
        report
            .iter()
            .map(|file| file.path.as_str())
            .collect::<Vec<_>>(),
        [".hidden", "nested/a.data", "z.data"]
    );
    for (file, entry) in report.iter().zip(&archived) {
        assert_eq!(entry.path, format!("Game/{}", file.path));
        assert_eq!(file.bytes, entry.bytes.len() as u64);
        assert_eq!(file.sha256, sha256_hex(&entry.bytes));
        assert_eq!(fs::read(source.join(&file.path)).unwrap(), entry.bytes);
        #[cfg(unix)]
        assert_eq!(entry.executable, file.path == "z.data");
    }
    fs::remove_dir_all(root).unwrap();
}

#[cfg(unix)]
#[test]
fn packaging_rejects_links_reported_by_preflight() {
    use std::os::unix::fs::symlink;
    let root = scratch("packaging-links");
    let source = root.join("source");
    fs::create_dir(&source).unwrap();
    let link = source.join("cycle");
    symlink(&source, &link).unwrap();
    let linked_root = root.join("linked-root");
    symlink(&source, &linked_root).unwrap();
    for path in [&source, &linked_root] {
        assert!(copy_dir(path, &root.join("copy")).is_err());
        assert!(archive::entries_under(path, "Game").is_err());
        assert!(report::output_files(path).is_err());
    }
    assert_eq!(find_symlinks(&source).unwrap(), [link]);
    assert_eq!(find_symlinks(&linked_root).unwrap(), [linked_root]);
    fs::remove_dir_all(root).unwrap();
}

#[test]
fn only_missing_asset_root_is_optional() {
    let root = scratch("invalid-assets");
    let project = StudioProject::create(root.join("project"), "Tower").unwrap();
    let assets = library::root(&project);
    let templates = stage(&root.join("templates"));
    let mut request = ExportRequest {
        directory: root.join("out"),
        targets: vec![ExportTarget::LinuxX86_64],
        ..Default::default()
    };
    assert!(!assets.exists());
    assert!(prepare(&project, &OpenScenes::default(), &templates, &request).is_ok());
    fs::write(&assets, b"not a library").unwrap();
    for cooking in [Cooking::All, Cooking::Used] {
        request.profile.cooking = cooking;
        assert!(prepare(&project, &OpenScenes::default(), &templates, &request).is_err());
    }
    fs::remove_file(&assets).unwrap();
    #[cfg(unix)]
    {
        std::os::unix::fs::symlink(root.join("missing"), &assets).unwrap();
        for cooking in [Cooking::All, Cooking::Used] {
            request.profile.cooking = cooking;
            assert!(prepare(&project, &OpenScenes::default(), &templates, &request).is_err());
        }
    }
    assert!(
        !request.directory.exists(),
        "refusal precedes any output writes"
    );
    fs::remove_dir_all(root).unwrap();
}

fn stage(root: &Path) -> Templates {
    for target in ExportTarget::ALL {
        stage_one(root, target, PlayerProfile::Release);
    }
    Templates::locate_from(Some(root), None, PlayerProfile::Release)
}

fn stage_servers(root: &Path) -> Templates {
    for target in ExportTarget::ALL {
        stage_product(
            root,
            target,
            PlayerProfile::Release,
            Product::DedicatedServer,
        );
    }
    Templates::locate_from_product(
        Some(root),
        None,
        PlayerProfile::Release,
        Product::DedicatedServer,
    )
}

fn template_bytes(target: ExportTarget) -> Vec<u8> {
    let mut bytes = format!("asterune-player for {}", target.key()).into_bytes();
    bytes.extend_from_slice(&asterune_volume::keyslot::EMPTY);
    bytes
}

const WEB_PLAYER_FILES: [&str; 5] = [
    "asterune-player.js",
    "program.js",
    "start.js",
    "snippets/engine/sound.js",
    "fonts/Regular.ttf.zst",
];

const LICENSES: &str = "asterune-licenses.txt";

fn stage_one(root: &Path, target: ExportTarget, profile: PlayerProfile) -> PathBuf {
    stage_product(root, target, profile, Product::Client)
}

fn stage_product(
    root: &Path,
    target: ExportTarget,
    profile: PlayerProfile,
    product: Product,
) -> PathBuf {
    let dir = root.join(target.key());
    fs::create_dir_all(&dir).unwrap();
    let path = dir.join(target.template_binary(product));
    let mut bytes = format!("{} for {}", product.crate_name(), target.key()).into_bytes();
    if product == Product::Client {
        bytes.extend_from_slice(&asterune_volume::keyslot::EMPTY);
    }
    fs::write(&path, &bytes).unwrap();
    let mut descriptor = TemplateDescriptor::of_this_engine_for(target, profile, product);
    descriptor.sha256 = sha256_hex(&bytes);
    fs::write(dir.join(TemplateDescriptor::FILE), descriptor.to_json()).unwrap();
    let notices = format!("notices of the {} {}", target.key(), product.crate_name());
    fs::write(dir.join(LICENSES), notices).unwrap();
    if target == ExportTarget::WindowsX86_64 && product == Product::Client {
        fs::write(dir.join("dxcompiler.dll"), b"compiler").unwrap();
    }
    if target == ExportTarget::Web {
        for folder in ["snippets/engine", "fonts"] {
            fs::create_dir_all(dir.join(folder)).unwrap();
        }
        for file in WEB_PLAYER_FILES {
            fs::write(dir.join(file), file).unwrap();
        }
    }
    path
}

fn game_project(root: &Path) -> StudioProject {
    crate::test_support::write_game(root, "Tower", &["lobby", "arena"]);
    for (key, tags) in [("lobby", "[\"lobby\"]"), ("arena", "[\"match-map\"]")] {
        let source = root.join("scenes").join(key);
        fs::create_dir_all(&source).unwrap();
        fs::write(source.join("Main.server.astra"), format!("print('{key}')")).unwrap();
        fs::write(
            root.join("scenes").join(key).join("scene.json"),
            format!("{{\n\t\"class\": \"Folder\",\n\t\"about\": {{ \"tags\": {tags} }}\n}}\n"),
        )
        .unwrap();
    }
    StudioProject::open(root).unwrap()
}

#[test]
fn file_name_sanitizes_title() {
    assert_eq!(file_name("Cold: Storage"), "Cold Storage");
    assert_eq!(file_name("  ...  "), "Game");
    assert_eq!(file_name("Tower/Defense?"), "TowerDefense");
    assert_eq!(file_name("Ünïcode Game."), "Ünïcode Game");
    assert_eq!(file_name("Trailing space "), "Trailing space");
}

#[test]
fn file_name_length_and_invisible_characters() {
    let long = "A".repeat(400);
    let name = file_name(&long);
    assert!(name.len() <= MAX_NAME_BYTES, "{} bytes", name.len());
    assert!(format!("{name}-macos-aarch64").len() < 255);
    let wide = "é".repeat(400);
    let name = file_name(&wide);
    assert!(name.len() <= MAX_NAME_BYTES);
    assert!(name.chars().all(|character| character == 'é'), "{name}");
    assert!(!file_name(&format!("{}.", "A".repeat(MAX_NAME_BYTES))).ends_with('.'));

    assert_eq!(file_name("Game\u{202e}gnp.exe"), "Gamegnp.exe");
    assert_eq!(file_name("To\u{200b}wer"), "Tower");
    assert_eq!(file_name("\u{feff}Tower\u{00ad}"), "Tower");
}

#[test]
fn file_name_escapes_reserved_device_names() {
    for reserved in RESERVED_DEVICE_NAMES {
        assert_eq!(file_name(reserved), format!("{reserved}_"), "{reserved}");
    }
    assert_eq!(file_name("nul"), "nul_", "case does not save it");
    assert_eq!(file_name("Con.exe"), "Con.exe_", "nor does an extension");
    assert_eq!(
        file_name("CONSOLE"),
        "CONSOLE",
        "only the whole stem is reserved"
    );
    assert_eq!(file_name("COM10"), "COM10", "and only the ones that exist");
    for name in ["LPT0", "LPT9", "COM0", "COM9", "AUX", "PRN"] {
        assert_eq!(
            file_name(name),
            format!("{name}_"),
            "{name} is a Windows device"
        );
    }
}

#[test]
fn templates_located_in_search_order() {
    let root = scratch("templates");
    let env = root.join("env");
    let studio = root.join("studio").join(TEMPLATES_DIRECTORY);
    stage_one(&env, ExportTarget::WindowsX86_64, PlayerProfile::Release);
    stage_one(&studio, ExportTarget::WindowsX86_64, PlayerProfile::Release);
    stage_one(&studio, ExportTarget::LinuxX86_64, PlayerProfile::Release);
    let found = Templates::locate_from(
        Some(&env),
        Some(&root.join("studio").join("asterune-studio")),
        PlayerProfile::Release,
    );
    assert_eq!(
        found.get(ExportTarget::WindowsX86_64),
        Some(
            env.join("windows-x86_64")
                .join("asterune-player.exe")
                .as_path()
        ),
        "the environment wins"
    );
    assert_eq!(
        found.get(ExportTarget::LinuxX86_64),
        Some(
            studio
                .join("linux-x86_64")
                .join("asterune-player")
                .as_path()
        )
    );
    assert_eq!(found.get(ExportTarget::MacOsAarch64), None);
    assert!(
        found
            .refusal(ExportTarget::MacOsAarch64)
            .contains("player-templates/macos-aarch64")
    );
    assert_eq!(
        found.available(),
        vec![ExportTarget::WindowsX86_64, ExportTarget::LinuxX86_64]
    );
    fs::remove_dir_all(root).unwrap();
}

#[test]
fn staged_template_descriptor_validated() {
    let root = scratch("strict-templates");
    let env = root.join("env");
    let studio = root.join("studio").join(TEMPLATES_DIRECTORY);
    let executable = root.join("studio").join("asterune-studio");
    let target = ExportTarget::LinuxX86_64;

    let player = stage_one(&env, target, PlayerProfile::Release);
    let descriptor = env.join(target.key()).join(TemplateDescriptor::FILE);
    let older = {
        let mut value: serde_json::Value =
            serde_json::from_slice(&fs::read(&descriptor).unwrap()).unwrap();
        value
            .as_object_mut()
            .unwrap()
            .insert("schemaVersion".into(), 0.into());
        value.to_string()
    };
    fs::write(&descriptor, &older).unwrap();
    let found = Templates::locate_from(Some(&env), None, PlayerProfile::Release);
    assert_eq!(found.get(target), None);
    assert!(
        found.refusal(target).contains("file 0"),
        "{}",
        found.refusal(target)
    );
    let newer = older.replace("\"schemaVersion\":0", "\"schemaVersion\":99");
    fs::write(&descriptor, &newer).unwrap();
    let found = Templates::locate_from(Some(&env), None, PlayerProfile::Release);
    assert!(
        found.refusal(target).contains("file 99"),
        "{}",
        found.refusal(target)
    );

    let mut descriptor_value = TemplateDescriptor::of_this_engine(target, PlayerProfile::Release);
    descriptor_value.sha256 = String::new();
    fs::write(&descriptor, descriptor_value.to_json()).unwrap();
    let found = Templates::locate_from(Some(&env), None, PlayerProfile::Release);
    assert_eq!(found.get(target), None);
    assert!(
        found.refusal(target).contains("no valid SHA-256 digest"),
        "{}",
        found.refusal(target)
    );
    assert!(player.is_file());

    stage_one(&studio, target, PlayerProfile::Release);
    let found = Templates::locate_from(Some(&env), Some(&executable), PlayerProfile::Release);
    assert_eq!(
        found.get(target),
        Some(
            studio
                .join(target.key())
                .join(target.player_binary())
                .as_path()
        ),
        "a stale template in ASTERUNE_PLAYER_TEMPLATES hid the packaged one"
    );
    fs::remove_dir_all(root).unwrap();
}

#[test]
fn local_build_template_reports_warnings() {
    let root = scratch("local-build");
    let target = ExportTarget::LinuxX86_64;
    let staged = stage_one(&root.join("env"), target, PlayerProfile::Release);
    let found = Templates::locate_from(Some(&root.join("env")), None, PlayerProfile::Release);
    let template = found.template(target).unwrap();
    assert_eq!(template.source, TemplateSource::Staged);
    assert!(template.caveats().is_empty());
    assert_eq!(template.player, staged);

    let local = Template {
        target,
        player: staged,
        source: TemplateSource::LocalBuild,
        descriptor: TemplateDescriptor::of_this_engine(target, PlayerProfile::Debug),
        problem: None,
        unused: Vec::new(),
        absent: Vec::new(),
    };
    assert_eq!(
        local.caveats(),
        vec!["debug build", "unverified developer build"]
    );
    fs::remove_dir_all(root).unwrap();
}

#[test]
fn template_descriptor_matches_build_script() {
    let root = scratch("descriptor-contract");
    let path = root.join(TemplateDescriptor::FILE);
    fs::write(
        &path,
        r#"{
  "schemaVersion": 2,
  "target": "linux-x86_64",
  "profile": "release",
  "engineVersion": "26.1.0-beta.1",
  "engineAbi": 1,
  "playerManifestVersions": [1],
  "gameBundleVersions": [2],
  "features": ["volume", "key-slot"],
  "sha256": "abc",
  "preset": "basic-3d",
  "modules": ["runtime", "astra", "astra-shell"]
}
"#,
    )
    .unwrap();
    let descriptor = TemplateDescriptor::read(&path).expect("the build script's descriptor reads");
    assert_eq!(descriptor.target, ExportTarget::LinuxX86_64.key());
    assert_eq!(descriptor.profile, PlayerProfile::Release);
    assert_eq!(descriptor.sha256, "abc");
    assert_eq!(descriptor.preset, "basic-3d");
    assert_eq!(
        descriptor.module_set(),
        [
            asterune_build::Module::Runtime,
            asterune_build::Module::Astra,
            asterune_build::Module::AstraShell
        ]
    );
    let mine =
        TemplateDescriptor::of_this_engine(ExportTarget::LinuxX86_64, PlayerProfile::Release);
    fs::write(&path, mine.to_json()).unwrap();
    assert_eq!(TemplateDescriptor::read(&path).unwrap(), mine);
    assert!(mine.incompatibility(ExportTarget::LinuxX86_64).is_none());
    assert!(
        mine.incompatibility(ExportTarget::WindowsX86_64).is_some(),
        "a descriptor is for one target"
    );
    fs::remove_dir_all(root).unwrap();
}

#[test]
fn export_target_parsing() {
    assert_eq!(
        ExportTarget::from_key("windows-x86_64"),
        Some(ExportTarget::WindowsX86_64)
    );
    assert_eq!(
        ExportTarget::from_key("MACOS-AARCH64"),
        Some(ExportTarget::MacOsAarch64)
    );
    assert_eq!(
        ExportTarget::from_key("windows"),
        Some(ExportTarget::WindowsX86_64)
    );
    assert_eq!(
        ExportTarget::from_key("linux"),
        Some(ExportTarget::LinuxX86_64)
    );
    assert_eq!(ExportTarget::from_key("macos"), None);
    assert!(ExportTarget::unknown_key("macos").contains("macos-aarch64"));
    assert!(ExportTarget::unknown_key("bsd").contains("windows-x86_64"));
    assert_eq!(ExportTarget::MacOsX86_64.os(), TargetOs::MacOs);
    assert_eq!(ExportTarget::MacOsAarch64.os(), TargetOs::MacOs);
    assert_eq!(ExportTarget::MacOsAarch64.triple(), "aarch64-apple-darwin");
    let keys: std::collections::BTreeSet<&str> = ExportTarget::ALL
        .iter()
        .map(|target| target.key())
        .collect();
    let triples: std::collections::BTreeSet<&str> = ExportTarget::ALL
        .iter()
        .map(|target| target.triple())
        .collect();
    assert_eq!(keys.len(), ExportTarget::ALL.len());
    assert_eq!(triples.len(), ExportTarget::ALL.len());
}

#[test]
fn incompatible_template_rejected_with_reason() {
    let root = scratch("descriptors");
    let target = ExportTarget::WindowsX86_64;
    let directory = root.join(target.key());
    let player = stage_one(&root, target, PlayerProfile::Release);
    let descriptor_file = directory.join(TemplateDescriptor::FILE);
    let found = |root: &Path| Templates::locate_from(Some(root), None, PlayerProfile::Release);
    assert!(
        found(&root).get(target).is_some(),
        "a well-formed template is usable"
    );

    let mut older = TemplateDescriptor::of_this_engine(target, PlayerProfile::Release);
    older.engine_abi = asterune_player_meta::ENGINE_ABI + 1;
    older.engine_version = "0.0.1".into();
    fs::write(&descriptor_file, older.to_json()).unwrap();
    let templates = found(&root);
    assert!(templates.get(target).is_none());
    let reason = templates.refusal(target);
    assert!(reason.contains("ABI"), "{reason}");
    assert!(
        reason.contains("0.0.1"),
        "the engine it is is named: {reason}"
    );

    let mut stale = TemplateDescriptor::of_this_engine(target, PlayerProfile::Release);
    stale.game_bundle_versions = vec![BUNDLE_VERSION - 1];
    fs::write(&descriptor_file, stale.to_json()).unwrap();
    assert!(found(&root).refusal(target).contains("Game bundle"));

    fs::write(
        &descriptor_file,
        TemplateDescriptor::of_this_engine(target, PlayerProfile::Release).to_json(),
    )
    .unwrap();
    let mut with_digest = TemplateDescriptor::of_this_engine(target, PlayerProfile::Release);
    with_digest.sha256 = sha256_hex(b"something else");
    fs::write(&descriptor_file, with_digest.to_json()).unwrap();
    assert!(found(&root).refusal(target).contains("digest"));

    fs::remove_file(&descriptor_file).unwrap();
    let templates = found(&root);
    assert!(templates.get(target).is_none());
    let reason = templates.refusal(target);
    assert!(reason.contains(TemplateDescriptor::FILE), "{reason}");
    assert!(
        reason.contains("node engine/scripts/build-player.mjs"),
        "{reason}"
    );
    assert!(player.is_file(), "nothing was deleted to find this out");
    fs::remove_dir_all(root).unwrap();
}

#[test]
fn release_export_skips_debug_player() {
    let root = scratch("profiles");
    let target = ExportTarget::LinuxX86_64;
    stage_one(&root, target, PlayerProfile::Debug);
    let release = Templates::locate_from(Some(&root), None, PlayerProfile::Release);
    assert!(
        release.get(target).is_none(),
        "a debug player was offered to a normal export"
    );
    let reason = release.refusal(target);
    assert!(reason.contains("template debug"), "{reason}");
    let debug = Templates::locate_from(Some(&root), None, PlayerProfile::Debug);
    assert!(debug.get(target).is_some());
    assert_eq!(
        debug.template(target).unwrap().profile(),
        PlayerProfile::Debug
    );
    stage_one(&root, ExportTarget::WindowsX86_64, PlayerProfile::Release);
    let debug = Templates::locate_from(Some(&root), None, PlayerProfile::Debug);
    assert!(debug.get(ExportTarget::WindowsX86_64).is_none());
    fs::remove_dir_all(root).unwrap();
}

fn icon_png(edge: u32) -> Vec<u8> {
    let image = image::RgbaImage::from_pixel(edge, edge, image::Rgba([12, 34, 56, 255]));
    let mut out = std::io::Cursor::new(Vec::new());
    image::DynamicImage::ImageRgba8(image)
        .write_to(&mut out, image::ImageFormat::Png)
        .unwrap();
    out.into_inner()
}

#[test]
fn build_report_describes_product() {
    let root = scratch("report");
    let project_dir = root.join("project");
    let project = StudioProject::create(&project_dir, "Tower").unwrap();
    let assets = library::root(&project);
    fs::create_dir_all(assets.join("images")).unwrap();
    fs::write(assets.join("images").join("logo.png"), icon_png(8)).unwrap();
    let templates = stage(&root.join("templates"));
    let out = root.join("out");

    let profiles = profiles::builtin();
    let linux = profiles
        .iter()
        .find(|profile| profile.id == "linux-release")
        .unwrap()
        .clone();
    let outcome = export(
        &project,
        &OpenScenes::default(),
        &templates,
        &ExportRequest {
            directory: out.clone(),
            targets: vec![ExportTarget::LinuxX86_64],
            profile: linux,
            ..Default::default()
        },
    )
    .unwrap();

    let path = report::report_path(&out, "Tower", ExportTarget::LinuxX86_64, Product::Client);
    assert!(path.is_file(), "no report at {}", path.display());
    let report = BuildReport::read(&path).unwrap();
    assert_eq!(report.format_version, report::FORMAT_VERSION);
    assert_eq!(report.target, "linux-x86_64");
    assert_eq!(report.profile.id, "linux-release");
    assert_eq!(report.profile.product, Product::Client);
    assert_eq!(report.engine.version, asterune_version::VERSION);
    assert_eq!(report.engine.commit, asterune_version::COMMIT);
    assert_eq!(report.project.id, project.project_id());
    assert_eq!(
        report.formats.player_manifest,
        PlayerManifest::FORMAT_VERSION
    );
    assert_eq!(
        report.template.sha256,
        sha256_hex(&template_bytes(ExportTarget::LinuxX86_64))
    );
    assert_eq!(
        report.content.game_file, GAME_FILE,
        "every project is a game"
    );
    assert_eq!(report.content.assets.as_ref().unwrap().included, 1);
    assert!(report.signing.is_empty(), "nothing asked to be signed");
    assert_eq!(report.profile.configuration, Configuration::Shipping);

    let product = out.join("Tower-linux-x86_64");
    let mut shipped: Vec<&str> = report
        .outputs
        .iter()
        .map(|file| file.path.as_str())
        .collect();
    shipped.sort();
    assert_eq!(shipped, ["Tower", "Tower.astv", LICENSES]);
    let volume = report.content.volume.as_ref().expect("a volume build");
    assert!(volume.sealed && !volume.embedded);
    assert_eq!(volume.file, "Tower.astv");
    assert!(report.content.protection.player_locked);
    assert!(report.content.protection.sealed_with.is_some());
    assert!(
        report.verify(&product).is_empty(),
        "{:?}",
        report.verify(&product)
    );

    let key = keys::project_key(project.root()).unwrap();
    assert!(
        asterune_volume::Volume::open(&product.join("Tower.astv"), None).is_err(),
        "the volume does not open without the project's key"
    );
    let opened = asterune_volume::Volume::open(&product.join("Tower.astv"), Some(&key)).unwrap();
    assert!(opened.contains("assets/images/logo.png"));
    assert!(
        !opened
            .entries()
            .any(|entry| entry.path.ends_with(".meta.json")),
        "no asset sidecar ships"
    );
    let manifest = PlayerManifest::parse(
        &opened.read(MANIFEST_FILE).unwrap(),
        Path::new(MANIFEST_FILE),
    )
    .unwrap();
    assert!(manifest.build_id.is_some());
    let player = fs::read(product.join("Tower")).unwrap();
    let at = asterune_volume::keyslot::locate(&template_bytes(ExportTarget::LinuxX86_64)).unwrap();
    let slot: [u8; asterune_volume::keyslot::SLOT_LEN] = player
        [at..at + asterune_volume::keyslot::SLOT_LEN]
        .try_into()
        .unwrap();
    let filled = asterune_volume::keyslot::read(&slot).expect("the player's slot holds the key");
    assert_eq!(filled.key, key);
    assert!(filled.locked());

    fs::write(product.join("Tower"), b"not the player any more").unwrap();
    assert_eq!(report.verify(&product).len(), 1);
    assert_eq!(
        outcome.report(ExportTarget::LinuxX86_64).unwrap().build_id,
        report.build_id
    );

    let package = report
        .packages
        .first()
        .expect("linux-release packages a tar.zst");
    assert_eq!(package.format, PackageFormat::TarZstd);
    let packaged = PathBuf::from(&package.path);
    assert!(packaged.is_file(), "{}", packaged.display());
    assert_eq!(packaged.file_name().unwrap(), "Tower-linux-x86_64.tar.zst");
    assert_eq!(sha256_hex(&fs::read(&packaged).unwrap()), package.sha256);
    fs::remove_dir_all(root).unwrap();
}

#[test]
fn build_id_deterministic() {
    let root = scratch("reproducible");
    let project_dir = root.join("project");
    let mut project = StudioProject::create(&project_dir, "Tower").unwrap();
    let templates = stage(&root.join("templates"));
    let request = |directory: PathBuf| ExportRequest {
        directory,
        targets: vec![ExportTarget::LinuxX86_64],
        ..Default::default()
    };
    let first = export(
        &project,
        &OpenScenes::default(),
        &templates,
        &request(root.join("one")),
    )
    .unwrap();
    std::thread::sleep(std::time::Duration::from_millis(20));
    let second = export(
        &project,
        &OpenScenes::default(),
        &templates,
        &request(root.join("two")),
    )
    .unwrap();
    let build = |outcome: &ExportOutcome| {
        outcome
            .report(ExportTarget::LinuxX86_64)
            .unwrap()
            .build_id
            .clone()
    };
    assert_eq!(
        build(&first),
        build(&second),
        "the clock got into the build id"
    );
    assert_ne!(
        first.report(ExportTarget::LinuxX86_64).unwrap().built_at,
        String::new(),
        "the report does not say when it was built"
    );

    project
        .document_mut()
        .insert_instance(ClassId::Object, None)
        .unwrap();
    let third = export(
        &project,
        &OpenScenes::default(),
        &templates,
        &request(root.join("three")),
    )
    .unwrap();
    assert_ne!(
        build(&first),
        build(&third),
        "a changed place is the same build"
    );
    fs::remove_dir_all(root).unwrap();
}

#[test]
fn export_includes_game_icon() {
    let root = scratch("icon");
    let project_dir = root.join("project");
    let _project = StudioProject::create(&project_dir, "Tower").unwrap();
    fs::write(project_dir.join("icon.png"), icon_png(64)).unwrap();
    application::write(
        &project_dir,
        &application::AppManifest {
            settings: ApplicationSettings {
                id: Some("com.example.tower".into()),
                icon: Some("icon.png".into()),
                ..Default::default()
            },
            runtime: application::new_project_runtime(),
        },
    )
    .unwrap();
    let project = StudioProject::open(&project_dir).unwrap();
    let _ = project.application();
    let templates = stage(&root.join("templates"));
    let out = root.join("out");
    export(
        &project,
        &OpenScenes::default(),
        &templates,
        &ExportRequest {
            directory: out.clone(),
            targets: vec![ExportTarget::LinuxX86_64, ExportTarget::MacOsAarch64],
            ..Default::default()
        },
    )
    .unwrap();

    let linux = out.join("Tower-linux-x86_64");
    assert!(
        linux.join(content::ICON_FILE).is_file(),
        "the icon did not travel"
    );
    let manifest = PlayerManifest::read(&linux.join(MANIFEST_FILE)).unwrap();
    assert_eq!(manifest.icon.as_deref(), Some(content::ICON_FILE));

    let resources = out
        .join("Tower-macos-aarch64")
        .join("Tower.app")
        .join("Contents")
        .join("Resources");
    assert!(resources.join(content::ICON_FILE).is_file());
    let icns = resources.join(content::ICNS_FILE);
    assert!(icns.is_file(), "a macOS bundle has no icon resource");
    assert_eq!(&fs::read(&icns).unwrap()[0..4], b"icns");
    let plist = fs::read_to_string(
        out.join("Tower-macos-aarch64")
            .join("Tower.app")
            .join("Contents")
            .join("Info.plist"),
    )
    .unwrap();
    assert!(plist.contains("<key>CFBundleIconFile</key>"), "{plist}");
    assert!(plist.contains(content::ICNS_FILE), "{plist}");
    assert!(
        plist.contains("<string>com.example.tower</string>"),
        "{plist}"
    );

    let plain = StudioProject::create(root.join("plain"), "Plain").unwrap();
    export(
        &plain,
        &OpenScenes::default(),
        &templates,
        &ExportRequest {
            directory: root.join("plain-out"),
            targets: vec![ExportTarget::LinuxX86_64],
            ..Default::default()
        },
    )
    .unwrap();
    let bare = root.join("plain-out").join("Plain-linux-x86_64");
    assert!(!bare.join(content::ICON_FILE).exists());
    assert!(
        PlayerManifest::read(&bare.join(MANIFEST_FILE))
            .unwrap()
            .icon
            .is_none()
    );
    fs::remove_dir_all(root).unwrap();
}

#[test]
fn export_ships_template_license_notices() {
    let root = scratch("licenses");
    let project = game_project(&root.join("project"));
    let out = root.join("out");
    let targets = [
        (ExportTarget::LinuxX86_64, "Tower-linux-x86_64"),
        (ExportTarget::WindowsX86_64, "Tower-windows-x86_64"),
        (
            ExportTarget::MacOsAarch64,
            "Tower-macos-aarch64/Tower.app/Contents/Resources",
        ),
        (ExportTarget::Web, "Tower-web"),
    ];
    let request = |profile| ExportRequest {
        directory: out.clone(),
        targets: targets.iter().map(|(target, _)| *target).collect(),
        profile,
        ..Default::default()
    };
    export(
        &project,
        &OpenScenes::default(),
        &stage(&root.join("templates")),
        &request(ExportProfile::default()),
    )
    .unwrap();
    for (target, folder) in targets {
        assert_eq!(
            fs::read_to_string(out.join(folder).join(LICENSES)).unwrap(),
            format!("notices of the {} asterune-player", target.key())
        );
    }
    fs::remove_dir_all(root).unwrap();
}

#[test]
fn shader_compiler_ships_beside_windows_client_only() {
    let root = scratch("shader-compiler");
    let project = game_project(&root.join("project"));
    let out = root.join("out");
    export(
        &project,
        &OpenScenes::default(),
        &stage(&root.join("templates")),
        &ExportRequest {
            directory: out.clone(),
            targets: vec![ExportTarget::LinuxX86_64, ExportTarget::WindowsX86_64],
            ..Default::default()
        },
    )
    .unwrap();
    let windows = out.join("Tower-windows-x86_64");
    assert!(windows.join("Tower.exe").is_file());
    assert_eq!(
        fs::read(windows.join("dxcompiler.dll")).unwrap(),
        b"compiler"
    );
    assert!(!out.join("Tower-linux-x86_64/dxcompiler.dll").exists());
    fs::remove_dir_all(root).unwrap();
}

#[test]
fn windows_template_without_shader_compiler_warns() {
    let root = scratch("shader-compiler-missing");
    let target = ExportTarget::WindowsX86_64;
    let player = stage_one(&root, target, PlayerProfile::Release);
    let caveats = || {
        Templates::locate_from(Some(&root), None, PlayerProfile::Release)
            .template(target)
            .unwrap()
            .caveats()
            .len()
    };
    assert_eq!(caveats(), 0);
    fs::remove_file(player.with_file_name("dxcompiler.dll")).unwrap();
    assert_eq!(caveats(), 1);
    fs::remove_dir_all(root).unwrap();
}

#[test]
fn template_without_notices_exports_engine_license_and_warns() {
    let root = scratch("licenses-missing");
    let project = StudioProject::create(root.join("project"), "Tower").unwrap();
    let target = ExportTarget::LinuxX86_64;
    let player = stage_one(&root.join("env"), target, PlayerProfile::Release);
    fs::remove_file(player.with_file_name(LICENSES)).unwrap();
    let templates = Templates::locate_from(Some(&root.join("env")), None, PlayerProfile::Release);
    assert_eq!(templates.template(target).unwrap().caveats().len(), 1);
    export(
        &project,
        &OpenScenes::default(),
        &templates,
        &ExportRequest {
            directory: root.join("out"),
            targets: vec![target],
            ..Default::default()
        },
    )
    .unwrap();
    let notices = fs::read_to_string(root.join("out/Tower-linux-x86_64").join(LICENSES)).unwrap();
    assert!(notices.contains("Copyright (c) 2024-2026 Asterune Labs"));
    fs::remove_dir_all(root).unwrap();
}

#[test]
fn client_export_ships_redist_beside_executable() {
    let root = scratch("redist");
    let project_dir = root.join("project");
    let project = StudioProject::create(&project_dir, "Tower").unwrap();
    let linux = project_dir.join("redist").join("linux-x86_64");
    fs::create_dir_all(linux.join("licenses")).unwrap();
    fs::write(linux.join("libsteam_api.so"), b"steam").unwrap();
    fs::write(linux.join("licenses").join("steam.txt"), b"terms").unwrap();
    let windows = project_dir.join("redist").join("windows-x86_64");
    fs::create_dir_all(&windows).unwrap();
    fs::write(windows.join("steam_api64.dll"), b"win").unwrap();
    let out = root.join("out");
    export(
        &project,
        &OpenScenes::default(),
        &stage(&root.join("templates")),
        &ExportRequest {
            directory: out.clone(),
            targets: vec![ExportTarget::LinuxX86_64, ExportTarget::MacOsAarch64],
            ..Default::default()
        },
    )
    .unwrap();
    let game = out.join("Tower-linux-x86_64");
    assert_eq!(fs::read(game.join("libsteam_api.so")).unwrap(), b"steam");
    assert_eq!(
        fs::read(game.join("licenses").join("steam.txt")).unwrap(),
        b"terms"
    );
    assert!(
        !game.join("steam_api64.dll").exists(),
        "another target's files stay out"
    );
    let mac = out
        .join("Tower-macos-aarch64")
        .join("Tower.app")
        .join("Contents")
        .join("MacOS");
    assert!(!mac.join("libsteam_api.so").exists());
    fs::remove_dir_all(root).unwrap();
}

#[test]
fn preflight_warns_native_modules_without_capability() {
    let root = scratch("native-cap");
    let project_dir = root.join("project");
    let project = StudioProject::create(&project_dir, "Tower").unwrap();
    let request = ExportRequest {
        directory: root.join("out"),
        targets: vec![ExportTarget::LinuxX86_64],
        ..Default::default()
    };
    let templates = stage(&root.join("templates"));
    let warned = |project: &StudioProject| {
        prepare(project, &OpenScenes::default(), &templates, &request)
            .unwrap()
            .preflight
            .warnings()
            .any(|finding| finding.code == "native-modules-not-allowed")
    };
    assert!(!warned(&project), "no native/ folder, no warning");
    fs::create_dir_all(project_dir.join("native").join("noise")).unwrap();
    fs::write(
        project_dir.join("native").join("noise").join("Cargo.toml"),
        "[package]\nname = \"noise\"\n",
    )
    .unwrap();
    assert!(warned(&StudioProject::open(&project_dir).unwrap()));
    fs::remove_dir_all(root).unwrap();
}

#[test]
fn server_export_excludes_client() {
    let root = scratch("server-export");
    let project_dir = root.join("project");
    let project = game_project(&project_dir);

    let assets = library::root(&project);
    fs::create_dir_all(assets.join("images")).unwrap();
    fs::write(assets.join("images/sign.png"), icon_png(8)).unwrap();

    let servers = stage_servers(&root.join("server-templates"));
    let clients = stage(&root.join("player-templates"));
    let server_profile = profiles::builtin()
        .into_iter()
        .find(|profile| profile.id == "dedicated-server-linux")
        .unwrap();
    let out = root.join("out");

    assert!(
        clients.get(ExportTarget::LinuxX86_64).is_some(),
        "the client templates are fine"
    );
    let wrong_directory = Templates::locate_from_product(
        Some(&root.join("player-templates")),
        None,
        PlayerProfile::Release,
        Product::DedicatedServer,
    );
    let refusal = wrong_directory.refusal(ExportTarget::LinuxX86_64);
    assert!(refusal.contains("server-templates"), "{refusal}");
    assert!(refusal.contains("asterune-server"), "{refusal}");

    let mislabelled = root.join("mislabelled");
    let dir = mislabelled.join(ExportTarget::LinuxX86_64.key());
    fs::create_dir_all(&dir).unwrap();
    let bytes = b"not really a server";
    fs::write(dir.join("asterune-server"), bytes).unwrap();
    let mut descriptor = TemplateDescriptor::of_this_engine_for(
        ExportTarget::LinuxX86_64,
        PlayerProfile::Release,
        Product::Client,
    );
    descriptor.sha256 = sha256_hex(bytes);
    fs::write(dir.join(TemplateDescriptor::FILE), descriptor.to_json()).unwrap();
    let liar = Templates::locate_from_product(
        Some(&mislabelled),
        None,
        PlayerProfile::Release,
        Product::DedicatedServer,
    );
    let refusal = liar.refusal(ExportTarget::LinuxX86_64);
    assert!(refusal.contains("template client"), "{refusal}");

    let outcome = export(
        &project,
        &OpenScenes::default(),
        &servers,
        &ExportRequest {
            directory: out.clone(),
            targets: vec![ExportTarget::LinuxX86_64],
            profile: server_profile.clone(),
            ..Default::default()
        },
    )
    .unwrap();
    assert!(outcome.skipped.is_empty(), "{:#?}", outcome.skipped);

    let product = out.join("Tower-linux-x86_64-server");
    assert!(product.join("Tower").is_file(), "no server binary");
    let dockerfile = fs::read_to_string(product.join("Dockerfile")).unwrap();
    assert!(dockerfile.contains("USER game"), "{dockerfile}");
    assert!(dockerfile.contains("/ready"), "{dockerfile}");
    assert!(dockerfile.contains("EXPOSE 27015/udp"), "{dockerfile}");
    assert!(
        dockerfile.contains(r#"ENTRYPOINT ["./Tower"]"#),
        "{dockerfile}"
    );
    assert!(product.join(".dockerignore").is_file());
    assert!(
        product.join(SERVER_GAME_FILE).is_file(),
        "the game did not travel"
    );

    assert!(
        !product.join(MANIFEST_FILE).exists(),
        "a server shipped a player manifest"
    );
    assert!(
        !product.join(content::ICON_FILE).exists(),
        "a server shipped an icon"
    );
    assert!(
        !product.join(GAME_FILE).exists(),
        "a server shipped the client's game file"
    );

    let shipped = asterune_server_core::profiles::read(&product).unwrap();
    assert!(shipped.default_profile().max_players > 0);

    assert!(
        !product.join(ASSETS_DIRECTORY).exists(),
        "a server shipped a picture"
    );

    assert!(
        report::report_path(
            &out,
            "Tower",
            ExportTarget::LinuxX86_64,
            Product::DedicatedServer
        )
        .is_file(),
        "the server's report is not beside it"
    );
    assert!(
        !report::report_path(&out, "Tower", ExportTarget::LinuxX86_64, Product::Client).exists(),
        "the server wrote a client's report"
    );

    let report = outcome
        .report(ExportTarget::LinuxX86_64)
        .expect("a build writes a report");
    assert_eq!(report.profile.product, Product::DedicatedServer);
    let stamp = report
        .content
        .assets
        .as_ref()
        .expect("a server build has assets");
    assert_eq!(stamp.partition, content::Partition::Server);
    assert!(
        stamp.excluded.iter().any(|id| id.ends_with("sign.png")),
        "{:?}",
        stamp.excluded
    );
    assert!(
        report.verify(&product).is_empty(),
        "{:?}",
        report.verify(&product)
    );

    let again = export(
        &project,
        &OpenScenes::default(),
        &servers,
        &ExportRequest {
            directory: root.join("out-again"),
            targets: vec![ExportTarget::LinuxX86_64],
            profile: server_profile.clone(),
            ..Default::default()
        },
    )
    .unwrap();
    assert_eq!(
        outcome
            .report(ExportTarget::LinuxX86_64)
            .map(|report| report.build_id.clone()),
        again
            .report(ExportTarget::LinuxX86_64)
            .map(|report| report.build_id.clone()),
        "two builds of the same server are two build ids"
    );

    let mut everything = server_profile.clone();
    everything.server_assets = profiles::ServerAssets::All;
    export(
        &project,
        &OpenScenes::default(),
        &servers,
        &ExportRequest {
            directory: root.join("out-all"),
            targets: vec![ExportTarget::LinuxX86_64],
            profile: everything,
            ..Default::default()
        },
    )
    .unwrap();
    assert!(
        root.join("out-all/Tower-linux-x86_64-server")
            .join(ASSETS_DIRECTORY)
            .join("images/sign.png")
            .is_file(),
        "serverAssets: all left the pictures behind anyway"
    );

    fs::remove_dir_all(root).unwrap();
}

#[test]
fn preflight_reports_problems_before_writing() {
    let root = scratch("preflight");
    let project_dir = root.join("project");
    let project = StudioProject::create(&project_dir, "Tower").unwrap();
    let templates = stage(&root.join("templates"));
    let out = root.join("out");

    let mut server = profiles::builtin()
        .into_iter()
        .find(|profile| profile.id == "dedicated-server-linux")
        .unwrap();
    server.signing = Some("nowhere".to_owned());
    let refusal = export(
        &project,
        &OpenScenes::default(),
        &templates,
        &ExportRequest {
            directory: out.clone(),
            targets: vec![ExportTarget::LinuxX86_64],
            profile: server,
            signing_missing: true,
            ..Default::default()
        },
    )
    .unwrap_err()
    .to_string();
    assert!(refusal.contains("nowhere"), "{refusal}");
    assert!(
        !out.exists(),
        "the export folder was created before the refusal"
    );

    let prepared = prepare(
        &project,
        &OpenScenes::default(),
        &templates,
        &ExportRequest {
            directory: out.clone(),
            targets: vec![ExportTarget::LinuxX86_64],
            ..Default::default()
        },
    )
    .unwrap();
    assert!(
        prepared.preflight.is_clear(),
        "{:#?}",
        prepared.preflight.findings
    );
    assert!(!out.exists(), "asking what is wrong created something");

    let prepared = prepare(
        &project,
        &OpenScenes::default(),
        &templates,
        &ExportRequest {
            directory: out.clone(),
            targets: vec![ExportTarget::LinuxX86_64],
            application: ApplicationSettings {
                id: Some("com example/tower".into()),
                ..Default::default()
            },
            ..Default::default()
        },
    )
    .unwrap();
    let bad = prepared
        .preflight
        .errors()
        .find(|finding| finding.code == "application-id-unsafe")
        .expect("an unsafe id is an error");
    assert!(bad.subject.contains(APPLICATION_FILE), "{}", bad.subject);
    assert!(!bad.repair.is_empty(), "a finding with no repair");

    let one = stage_one(
        &root.join("partial"),
        ExportTarget::LinuxX86_64,
        PlayerProfile::Release,
    );
    let _ = one;
    let partial = Templates::locate_from(Some(&root.join("partial")), None, PlayerProfile::Release);
    let outcome = export(
        &project,
        &OpenScenes::default(),
        &partial,
        &ExportRequest {
            directory: out.clone(),
            targets: vec![ExportTarget::LinuxX86_64, ExportTarget::WindowsX86_64],
            ..Default::default()
        },
    )
    .unwrap();
    assert_eq!(outcome.written.len(), 1);
    assert_eq!(outcome.skipped.len(), 1);
    assert!(
        outcome
            .warnings
            .iter()
            .any(|finding| finding.code == "template-missing"),
        "{:#?}",
        outcome.warnings
    );
    fs::remove_dir_all(root).unwrap();
}

#[test]
fn used_cooking_ships_referenced_assets() {
    let root = scratch("cooking");
    let project_dir = root.join("project");
    let mut project = StudioProject::create(&project_dir, "Tower").unwrap();
    let assets = library::root(&project);
    fs::create_dir_all(assets.join("images")).unwrap();
    fs::write(assets.join("images").join("used.png"), icon_png(8)).unwrap();
    fs::write(assets.join("images").join("spare.png"), icon_png(8)).unwrap();
    let part = project
        .document_mut()
        .insert_instance(ClassId::Object, None)
        .unwrap();
    let decal = project
        .document_mut()
        .insert_instance(ClassId::Decal, Some(part))
        .unwrap();
    project
        .document_mut()
        .set_reflected_property(
            decal,
            "Texture",
            Variant::ContentId("asset://images/used.png".into()),
        )
        .unwrap();

    let templates = stage(&root.join("templates"));
    let out = root.join("out");
    let mut profile = ExportProfile::ad_hoc();
    profile.cooking = Cooking::Used;
    let outcome = export(
        &project,
        &OpenScenes::default(),
        &templates,
        &ExportRequest {
            directory: out.clone(),
            targets: vec![ExportTarget::LinuxX86_64],
            profile,
            ..Default::default()
        },
    )
    .unwrap();
    let product = out.join("Tower-linux-x86_64");
    assert!(
        product
            .join("assets")
            .join("images")
            .join("used.png")
            .is_file()
    );
    assert!(
        !product
            .join("assets")
            .join("images")
            .join("spare.png")
            .exists()
    );

    let report = outcome.report(ExportTarget::LinuxX86_64).unwrap();
    let stamp = report.content.assets.as_ref().unwrap();
    assert_eq!(stamp.cooking, Cooking::Used);
    assert_eq!(stamp.included, 1);
    assert_eq!(stamp.excluded, vec!["asset://images/spare.png"]);
    assert!(
        outcome
            .warnings
            .iter()
            .any(|finding| finding.code == "assets-excluded"),
        "nothing said an asset was left out: {:#?}",
        outcome.warnings
    );

    let outcome = export(
        &project,
        &OpenScenes::default(),
        &templates,
        &ExportRequest {
            directory: root.join("all"),
            targets: vec![ExportTarget::LinuxX86_64],
            ..Default::default()
        },
    )
    .unwrap();
    let product = root.join("all").join("Tower-linux-x86_64");
    assert!(
        product
            .join("assets")
            .join("images")
            .join("spare.png")
            .is_file()
    );
    let stamp = outcome
        .report(ExportTarget::LinuxX86_64)
        .unwrap()
        .content
        .assets
        .clone()
        .unwrap();
    assert_eq!(stamp.cooking, Cooking::All);
    assert!(stamp.excluded.is_empty());
    assert_ne!(stamp.sha256, report.content.assets.as_ref().unwrap().sha256);
    fs::remove_dir_all(root).unwrap();
}

#[test]
fn baked_materials_replace_sources_on_export() {
    let root = scratch("baked-materials");
    let mut project = StudioProject::create(root.join("project"), "Quarry").unwrap();
    let assets = library::root(&project);
    fs::create_dir_all(assets.join("Images/Bakes/Rock")).unwrap();
    fs::write(assets.join("Images/Bakes/Rock/Color.png"), icon_png(8)).unwrap();
    let mut bake = asterune_bake::Bake::material("World/main/Rock");
    bake.outputs = vec![asterune_bake::Output {
        map: "Color".into(),
        file: "asset://Images/Bakes/Rock/Color.png".into(),
    }];
    fs::create_dir_all(assets.join("Bakes")).unwrap();
    fs::write(assets.join("Bakes/Rock.bake"), bake.to_bytes()).unwrap();
    let document = project.document_mut();
    let rock = document
        .insert_object(asterune_game_core::instance::object::Recipe::Block, None)
        .unwrap();
    document
        .set_reflected_property(rock, "Name", Variant::String("Rock".into()))
        .unwrap();
    document
        .set_reflected_property(
            rock,
            "Renderable.MaterialVariant",
            Variant::String("Lava".into()),
        )
        .unwrap();
    project.save().unwrap();

    let templates = stage(&root.join("templates"));
    let shipped = |dir: &str, materials: MaterialDetail| {
        let mut profile = ExportProfile::ad_hoc();
        profile.cooking = Cooking::Used;
        profile.materials = materials;
        export(
            &project,
            &OpenScenes::default(),
            &templates,
            &ExportRequest {
                directory: root.join(dir),
                targets: vec![ExportTarget::LinuxX86_64],
                profile,
                ..Default::default()
            },
        )
        .unwrap();
        let product = root.join(dir).join("Quarry-linux-x86_64");
        let bytes = fs::read(product.join(GAME_FILE)).unwrap();
        let arena = serialize::load_astx(
            &asterune_game_core::game::load_bundle(&bytes)
                .unwrap()
                .start()
                .astx,
        )
        .unwrap();
        let look = arena
            .iter()
            .find(|node| node.name == "Rock")
            .and_then(|node| arena.object(node.id))
            .and_then(|object| object.renderable.clone())
            .expect("the rock ships");
        let image = product.join("assets/Images/Bakes/Rock/Color.png").is_file();
        (look, image)
    };

    let (look, image) = shipped("full", MaterialDetail::Full);
    assert_eq!(look.material_variant(), "Lava", "as authored");
    assert!(
        !image,
        "nothing names the bake's picture: used cooking leaves it"
    );

    let (look, image) = shipped("baked", MaterialDetail::Baked);
    assert_eq!(look.material_variant(), "", "the variant is baked away");
    let color = look
        .surface
        .as_ref()
        .map(|surface| surface.color_map.clone());
    assert_eq!(
        color.as_deref(),
        Some("asset://Images/Bakes/Rock/Color.png")
    );
    assert_eq!(
        &look.color[..3],
        &[1.0, 1.0, 1.0],
        "the picture carries the colour"
    );
    assert!(image, "the baked picture ships with the game");

    let saved = StudioProject::open(project.root()).unwrap();
    let kept = saved
        .document()
        .arena()
        .iter()
        .find(|node| node.name == "Rock")
        .and_then(|node| saved.document().arena().object(node.id))
        .and_then(|object| object.renderable.clone())
        .unwrap();
    assert_eq!(
        kept.material_variant(),
        "Lava",
        "the project keeps its material"
    );
    fs::remove_dir_all(root).unwrap();
}

#[cfg(unix)]
#[test]
fn failed_signing_preserves_previous_build() {
    let root = scratch("signing");
    let project_dir = root.join("project");
    let project = StudioProject::create(&project_dir, "Tower").unwrap();
    let templates = stage(&root.join("templates"));
    let out = root.join("out");
    let step = |command: &str| profiles::SigningStep {
        label: Some(command.to_owned()),
        command: command.to_owned(),
        arguments: vec!["${artifact}".into()],
        requires: Vec::new(),
        timeout_seconds: Some(30),
        required: true,
    };
    let request = |signing: profiles::SigningEntry| ExportRequest {
        directory: out.clone(),
        targets: vec![ExportTarget::LinuxX86_64],
        signing: Some(signing),
        ..Default::default()
    };

    let outcome = export(
        &project,
        &OpenScenes::default(),
        &templates,
        &request(profiles::SigningEntry {
            label: None,
            steps: vec![step("true")],
        }),
    )
    .unwrap();
    let product = out.join("Tower-linux-x86_64");
    assert!(product.join("Tower").is_file());
    let report = outcome.report(ExportTarget::LinuxX86_64).unwrap();
    assert_eq!(report.signing.len(), 1);
    assert_eq!(report.signing[0].status, report::SigningStatus::Signed);
    assert!(
        report.signing[0].arguments[0].ends_with("Tower"),
        "{:?}",
        report.signing[0].arguments
    );
    fs::write(product.join("proof.txt"), b"the build that was there").unwrap();

    let refusal = export(
        &project,
        &OpenScenes::default(),
        &templates,
        &request(profiles::SigningEntry {
            label: None,
            steps: vec![step("false")],
        }),
    )
    .unwrap_err()
    .to_string();
    assert!(refusal.contains("Signing step"), "{refusal}");
    assert!(
        product.join("proof.txt").is_file(),
        "the previous build was replaced by one that failed to sign"
    );
    assert!(
        !out.read_dir().unwrap().any(|entry| {
            entry
                .unwrap()
                .file_name()
                .to_string_lossy()
                .contains(".staging-")
        }),
        "the staging directory was left behind"
    );
    fs::remove_dir_all(root).unwrap();
}

#[test]
fn scene_exports_for_available_targets() {
    let root = scratch("place");
    let project_dir = root.join("project");
    let mut project = StudioProject::create(&project_dir, "Cold: Storage").unwrap();
    let assets = library::root(&project);
    fs::create_dir_all(assets.join("images")).unwrap();
    fs::write(assets.join("images").join("logo.png"), b"png").unwrap();
    let topbar = {
        let arena = project.document().arena();
        let mut at = project.document().root();
        for name in ["EngineUI", "CoreScripts", "TopbarController"] {
            at = arena.find_first_child(at, name, false).unwrap();
        }
        at
    };
    project
        .document_mut()
        .set_script_property(
            topbar,
            crate::ScriptProperty::Source("return 'mine'".into()),
        )
        .unwrap();
    let templates = stage(&root.join("templates"));
    let out = root.join("out");
    let outcome = export(
        &project,
        &OpenScenes::default(),
        &templates,
        &ExportRequest {
            directory: out.clone(),
            targets: ExportTarget::ALL.to_vec(),
            name: None,
            application: Default::default(),
            ..Default::default()
        },
    )
    .unwrap();
    assert_eq!(outcome.name, "Cold Storage");
    assert!(outcome.skipped.is_empty(), "{:?}", outcome.skipped);

    let windows = out.join("Cold Storage-windows-x86_64");
    assert!(windows.join("Cold Storage.exe").is_file());
    assert!(windows.join(GAME_FILE).is_file());
    assert!(
        windows
            .join(ASSETS_DIRECTORY)
            .join("images")
            .join("logo.png")
            .is_file()
    );
    let manifest = PlayerManifest::read(&windows.join(MANIFEST_FILE)).unwrap();
    assert_eq!(
        manifest.name, "Cold: Storage",
        "the title keeps its colon; only the file name lost it"
    );
    assert_eq!(manifest.game, GAME_FILE);
    assert_eq!(manifest.assets.as_deref(), Some(ASSETS_DIRECTORY));
    assert_eq!(
        fs::read(windows.join("Cold Storage.exe")).unwrap(),
        template_bytes(ExportTarget::WindowsX86_64),
        "a development build's player is the template's"
    );

    let linux = out.join("Cold Storage-linux-x86_64");
    assert!(linux.join("Cold Storage").is_file());
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        assert_eq!(
            fs::metadata(linux.join("Cold Storage"))
                .unwrap()
                .permissions()
                .mode()
                & 0o111,
            0o111
        );
    }

    let app = out
        .join("Cold Storage-macos-aarch64")
        .join("Cold Storage.app");
    assert_eq!(
        outcome
            .written
            .iter()
            .find(|(target, _)| *target == ExportTarget::MacOsAarch64)
            .unwrap()
            .1,
        app
    );
    assert!(
        app.join("Contents")
            .join("MacOS")
            .join("Cold Storage")
            .is_file()
    );
    assert!(
        app.join("Contents")
            .join("Resources")
            .join(GAME_FILE)
            .is_file()
    );
    assert!(
        app.join("Contents")
            .join("Resources")
            .join(MANIFEST_FILE)
            .is_file()
    );
    let plist = fs::read_to_string(app.join("Contents").join("Info.plist")).unwrap();
    assert!(plist.contains("<string>Cold Storage</string>"));
    assert!(plist.contains("<string>game.cold-storage."), "{plist}");
    assert!(
        !plist.contains("asterune"),
        "Asterune is in the game's bundle: {plist}"
    );

    let bundle =
        asterune_game_core::game::load_bundle(&fs::read(windows.join(GAME_FILE)).unwrap()).unwrap();
    let arena = serialize::load_astx(&bundle.start().astx).unwrap();
    assert!(arena.iter().any(|node| node.name == "TopbarController"));
    assert!(!arena.iter().any(|node| node.name == "ChatController"));
    assert!(!arena.iter().any(|node| node.name == "GameUI"));
    assert!(arena.iter().any(|node| node.class == ClassId::World));

    fs::write(windows.join("stale.txt"), b"old").unwrap();
    export(
        &project,
        &OpenScenes::default(),
        &templates,
        &ExportRequest {
            directory: out.clone(),
            targets: vec![ExportTarget::WindowsX86_64],
            name: Some("Cold Storage".into()),
            application: Default::default(),
            ..Default::default()
        },
    )
    .unwrap();
    assert!(!windows.join("stale.txt").exists());
    fs::remove_dir_all(root).unwrap();
}

#[test]
fn exported_game_identity() {
    let root = scratch("identity");
    let templates = stage(&root.join("templates"));
    let out = root.join("out");

    let plain = StudioProject::create(root.join("plain"), "Tower Defense").unwrap();
    export(
        &plain,
        &OpenScenes::default(),
        &templates,
        &ExportRequest {
            directory: out.clone(),
            targets: vec![ExportTarget::LinuxX86_64],
            name: None,
            application: Default::default(),
            ..Default::default()
        },
    )
    .unwrap();
    let manifest =
        PlayerManifest::read(&out.join("Tower Defense-linux-x86_64").join(MANIFEST_FILE)).unwrap();
    let application = manifest.application();
    assert!(
        application
            .application_id
            .starts_with("game.tower-defense."),
        "{}",
        application.application_id
    );
    assert!(root.join("plain").join(APPLICATION_FILE).is_file());
    assert_eq!(application.display_name, "Tower Defense");
    assert!(!application.is_asterune_client());
    assert!(
        !manifest.local_profile,
        "a standalone game keeps no profile unless asked"
    );
    assert!(
        !manifest.local_storage,
        "and keeps no saves unless asked: a game with no storage is told so, \
             rather than handed one that forgets everything when it quits"
    );

    let mut renamed = StudioProject::open(root.join("plain")).unwrap();
    renamed.manifest_mut().name = "Tower Arena".into();
    renamed.write_manifest().unwrap();
    export(
        &renamed,
        &OpenScenes::default(),
        &templates,
        &ExportRequest {
            directory: out.clone(),
            targets: vec![ExportTarget::LinuxX86_64],
            name: None,
            application: Default::default(),
            ..Default::default()
        },
    )
    .unwrap();
    let after =
        PlayerManifest::read(&out.join("Tower Arena-linux-x86_64").join(MANIFEST_FILE)).unwrap();
    assert_eq!(
        after.application().application_id,
        application.application_id
    );
    assert_eq!(
        after.application().display_name,
        "Tower Arena",
        "the name it shows still follows the title"
    );

    let other = StudioProject::create(root.join("other"), "Cold Storage").unwrap();
    export(
        &other,
        &OpenScenes::default(),
        &templates,
        &ExportRequest {
            directory: out.clone(),
            targets: vec![ExportTarget::LinuxX86_64],
            name: None,
            application: Default::default(),
            ..Default::default()
        },
    )
    .unwrap();
    let second =
        PlayerManifest::read(&out.join("Cold Storage-linux-x86_64").join(MANIFEST_FILE)).unwrap();
    assert_ne!(
        second.application().application_id,
        application.application_id
    );

    let named = crate::ApplicationSettings {
        id: Some("com.example.tower".into()),
        display_name: Some("Tower!".into()),
        version: Some("2.3.1".into()),
        vendor: Some("Example & Co".into()),
        icon: None,
        local_profile: true,
        local_storage: true,
        vr: VrSupport::Required,
        console: asterune_core_types::console_access::ConsoleAccess::Off,
        verbose_log: true,
        ..Default::default()
    };
    export(
        &plain,
        &OpenScenes::default(),
        &templates,
        &ExportRequest {
            directory: out.clone(),
            targets: vec![ExportTarget::LinuxX86_64, ExportTarget::MacOsAarch64],
            name: None,
            application: named,
            ..Default::default()
        },
    )
    .unwrap();
    let manifest =
        PlayerManifest::read(&out.join("Tower Defense-linux-x86_64").join(MANIFEST_FILE)).unwrap();
    let application = manifest.application();
    assert_eq!(application.application_id, "com.example.tower");
    assert_eq!(application.display_name, "Tower!");
    assert_eq!(application.version, "2.3.1");
    assert_eq!(application.vendor.as_deref(), Some("Example & Co"));
    assert!(manifest.local_profile);
    assert!(
        manifest.local_storage,
        "a game that asked to keep its saves here says so in its manifest"
    );
    assert_eq!(
        manifest.vr,
        VrSupport::Required,
        "a VR-only game's player starts in the headset"
    );
    assert_eq!(
        manifest.console,
        asterune_core_types::console_access::ConsoleAccess::Off,
        "the game's console choice travels with it"
    );
    assert_eq!(
        manifest.log.as_deref(),
        Some(asterune_player_meta::player::VERBOSE_LOG),
        "a test build's verbose log travels with it"
    );
    let plist = fs::read_to_string(
        out.join("Tower Defense-macos-aarch64")
            .join("Tower Defense.app")
            .join("Contents")
            .join("Info.plist"),
    )
    .unwrap();
    assert!(
        plist.contains("<string>com.example.tower</string>"),
        "{plist}"
    );
    assert!(
        plist.contains("<key>CFBundleShortVersionString</key>\n\t<string>2.3.1</string>"),
        "{plist}"
    );
    assert!(
        plist.contains("Example &amp; Co"),
        "the vendor is escaped into the copyright: {plist}"
    );
    fs::remove_dir_all(root).unwrap();
}

#[test]
fn requested_target_missing_fails() {
    let mut outcome = ExportOutcome {
        name: "Tower".into(),
        ..ExportOutcome::default()
    };
    outcome.written.push((
        ExportTarget::LinuxX86_64,
        PathBuf::from("/out/Tower-linux-x86_64"),
    ));
    outcome
        .skipped
        .push((ExportTarget::MacOsAarch64, "no template".into()));

    let refusal = partial_refusal(&outcome, true, false).expect("a named target was not written");
    assert!(refusal.contains("macos-aarch64"), "{refusal}");
    assert!(
        refusal.contains("--allow-partial"),
        "it says how to ask for the other behaviour: {refusal}"
    );
    assert_eq!(partial_refusal(&outcome, true, true), None);
    assert_eq!(partial_refusal(&outcome, false, false), None);
    outcome.skipped.clear();
    assert_eq!(partial_refusal(&outcome, true, false), None);
}

#[test]
fn missing_template_skipped_with_report() {
    let root = scratch("missing");
    let project = StudioProject::create(root.join("project"), "Solo").unwrap();
    let templates_root = root.join("templates");
    for target in ExportTarget::ALL
        .into_iter()
        .filter(|target| *target != ExportTarget::MacOsAarch64)
    {
        stage_one(&templates_root, target, PlayerProfile::Release);
    }
    let templates = Templates::locate_from(Some(&templates_root), None, PlayerProfile::Release);
    let outcome = export(
        &project,
        &OpenScenes::default(),
        &templates,
        &ExportRequest {
            directory: root.join("out"),
            targets: ExportTarget::ALL.to_vec(),
            name: None,
            application: Default::default(),
            ..Default::default()
        },
    )
    .unwrap();
    assert_eq!(outcome.written.len(), 4);
    assert_eq!(outcome.skipped.len(), 1);
    assert_eq!(outcome.skipped[0].0, ExportTarget::MacOsAarch64);
    assert!(
        outcome.skipped[0]
            .1
            .contains("player-templates/macos-aarch64/asterune-player")
    );
    let lines = describe(&outcome);
    assert!(
        lines
            .iter()
            .any(|line| line.starts_with("Not exported for macOS Apple silicon"))
    );

    let error = export(
        &project,
        &OpenScenes::default(),
        &Templates::default(),
        &ExportRequest {
            directory: root.join("out"),
            targets: vec![ExportTarget::LinuxX86_64],
            name: None,
            application: Default::default(),
            ..Default::default()
        },
    )
    .unwrap_err()
    .to_string();
    assert!(error.contains("Export produced no output"), "{error}");
    assert!(error.contains("Linux 64-bit:"), "{error}");
    fs::remove_dir_all(root).unwrap();
}

#[test]
fn failed_build_preserves_previous_export() {
    let root = scratch("transactional");
    let project = StudioProject::create(root.join("project"), "Tower").unwrap();
    let templates_root = root.join("templates");
    let templates = stage(&templates_root);
    let out = root.join("out");
    let request = |targets: Vec<ExportTarget>| ExportRequest {
        directory: out.clone(),
        targets,
        name: None,
        application: Default::default(),
        ..Default::default()
    };

    export(
        &project,
        &OpenScenes::default(),
        &templates,
        &request(vec![ExportTarget::LinuxX86_64]),
    )
    .unwrap();
    let product = out.join("Tower-linux-x86_64");
    let before = tree(&product);
    assert!(before.contains_key(Path::new("Tower")));

    let target = ExportTarget::LinuxX86_64;
    let template = templates_root
        .join(target.key())
        .join(target.player_binary());
    fs::write(&template, b"").unwrap();
    let mut descriptor = TemplateDescriptor::of_this_engine(target, PlayerProfile::Release);
    descriptor.sha256 = sha256_hex(b"");
    fs::write(
        templates_root
            .join(target.key())
            .join(TemplateDescriptor::FILE),
        descriptor.to_json(),
    )
    .unwrap();
    let templates = Templates::locate_from(Some(&templates_root), None, PlayerProfile::Release);
    let reason = reason_for(export(
        &project,
        &OpenScenes::default(),
        &templates,
        &request(vec![ExportTarget::LinuxX86_64]),
    ));
    assert_eq!(
        reason, "Linux 64-bit: Empty file written: Tower",
        "{reason}"
    );
    assert_eq!(
        tree(&product),
        before,
        "a refused build disturbed the previous export"
    );

    fs::remove_file(&template).unwrap();
    let templates = Templates::locate_from(Some(&templates_root), None, PlayerProfile::Release);
    let reason = reason_for(export(
        &project,
        &OpenScenes::default(),
        &templates,
        &request(vec![ExportTarget::LinuxX86_64]),
    ));
    assert!(reason.contains("player"), "{reason}");
    assert_eq!(
        tree(&product),
        before,
        "the previous export was disturbed by a failed build"
    );
    let leftovers: Vec<String> = fs::read_dir(&out)
        .unwrap()
        .filter_map(|entry| entry.ok())
        .map(|entry| entry.file_name().to_string_lossy().into_owned())
        .filter(|name| name.starts_with('.'))
        .collect();
    assert!(leftovers.is_empty(), "staging left behind: {leftovers:?}");
    fs::remove_dir_all(root).unwrap();
}

#[test]
fn output_inside_assets_rejected() {
    let root = scratch("overlap");
    let project = StudioProject::create(root.join("project"), "Tower").unwrap();
    let assets = library::root(&project);
    fs::create_dir_all(&assets).unwrap();
    fs::write(assets.join("logo.png"), b"png").unwrap();
    let templates = stage(&root.join("templates"));

    for inside in [
        assets.join("builds"),
        assets.join("deep").join("..").join("builds"),
        root.join("project")
            .join("missing")
            .join("..")
            .join("assets")
            .join("build"),
        assets.join(".").join("builds"),
    ] {
        let error = export(
            &project,
            &OpenScenes::default(),
            &templates,
            &ExportRequest {
                directory: inside.clone(),
                targets: vec![ExportTarget::LinuxX86_64],
                name: None,
                application: Default::default(),
                ..Default::default()
            },
        )
        .unwrap_err()
        .to_string();
        assert!(
            error.contains("outside Assets") && error.contains("copy the output into itself"),
            "{inside:?}: {error}"
        );
        assert!(
            !assets.join("builds").exists(),
            "the output directory was created anyway"
        );
        assert!(
            !assets.join("build").exists(),
            "the output directory was created anyway"
        );
    }

    let error = export(
        &project,
        &OpenScenes::default(),
        &templates,
        &ExportRequest {
            directory: root.join("project"),
            targets: vec![ExportTarget::LinuxX86_64],
            name: None,
            application: Default::default(),
            ..Default::default()
        },
    )
    .unwrap_err()
    .to_string();
    assert!(
        error.contains("would also replace the Assets folder"),
        "{error}"
    );
    fs::remove_dir_all(root).unwrap();
}

#[test]
#[cfg(unix)]
fn asset_symlink_rejected() {
    let root = scratch("symlink");
    let project = StudioProject::create(root.join("project"), "Tower").unwrap();
    let assets = library::root(&project);
    fs::create_dir_all(assets.join("images")).unwrap();
    fs::write(root.join("elsewhere.png"), b"png").unwrap();
    std::os::unix::fs::symlink(
        root.join("elsewhere.png"),
        assets.join("images").join("logo.png"),
    )
    .unwrap();
    let templates = stage(&root.join("templates"));
    let out = root.join("out");
    let error = export(
        &project,
        &OpenScenes::default(),
        &templates,
        &ExportRequest {
            directory: out.clone(),
            targets: vec![ExportTarget::LinuxX86_64],
            name: None,
            application: Default::default(),
            ..Default::default()
        },
    )
    .unwrap_err()
    .to_string();
    assert!(error.contains("symlink"), "{error}");
    assert!(error.contains("logo.png"), "the link is named: {error}");
    assert!(!out.join("Tower-linux-x86_64").exists());
    fs::remove_dir_all(root).unwrap();
}

#[test]
fn interrupted_promotion_recovered() {
    let root = scratch("recover");
    let project = StudioProject::create(root.join("project"), "Tower").unwrap();
    let templates = stage(&root.join("templates"));
    let out = root.join("out");
    let request = |targets: Vec<ExportTarget>| ExportRequest {
        directory: out.clone(),
        targets,
        name: None,
        application: Default::default(),
        ..Default::default()
    };
    export(
        &project,
        &OpenScenes::default(),
        &templates,
        &request(vec![ExportTarget::LinuxX86_64]),
    )
    .unwrap();
    let product = out.join("Tower-linux-x86_64");
    let before = tree(&product);
    fs::write(product.join("proof.txt"), b"the build that was there").unwrap();

    let backup = out.join(".Tower-linux-x86_64.backup-9999-dead");
    fs::rename(&product, &backup).unwrap();
    assert!(!product.exists());

    export(
        &project,
        &OpenScenes::default(),
        &templates,
        &request(vec![ExportTarget::LinuxX86_64]),
    )
    .unwrap();
    assert!(
        product.is_dir(),
        "the export did not run after the recovery"
    );
    assert!(
        !backup.exists(),
        "the abandoned build is still hidden beside the product"
    );
    assert!(
        !product.join("proof.txt").exists(),
        "the recovered build was not replaced by this export"
    );
    assert_eq!(tree(&product), before);

    let other = out.join(".Tower-linux-x86_64.backup-1-beef");
    fs::create_dir_all(&other).unwrap();
    export(
        &project,
        &OpenScenes::default(),
        &templates,
        &request(vec![ExportTarget::LinuxX86_64]),
    )
    .unwrap();
    assert!(other.is_dir(), "another export's backup was taken");
    fs::remove_dir_all(root).unwrap();
}

#[test]
#[cfg(unix)]
fn symlinked_assets_directory_rejected() {
    let root = scratch("symlink-root");
    let project = StudioProject::create(root.join("project"), "Tower").unwrap();
    let assets = library::root(&project);
    let elsewhere = root.join("elsewhere");
    fs::create_dir_all(&elsewhere).unwrap();
    fs::write(elsewhere.join("logo.png"), b"png").unwrap();
    if let Some(parent) = assets.parent() {
        fs::create_dir_all(parent).unwrap();
    }
    let _ = fs::remove_dir_all(&assets);
    std::os::unix::fs::symlink(&elsewhere, &assets).unwrap();
    assert!(
        assets.is_dir(),
        "the link reads as a directory, which is the trap"
    );
    let templates = stage(&root.join("templates"));
    let out = root.join("out");
    let error = export(
        &project,
        &OpenScenes::default(),
        &templates,
        &ExportRequest {
            directory: out.clone(),
            targets: vec![ExportTarget::LinuxX86_64],
            name: None,
            application: Default::default(),
            ..Default::default()
        },
    )
    .unwrap_err()
    .to_string();
    assert!(error.contains("symlink"), "{error}");
    assert!(!out.join("Tower-linux-x86_64").exists());
    fs::remove_dir_all(root).unwrap();
}

fn reason_for(outcome: Result<ExportOutcome>) -> String {
    match outcome {
        Ok(outcome) => outcome
            .skipped
            .first()
            .map(|(_, reason)| reason.clone())
            .unwrap_or_default(),
        Err(error) => {
            let text = format!("{error:#}");
            text.split_once(": ")
                .map(|(_, rest)| rest.to_owned())
                .unwrap_or(text)
        }
    }
}

fn tree(root: &Path) -> std::collections::BTreeMap<PathBuf, Vec<u8>> {
    let mut found = std::collections::BTreeMap::new();
    let mut stack = vec![root.to_path_buf()];
    while let Some(directory) = stack.pop() {
        let Ok(entries) = fs::read_dir(&directory) else {
            continue;
        };
        for entry in entries.flatten() {
            let path = entry.path();
            if path.is_dir() {
                stack.push(path);
            } else if let Ok(bytes) = fs::read(&path) {
                found.insert(path.strip_prefix(root).unwrap().to_path_buf(), bytes);
            }
        }
    }
    found
}

fn stage_preset(root: &Path, target: ExportTarget, preset: asterune_build::Preset) {
    let dir = if preset == asterune_build::Preset::Full {
        root.join(target.key())
    } else {
        root.join(target.key()).join(preset.id())
    };
    fs::create_dir_all(&dir).unwrap();
    let mut bytes = format!("asterune-player {} for {}", preset.id(), target.key()).into_bytes();
    bytes.extend_from_slice(&asterune_volume::keyslot::EMPTY);
    fs::write(dir.join(target.template_binary(Product::Client)), &bytes).unwrap();
    let mut descriptor = TemplateDescriptor::of_this_engine(target, PlayerProfile::Release);
    descriptor.sha256 = sha256_hex(&bytes);
    descriptor.preset = preset.id().to_owned();
    descriptor.modules = asterune_build::templates::modules(preset)
        .iter()
        .map(|module| module.id().to_owned())
        .collect();
    fs::write(dir.join(TemplateDescriptor::FILE), descriptor.to_json()).unwrap();
}

#[test]
fn astra_export_selects_matching_composition_template() {
    use asterune_build::{Module, Preset, Runtime};
    let root = asterune_testkit::scratch_path("export-fitted-templates");
    let target = ExportTarget::LinuxX86_64;
    stage_preset(&root, target, Preset::Full);
    stage_preset(&root, target, Preset::Basic3d);
    let found = Templates::locate_from(Some(&root), None, PlayerProfile::Release);
    let preset_of = |runtime: &Runtime| {
        let fitted = found.fitted(Some(runtime));
        let template = fitted.template(target).unwrap().clone();
        (template.descriptor.preset.clone(), template)
    };

    let (preset, template) = preset_of(&Runtime::astra(Preset::Basic3d));
    assert_eq!(preset, "basic-3d");
    assert!(template.is_usable() && template.unused_note().is_none());
    assert!(
        template
            .player
            .starts_with(root.join(target.key()).join("basic-3d"))
    );

    let (preset, template) = preset_of(&Runtime::astra(Preset::Standard3d));
    assert_eq!(preset, "full");
    let note = template.unused_note().unwrap();
    assert!(
        note.contains("render-gi") && !note.contains("render-shadows"),
        "{note}"
    );

    let rust = Runtime::rust(Preset::Basic3d, "game");
    let native = found.fitted(Some(&rust));
    for target in ExportTarget::ALL {
        let template = native.template(target).unwrap();
        assert_eq!(template.source, TemplateSource::NativeBuild);
        assert_eq!(
            template.is_usable(),
            ExportTarget::host() == Some(target),
            "{target:?}"
        );
    }
    assert_eq!(
        native.available(),
        ExportTarget::host().into_iter().collect::<Vec<_>>()
    );

    fs::remove_dir_all(&root).unwrap();
    stage_preset(&root, target, Preset::Basic3d);
    fs::rename(root.join(target.key()).join("basic-3d"), root.join("basic")).unwrap();
    fs::remove_dir_all(root.join(target.key())).unwrap();
    fs::rename(root.join("basic"), root.join(target.key())).unwrap();
    let found = Templates::locate_from(Some(&root), None, PlayerProfile::Release);
    let mut shadows = Runtime::astra(Preset::Basic3d);
    shadows.modules.add.push(Module::RenderShadows);
    let fitted = found.fitted(Some(&shadows));
    let problem = fitted.template(target).unwrap().problem.clone().unwrap();
    assert!(problem.contains("render-shadows"), "{problem}");
    assert!(fitted.get(target).is_none());
    fs::remove_dir_all(root).unwrap();
}

#[test]
fn web_export_reports_missing_video_only_when_required() {
    use asterune_build::{Module, Preset, Runtime};
    let root = scratch("export-web-modules");
    stage_preset(&root, ExportTarget::Web, Preset::Full);
    let path = root
        .join(ExportTarget::Web.key())
        .join(TemplateDescriptor::FILE);
    let mut descriptor = TemplateDescriptor::read(&path).unwrap();
    descriptor
        .modules
        .retain(|module| module != "video" && module != "xr");
    fs::write(&path, descriptor.to_json()).unwrap();
    let found = Templates::locate_from(Some(&root), None, PlayerProfile::Release);

    let mut game = Runtime::astra(Preset::Full);
    game.modules.remove.extend([Module::Video, Module::Xr]);
    let silent = found.fitted(Some(&game));
    let template = silent.template(ExportTarget::Web).unwrap();
    assert!(template.is_usable() && template.absent_note().is_none());

    game.modules.remove.clear();
    game.modules.add.push(Module::Video);
    let warned = found.fitted(Some(&game));
    let template = warned.template(ExportTarget::Web).unwrap();
    assert!(template.is_usable(), "{:?}", template.problem);
    assert!(template.absent_note().unwrap().contains("video"));
    fs::remove_dir_all(root).unwrap();
}

#[test]
fn rust_export_uses_game_executable() {
    let root = scratch("export-native-templates");
    let templates = stage(&root.join("templates"));
    let rust = asterune_build::Runtime::rust(asterune_build::Preset::Basic3d, "game");
    let fitted = templates.fitted(Some(&rust));
    for target in ExportTarget::ALL {
        let template = fitted.template(target).unwrap();
        assert_eq!(template.source, TemplateSource::NativeBuild);
        if ExportTarget::host() == Some(target) {
            assert!(template.is_usable(), "{:?}", template.problem);
            assert_eq!(template.descriptor.preset, "basic-3d");
        } else {
            if let Some(problem) = template.problem.as_deref() {
                assert!(
                    problem.contains("needs")
                        || problem.contains("from a Mac")
                        || problem.contains("rustup target add")
                        || target == ExportTarget::Web && problem.contains("not yet supported"),
                    "{problem}"
                );
            }
        }
    }
    let _ = fs::remove_dir_all(root);
}

#[test]
#[ignore = "builds the engine for a scaffolded game"]
fn rust_game_exports_end_to_end() {
    let Some(host) = ExportTarget::host() else {
        return;
    };
    let root = scratch("export-native");
    let mut project = StudioProject::create(root.join("game"), "Orbit").unwrap();
    crate::project::application::make_rust(project.root()).unwrap();
    crate::code::trust::trust(project.root()).unwrap();
    project = StudioProject::open(project.root()).unwrap();
    let templates = Templates::default();
    let out = root.join("out");
    let mut request = ExportRequest {
        directory: out.clone(),
        targets: vec![host],
        ..Default::default()
    };
    request.profile.player = PlayerProfile::Debug;
    request.profile.configuration = Configuration::Debug;
    request.profile.layout = profiles::Layout::Loose;
    export(&project, &OpenScenes::default(), &templates, &request).unwrap();
    let product = out.join(format!("Orbit-{}", host.key()));
    let manifest = PlayerManifest::read(&product.join(MANIFEST_FILE)).unwrap();
    let expected = asterune_build::native::code_id(
        &asterune_build::native::NativeProject::open(project.root()).unwrap(),
        asterune_build::native::Role::Offline,
    )
    .unwrap();
    assert_eq!(manifest.code_id.as_deref(), Some(expected.as_str()));
    let executable = product.join(
        host.template_binary(Product::Client)
            .replace("asterune-player", "Orbit"),
    );
    assert!(
        fs::read_dir(&product).unwrap().any(|entry| {
            entry
                .unwrap()
                .path()
                .file_stem()
                .is_some_and(|stem| stem == "Orbit")
        }),
        "the product holds the game's executable ({})",
        executable.display()
    );
    let notices = fs::read_to_string(product.join(LICENSES)).unwrap();
    assert!(notices.contains("- wgpu "), "the game's own dependencies");
    let _ = fs::remove_dir_all(root);
}

#[test]
fn export_records_script_hashes() {
    use asterune_core_types::capabilities::{Capability, script_hash};
    let root = scratch("capabilities");
    let templates = stage(&root.join("templates"));
    let out = root.join("out");
    let project = game_project(&root.join("game"));
    crate::project::application::set_fields(
        project.root(),
        &serde_json::json!({
            "capabilities": { "allow": { "clientHttp": true, "saves": false }, "allowedHosts": ["API.example.com"] },
            "rememberWindow": false,
        }),
    )
    .unwrap();
    let project = StudioProject::open(project.root()).unwrap();
    let mut request = ExportRequest {
        directory: out.clone(),
        targets: vec![ExportTarget::LinuxX86_64],
        ..Default::default()
    };
    request.profile.configuration = Configuration::Debug;
    export(&project, &OpenScenes::default(), &templates, &request).unwrap();
    let folder = fs::read_dir(&out)
        .unwrap()
        .map(|entry| entry.unwrap().path())
        .find(|path| path.join(MANIFEST_FILE).is_file())
        .expect("an exported client");
    let manifest = PlayerManifest::read(&folder.join(MANIFEST_FILE)).unwrap();
    let hashes = manifest
        .shipped_scripts
        .expect("an export lists its scripts");
    for source in ["print('lobby')", "print('arena')"] {
        assert!(
            hashes.contains(&script_hash(source.as_bytes())),
            "{source} is listed"
        );
    }
    assert!(manifest.capabilities.allows(Capability::ClientHttp));
    assert!(!manifest.capabilities.allows(Capability::Saves));
    assert!(manifest.capabilities.allows(Capability::Window));
    assert_eq!(manifest.capabilities.allowed_hosts, ["api.example.com"]);
    assert!(!manifest.remember_window);
    fs::remove_dir_all(root).unwrap();
}

#[test]
#[ignore = "runs cargo and needs its registry: cargo test -p asterune-studio-services -- --ignored export_ships_native"]
fn export_ships_native_modules_with_hashes() {
    use asterune_build::native::astra_modules;
    let Some(target) =
        asterune_core_types::natives::platform_key().and_then(ExportTarget::from_key)
    else {
        return;
    };
    let root = scratch("natives");
    let templates = stage(&root.join("templates"));
    let out = root.join("out");
    let project = game_project(&root.join("game"));
    astra_modules::create(project.root(), "noise").unwrap();
    let project = StudioProject::open(project.root()).unwrap();
    let request = ExportRequest {
        directory: out.clone(),
        targets: vec![target],
        ..Default::default()
    };
    export(&project, &OpenScenes::default(), &templates, &request).unwrap();
    let folder = fs::read_dir(&out)
        .unwrap()
        .map(|entry| entry.unwrap().path())
        .find(|path| path.join(MANIFEST_FILE).is_file())
        .expect("an exported client");
    let manifest = PlayerManifest::read(&folder.join(MANIFEST_FILE)).unwrap();
    let [native] = manifest.natives.as_slice() else {
        panic!("one native library: {:?}", manifest.natives);
    };
    assert_eq!(
        (native.name.as_str(), native.platform.as_str()),
        ("noise", target.key())
    );
    let shipped = fs::read(folder.join(&native.file)).unwrap();
    assert_eq!(sha256_hex(&shipped), native.sha256);
    let notices =
        fs::read_to_string(folder.join(&native.file).with_extension("licenses.txt")).unwrap();
    assert!(notices.contains("The Rust Project Contributors"));
    fs::remove_dir_all(root).unwrap();
}

fn sha256_hex(bytes: &[u8]) -> String {
    use sha2::Digest;
    sha2::Sha256::digest(bytes)
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect()
}

#[test]
#[ignore = "runs cargo and needs its registry: cargo test -p asterune-studio-services -- --ignored server_export_ships_native"]
fn server_export_ships_native_modules_list() {
    use asterune_build::native::astra_modules;
    if asterune_core_types::natives::platform_key() != Some("linux-x86_64") {
        return;
    }
    let root = scratch("server-natives");
    let project = game_project(&root.join("game"));
    astra_modules::create(project.root(), "noise").unwrap();
    let project = StudioProject::open(project.root()).unwrap();
    let profile = profiles::builtin()
        .into_iter()
        .find(|profile| profile.id == "dedicated-server-linux")
        .unwrap();
    let out = root.join("out");
    export(
        &project,
        &OpenScenes::default(),
        &stage_servers(&root.join("server-templates")),
        &ExportRequest {
            directory: out.clone(),
            targets: vec![ExportTarget::LinuxX86_64],
            profile,
            ..Default::default()
        },
    )
    .unwrap();
    let product = out.join("Tower-linux-x86_64-server");
    let list = asterune_core_types::natives::read_list(
        &product.join(asterune_core_types::natives::LIST_FILE),
    )
    .unwrap();
    let [native] = list.as_slice() else {
        panic!("one native library: {list:?}")
    };
    assert_eq!(
        (native.name.as_str(), native.platform.as_str()),
        ("noise", "linux-x86_64")
    );
    assert_eq!(
        sha256_hex(&fs::read(product.join(&native.file)).unwrap()),
        native.sha256
    );
    fs::remove_dir_all(root).unwrap();
}

#[test]
#[ignore = "runs cargo and needs its registry: cargo test -p asterune-studio-services -- --ignored playtest_server_loads"]
fn playtest_server_loads_built_native_modules() {
    use asterune_build::native::astra_modules;
    let root = scratch("server-playtest-natives");
    let project = game_project(&root.join("game"));
    astra_modules::create(project.root(), "noise").unwrap();
    let list =
        crate::project::native_modules::server_list(project.root()).expect("a list for the server");
    let (modules, errors) = asterune_server_core::load_native_list(&list);
    assert!(errors.is_empty(), "{errors:?}");
    assert_eq!(modules.names(), ["noise"]);
    fs::remove_dir_all(root).unwrap();
}

fn export_site(root: &Path, project: &StudioProject, request: ExportRequest) -> PathBuf {
    let templates = stage(&root.join("templates"));
    let request = ExportRequest {
        directory: root.join("out"),
        targets: vec![ExportTarget::Web],
        ..request
    };
    let outcome = export(project, &OpenScenes::default(), &templates, &request).unwrap();
    outcome.written[0].1.clone()
}

fn unpacked(path: &Path) -> Vec<u8> {
    let mut bytes = Vec::new();
    let packed = fs::File::open(path).unwrap();
    std::io::Read::read_to_end(&mut flate2::read::GzDecoder::new(packed), &mut bytes).unwrap();
    bytes
}

#[test]
fn web_export_bundles_game_volume() {
    let root = scratch("web");
    let project = StudioProject::create(root.join("project"), "Tom & <Jerry>").unwrap();
    let site = export_site(&root, &project, ExportRequest::default());

    let volume = asterune_volume::Volume::open(&site.join("game.astv"), None).unwrap();
    assert!(volume.contains(MANIFEST_FILE) && volume.contains(GAME_FILE));
    let player = unpacked(&site.join("player/asterune-player.wasm.gz"));
    assert_eq!(player, template_bytes(ExportTarget::Web));
    for file in WEB_PLAYER_FILES {
        let written = fs::read_to_string(site.join("player").join(file)).unwrap();
        assert_eq!(written, file);
    }
    let page = fs::read_to_string(site.join("index.html")).unwrap();
    assert!(page.contains("<title>Tom &amp; &lt;Jerry&gt;</title>"));
    assert!(!page.contains("{{"), "every blank is filled");
    fs::remove_dir_all(root).unwrap();
}

#[test]
fn sealed_web_export_opens_with_key_in_player() {
    let root = scratch("web-sealed");
    let project = StudioProject::create(root.join("project"), "Vault").unwrap();
    let profile = profiles::blank("sealed").configured(Configuration::Shipping);
    assert!(profile.sealed());
    let request = ExportRequest {
        profile,
        ..ExportRequest::default()
    };
    let site = export_site(&root, &project, request);

    let volume = site.join("game.astv");
    assert!(asterune_volume::Volume::open(&volume, None).is_err());
    let player = unpacked(&site.join("player/asterune-player.wasm.gz"));
    let (_, slot) = player.split_at(b"asterune-player for web".len());
    let filled = asterune_volume::keyslot::read(slot.try_into().unwrap());
    let key = filled.expect("the player has the key").key;
    assert!(asterune_volume::Volume::open(&volume, Some(&key)).is_ok());
    fs::remove_dir_all(root).unwrap();
}

#[test]
fn dedicated_server_has_no_web_template() {
    let root = scratch("web-server");
    let templates = stage_servers(&root);
    assert!(templates.template(ExportTarget::Web).is_none());
    assert!(templates.template(ExportTarget::LinuxX86_64).is_some());
    fs::remove_dir_all(root).unwrap();
}

#[test]
fn export_includes_only_visible_material_textures() {
    let root = scratch("materials-shown");
    let folder = root.join("project");
    crate::test_support::write_game(&folder, "Bricks", &["yard"]);
    let wall = r#"{
        "class": "Object",
        "components": { "@Geometry": {}, "@Renderable": { "Material": "Brick" } }
    }"#;
    fs::create_dir_all(folder.join("scenes/yard")).unwrap();
    fs::write(folder.join("scenes/yard/Wall.json"), wall).unwrap();
    let project = StudioProject::open(&folder).unwrap();
    let site = export_site(&root, &project, ExportRequest::default());

    let volume = asterune_volume::Volume::open(&site.join("game.astv"), None).unwrap();
    let pack = volume.read("materials/library.astmat").unwrap();
    let library = asterune_core_types::materials::pack::MaterialPack::parse(&pack)
        .unwrap()
        .manifest;
    let pictured = |name: &str| !library.find(name).unwrap().maps.is_empty();
    assert!(pictured("Brick"));
    assert!(!pictured("Marble"));
    fs::remove_dir_all(root).unwrap();
}

fn place_with_assets_module(root: &Path) -> Vec<(String, InstanceArena)> {
    use asterune_game_core::layout::assets_module;
    let library = library::root_of(root);
    for picture in ["Brick", "Logo", "Spare", "icons/Star", "rank_1"] {
        let file = library.join(format!("Images/{picture}.png"));
        fs::create_dir_all(file.parent().unwrap()).unwrap();
        fs::write(file, icon_png(8)).unwrap();
    }
    let mut world = asterune_game_core::World::new();
    for picture in ["Brick", "Logo", "icons/Star", "rank_1"] {
        let block = world.spawn(asterune_game_core::world_api::Object::block());
        let object = world.instances_mut().object_mut(block).unwrap();
        object.renderable.as_mut().unwrap().surface = Some(Box::new(
            asterune_game_core::instance::SurfaceAppearanceComponent {
                color_map: format!("asset://Images/{picture}.png"),
                ..Default::default()
            },
        ));
    }
    let module = assets_module::astra_module(&assets_module::catalogue(root).unwrap());
    assert!(module.contains("asset://Images/Spare.png"));
    let script = "local Assets = require(game:GetService('Shared').Assets)\n\
                  logo.Image = Assets.Images.Logo\n\
                  icon.Image = 'asset://Images/icons/' .. name\n\
                  rank.Image = `asset://Images/rank_{level}.png`\n\
                  lost.Image = 'asset://Images/Lost.png'\n";
    let shared = world.data_model.get_service(ClassId::Shared).unwrap();
    for (name, source) in [("Assets", module.as_str()), ("Hud", script)] {
        let component = asterune_game_core::instance::InstanceComponent::Script(
            asterune_game_core::instance::ScriptComponent {
                source: source.to_owned(),
                ..Default::default()
            },
        );
        let instances = world.instances_mut();
        let id = instances.allocate(ClassId::ModuleScript, name, component);
        instances.set_parent(id, Some(shared)).unwrap();
    }
    vec![("main".to_owned(), world.instances().share())]
}

#[test]
fn script_references_skip_texture_compression() {
    let root = scratch("compress-with-module");
    let places = place_with_assets_module(&root);
    let compressed = cook::gpu_textures(&places);
    assert_eq!(compressed, ["Images/Brick.png".to_owned()].into());
}

#[test]
fn used_asset_cooking_ignores_generated_asset_list() {
    let root = scratch("used-with-module");
    let places = place_with_assets_module(&root);
    let library = library::root_of(&root);
    let plan = content::plan_for(&library, Cooking::Used, &places, content::Partition::Client);
    let plan = plan.unwrap();
    assert_eq!(plan.excluded, ["asset://Images/Spare.png"]);
    assert_eq!(plan.included.len(), 4);
}

#[test]
fn asset_usage_counts_only_script_references() {
    let root = scratch("uses-with-module");
    let places = place_with_assets_module(&root);
    let paths =
        ["Brick", "Logo", "icons/Star", "rank_1", "Spare"].map(|name| format!("Images/{name}.png"));
    let uses = library::tally_references(&places[0].1, &paths);
    let uses = uses.iter().map(|uses| (uses.properties, uses.scripts));
    assert_eq!(
        uses.collect::<Vec<_>>(),
        [(1, 0), (1, 1), (1, 1), (1, 1), (0, 0)]
    );
}

#[test]
fn preflight_warns_on_unresolved_script_assets() {
    let root = scratch("script-assets");
    let project = StudioProject::create(&root, "Tower").unwrap();
    let project = ExportSource::take(&project, &OpenScenes::default()).unwrap();
    let places = place_with_assets_module(&root);
    let findings = preflight::run(&preflight::Request {
        project: &project,
        places: &places,
        templates: &stage(&root.join("templates")),
        profile: &ExportProfile::default(),
        signing: None,
        signing_missing: false,
        directory: &root.join("out"),
        targets: &[ExportTarget::LinuxX86_64],
        name: "Tower",
        application: &ApplicationSettings::default(),
        icon: None,
    })
    .findings;
    let unresolved: Vec<_> = findings
        .iter()
        .filter(|finding| finding.code == "asset-reference-unresolved-script")
        .collect();
    assert_eq!(unresolved.len(), 1, "{unresolved:#?}");
    assert!(unresolved[0].message.contains("asset://Images/Lost.png"));
}
