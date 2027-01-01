use asterune_engine::player::PlayerManifest;
use asterune_engine::shell;
use asterune_engine::shell::ShellProbe;
use asterune_game_core::{game, serialize};

use super::*;
use crate::export;
use crate::export::Templates;

#[test]
#[ignore]
fn export_capture() {
    let Some(dir) = asterune_env::CAPTURE.os() else {
        eprintln!("set ASTERUNE_CAPTURE=<dir> to write the Export captures");
        return;
    };
    let dir = std::path::PathBuf::from(dir);
    std::fs::create_dir_all(&dir).expect("capture dir");
    if let Some(templates) = asterune_env::PLAYER_TEMPLATES.os() {
        use crate::export::{PlayerProfile, TemplateDescriptor};
        for target in crate::ExportTarget::ALL {
            let template = std::path::PathBuf::from(&templates).join(target.key());
            std::fs::create_dir_all(&template).unwrap();
            let mut player = format!("stand-in player for {}", target.key()).into_bytes();
            player.extend_from_slice(&asterune_volume::keyslot::EMPTY);
            std::fs::write(template.join(target.player_binary()), &player).unwrap();
            let mut descriptor = TemplateDescriptor::of_this_engine(target, PlayerProfile::Release);
            descriptor.sha256 = export::sha256_hex(&player);
            std::fs::write(
                template.join(TemplateDescriptor::FILE),
                descriptor.to_json(),
            )
            .unwrap();
        }
    }
    let root = scratch_game("export-capture");
    let _process = asterune_engine::GpuLease::acquire();
    for (width, height) in [(1600u32, 900u32), (1280, 720)] {
        let _ = std::fs::remove_file(root.join(crate::export::profiles::PROFILES_FILE));
        crate::test_support::write_application(&root);
        let _ = std::fs::remove_dir_all(root.join("export"));
        let host = StudioHost::new(StudioProject::open(&root).expect("a game opens"));
        host.invoke("export.resetOptions", &Value::Null).ok();
        let bridge: Rc<dyn asterune_engine::HostBridge> = Rc::clone(&host) as _;
        let mut probe = shell::probe(&config(), bridge, (width, height), 120, true)
            .expect("mount the Studio interface");
        let write = |probe: &mut ShellProbe, name: &str| {
            probe.step(20);
            probe.capture();
            if let Some(rgba) = probe.rgba.take() {
                let sheet = image::RgbaImage::from_raw(width, height, rgba).expect("rgba");
                let path = dir.join(format!("{name}-{width}x{height}.png"));
                sheet.save(&path).expect("save the capture");
                eprintln!("wrote {}", path.display());
            }
        };
        assert!(probe.press("Ribbon_export", 30));
        assert!(probe.holds("ExportDialog"));
        probe.step(60);
        write(&mut probe, "export");
        for page in ["checks", "protection", "content", "packaging", "history"] {
            assert!(probe.press(&format!("Rail_{page}"), 10), "the {page} page");
            write(&mut probe, &format!("export-{page}"));
        }
        assert!(probe.press("ExportCancel", 10));

        std::fs::write(
            root.join(crate::export::profiles::PROFILES_FILE),
            r#"{"formatVersion": 1, "profiles": {"steam": {"label": "Steam", "targets": ["macos", "playstation"]}}}"#,
        )
        .unwrap();
        image::RgbaImage::from_pixel(96, 48, image::Rgba([90, 60, 200, 255]))
            .save(root.join("wide-icon.png"))
            .unwrap();
        std::fs::write(
            root.join(crate::project::APPLICATION_FILE),
            r#"{"console": "full", "verboseLog": true, "icon": "wide-icon.png"}"#,
        )
        .unwrap();
        for change in [
            json!({ "field": "encrypt", "value": false }),
            json!({ "field": "embed", "value": true }),
        ] {
            host.invoke("export.options", &json!({ "change": change }))
                .unwrap();
        }
        assert!(probe.press("Ribbon_export", 30));
        probe.step(60);
        write(&mut probe, "export-warnings");
        assert!(probe.press("Rail_checks", 10));
        write(&mut probe, "export-warnings-checks");
        assert!(probe.press("Rail_build", 10));

        let folder = probe.content("Field_folderBox").expect("the folder field");
        let blocked = root.join("asterune.json").join("not a folder");
        assert!(probe.submit("Field_folderBox", &blocked.to_string_lossy(), 2));
        probe.step(60);
        assert!(probe.press("ExportConfirm", 1));
        assert!(
            probe.holds("ExportProgress"),
            "the progress view is up at once"
        );
        probe.step(30);
        assert!(
            probe.holds("ExportChecksBanner"),
            "a refusal returns to the build page, saying why"
        );
        write(&mut probe, "export-error");
        assert!(probe.submit("Field_folderBox", &folder, 2));
        probe.step(60);

        assert!(probe.press("ExportConfirm", 1));
        assert!(probe.holds("ExportProgress"));
        probe.capture();
        if let Some(rgba) = probe.rgba.take() {
            let sheet = image::RgbaImage::from_raw(width, height, rgba).expect("rgba");
            sheet
                .save(dir.join(format!("export-busy-{width}x{height}.png")))
                .expect("save the capture");
        }
        let started = std::time::Instant::now();
        while !probe.holds("ExportDone") && started.elapsed().as_secs() < 40 {
            probe.step(5);
        }
        if !probe.holds("ExportDone") {
            write(&mut probe, "export-stuck");
        }
        assert!(
            probe.holds("ExportDone"),
            "the export finishes; logged: {:?}",
            probe.logs
        );
        let target = crate::ExportTarget::host().unwrap_or(crate::ExportTarget::LinuxX86_64);
        let result = probe
            .rect(&format!("ExportResult_{}", target.key()))
            .expect("a card for what was written");
        assert!(result[3] > 0.0, "and it has height: {result:?}");
        write(&mut probe, "export-done");
        assert!(probe.press(&format!("ExportReport_{}", target.key()), 10));
        assert!(
            probe.holds("ReportFiles"),
            "the build report opens in the window"
        );
        write(&mut probe, "export-report");
        assert!(probe.press("ExportReportBack", 10));
        assert!(probe.holds("ExportResults"));
        assert!(probe.press("ExportCancel", 10));
        assert!(probe.press("Ribbon_export", 30));
        assert!(probe.press("Rail_history", 10));
        write(&mut probe, "export-history-filled");
        assert!(probe.logs.is_empty(), "logged: {:?}", probe.logs);
    }
    std::fs::remove_dir_all(root).ok();
}

