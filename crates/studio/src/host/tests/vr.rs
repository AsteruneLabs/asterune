use std::rc::Rc;
use std::time::Duration;

use asterune_engine::shell;
use asterune_engine::shell::{ShellConfig, ShellProbe};

use super::*;
use crate::project::APPLICATION_FILE;
use crate::studio_assets::STUDIO_MAIN;
use crate::test_support;

fn scratch_project(tag: &str) -> StudioProject {
    test_support::scratch_project(&format!("studio-vr-{tag}"), "Lanes")
}

#[test]
fn project_vr_setting_persists_and_reports_status() {
    let host = StudioHost::new(scratch_project("mode"));
    let state = host.invoke("settings.state", &Value::Null).unwrap();
    assert_eq!(state["vr"]["mode"], "off", "a new project is desktop only");
    assert!(state["vr"]["runtime"]["found"].is_boolean());
    let state = host
        .invoke("project.setVr", &serde_json::json!({ "mode": "required" }))
        .unwrap();
    assert_eq!(state["vr"]["mode"], "required");
    let root = host.project.borrow().root().to_path_buf();
    let written: Value =
        serde_json::from_slice(&std::fs::read(root.join(APPLICATION_FILE)).unwrap()).unwrap();
    assert_eq!(written["app"]["vr"], "required", "{written}");
    assert_eq!(
        host.invoke("process.vr", &Value::Null).unwrap()["mode"],
        "required",
        "the Test tab reads the same"
    );
    assert!(
        host.invoke("project.setVr", &serde_json::json!({ "mode": "sometimes" }))
            .is_err()
    );
    std::fs::remove_dir_all(root).ok();
}

fn shell_config() -> ShellConfig {
    ShellConfig {
        title: "Studio test".into(),
        size: (1600, 900),
        packages: crate::studio_assets::PACKAGES,
        entry: STUDIO_MAIN,
    }
}

#[test]
#[ignore]
fn vr_capture() {
    let Some(dir) = asterune_env::CAPTURE.os() else {
        eprintln!("set ASTERUNE_CAPTURE=<dir> to write the VR captures");
        return;
    };
    let dir = std::path::PathBuf::from(dir);
    std::fs::create_dir_all(&dir).expect("capture dir");
    let _process = asterune_engine::GpuLease::acquire();
    let host = StudioHost::new(scratch_project("capture"));
    host.invoke("project.setVr", &serde_json::json!({ "mode": "supported" }))
        .unwrap();
    let bridge: Rc<dyn asterune_engine::HostBridge> = Rc::clone(&host) as _;
    let mut probe = shell::probe(&shell_config(), bridge, (1600, 900), 120, true)
        .expect("mount the Studio interface");
    let shoot = |probe: &mut ShellProbe, name: &str| {
        std::thread::sleep(Duration::from_millis(400));
        for _ in 0..4 {
            probe.step(2);
            probe.capture();
            std::thread::sleep(Duration::from_millis(30));
        }
        probe.capture();
        if let Some(rgba) = probe.rgba.take() {
            let sheet = image::RgbaImage::from_raw(1600, 900, rgba).expect("rgba");
            let path = dir.join(name);
            sheet.save(&path).expect("save the capture");
            eprintln!("wrote {}", path.display());
        }
    };
    assert!(
        probe.press("Tab_Test", 20) || probe.press("Tab_test", 20),
        "the Test tab is in the ribbon"
    );
    probe.step(10);
    assert!(
        probe.rect("Ribbon_play-vr").is_some(),
        "Play in VR is on the Test tab"
    );
    shoot(&mut probe, "vr-00-test-tab.png");
    assert!(
        probe.press("Ribbon_vr-mode", 20),
        "the mode chip opens the settings"
    );
    probe.step(20);
    shoot(&mut probe, "vr-01-settings.png");
}

#[test]
fn vr_edit_preserves_other_fields_and_rejects_invalid_manifest() {
    let host = StudioHost::new(scratch_project("metadata"));
    let root = host.project.borrow().root().to_path_buf();
    let file = root.join(APPLICATION_FILE);
    let mut application: Value = serde_json::from_slice(&std::fs::read(&file).unwrap()).unwrap();
    application["app"]["displayName"] = "Lanes".into();
    std::fs::write(&file, application.to_string()).unwrap();
    host.invoke("project.setVr", &serde_json::json!({"mode":"supported"}))
        .unwrap();
    let written: Value = serde_json::from_slice(&std::fs::read(&file).unwrap()).unwrap();
    assert_eq!(written["app"]["displayName"], "Lanes");
    assert_eq!(written["runtime"], application["runtime"]);
    assert_eq!(written["app"]["vr"], "supported", "{written}");
    let mut unknown = written.clone();
    unknown["app"]["custom"] = serde_json::json!({ "keep": true });
    std::fs::write(&file, unknown.to_string()).unwrap();
    assert!(
        host.invoke("project.setVr", &serde_json::json!({"mode":"required"}))
            .is_err()
    );
    let broken = b"{unfinished";
    std::fs::write(&file, broken).unwrap();
    assert!(
        host.invoke("project.setVr", &serde_json::json!({"mode":"required"}))
            .is_err()
    );
    assert_eq!(std::fs::read(&file).unwrap(), broken);
    std::fs::remove_dir_all(root).unwrap();
}