#[test]
fn export_dialog_writes_targets() {
    let root = scratch_game("export");
    let _process = asterune_engine::GpuLease::acquire();
    let host = StudioHost::new(StudioProject::open(&root).expect("a game opens"));
    let bridge: Rc<dyn asterune_engine::HostBridge> = Rc::clone(&host) as _;
    let mut probe = shell::probe(&config(), bridge, (1600, 900), 12, false)
        .expect("mount the Studio interface");
    assert!(probe.logs.is_empty(), "logged: {:?}", probe.logs);

    assert!(
        probe.press("Ribbon_export", 30),
        "Export is on the Home tab"
    );
    assert!(probe.logs.is_empty(), "logged: {:?}", probe.logs);
    assert!(probe.holds("ExportDialog"), "the dialog opened");
    for target in crate::ExportTarget::ALL {
        assert!(
            probe.holds(&format!("ExportTarget_{}", target.key())),
            "{} has a row",
            target.label()
        );
    }
    assert!(probe.press("Rail_checks", 10));
    assert_eq!(
        probe.content("ExportChecksTitle").as_deref(),
        Some("Choose a platform")
    );
    assert!(probe.press("Rail_build", 10));
    let state = host.invoke("export.state", &Value::Null).unwrap();
    assert_eq!(
        state["directory"],
        json!(root.join("export").to_string_lossy())
    );
    assert_eq!(state["name"], "Scratch Game");
    assert_eq!(state["game"], true);

    let out = root.join("dist");
    host.invoke(
        "export.folder",
        &json!({ "directory": out.to_string_lossy() }),
    )
    .unwrap();
    assert_eq!(
        host.invoke("export.state", &Value::Null).unwrap()["directory"],
        json!(out.to_string_lossy())
    );

    let refused = host.invoke(
        "export.run",
        &json!({ "targets": ["windows-x86_64", "macos-aarch64", "linux-x86_64"], "name": "Scratch Game" }),
    );
    let text = refused.expect_err("no player templates, nothing exported");
    assert!(text.message.contains("Export produced no output"), "{text}");
    assert!(
        text.message.contains("Windows 64-bit:")
            && text.message.contains("macOS Apple silicon:")
            && text.message.contains("Linux 64-bit:"),
        "{text}"
    );
    let background = host
        .invoke(
            "export.run",
            &json!({ "targets": ["linux-x86_64"], "name": "Scratch Game", "background": true }),
        )
        .expect_err("a background export refuses up front, the same way");
    assert!(
        background.message.contains("Export produced no output"),
        "{background}"
    );

    let templates_root = root.join("templates");
    let templates = {
        use crate::export::{PlayerProfile, TemplateDescriptor};
        let target = crate::ExportTarget::LinuxX86_64;
        let dir = templates_root.join(target.key());
        std::fs::create_dir_all(&dir).unwrap();
        let player = b"stand-in player";
        std::fs::write(dir.join(target.player_binary()), player).unwrap();
        let mut descriptor = TemplateDescriptor::of_this_engine(target, PlayerProfile::Release);
        descriptor.sha256 = export::sha256_hex(player);
        std::fs::write(dir.join(TemplateDescriptor::FILE), descriptor.to_json()).unwrap();
        Templates::locate_from(Some(&templates_root), None, PlayerProfile::Release)
    };
    let outcome = export::export(
        &host.project.borrow(),
        &host.parked.borrow(),
        &templates,
        &crate::ExportRequest {
            directory: out.clone(),
            targets: vec![
                crate::ExportTarget::LinuxX86_64,
                crate::ExportTarget::WindowsX86_64,
            ],
            name: None,
            application: Default::default(),
            ..Default::default()
        },
    )
    .unwrap();
    assert_eq!(outcome.written.len(), 1);
    assert_eq!(outcome.skipped.len(), 1);
    let linux = out.join("Scratch Game-linux-x86_64");
    assert!(
        linux.join("Scratch Game").is_file(),
        "the player, named after the game"
    );
    assert!(linux.join("game.astg").is_file(), "a game is a bundle");
    let manifest = PlayerManifest::read(&linux.join("asterune.player.json")).unwrap();
    assert_eq!(manifest.name, "Scratch Game");
    assert_eq!(manifest.game, "game.astg");
    assert_eq!(
        manifest.start_place.as_deref(),
        Some("lobby"),
        "starts where the editor was"
    );
    let bundle = game::load_bundle(&std::fs::read(linux.join("game.astg")).unwrap()).unwrap();
    assert_eq!(bundle.scenes.len(), 2);
    for place in &bundle.scenes {
        let arena = serialize::load_astx(&place.astx).unwrap();
        assert!(
            !arena
                .iter()
                .any(|node| ["GameUI", "TopbarController"].contains(&node.name.as_str())),
            "place '{}' carries the engine's own interface",
            place.entry.key
        );
    }

    assert!(probe.press("ExportCancel", 20));
    assert!(!probe.holds("ExportDialog"), "Cancel closes it");
    std::fs::remove_dir_all(root).unwrap();
}

#[test]
fn export_feature_tracks_drafts_preflight() {
    super::tasks::run_feature_spec(include_str!("export_feature.astra"), "export_feature");
}
