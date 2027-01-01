use asterune_engine::shell;
use asterune_engine::shell::{ShellConfig, ShellProbe};

use super::*;
use crate::studio_assets::STUDIO_MAIN;
use crate::test_support;

fn scratch_project(tag: &str) -> StudioProject {
    test_support::scratch_project(&format!("studio-splash-{tag}"), "Sunset Bay")
}

fn config() -> ShellConfig {
    ShellConfig {
        title: "Studio test".into(),
        size: (1600, 900),
        packages: crate::studio_assets::PACKAGES,
        entry: STUDIO_MAIN,
    }
}

fn mount(tag: &str, splash: Option<Option<f64>>) -> (Rc<StudioHost>, ShellProbe) {
    let host = StudioHost::new(scratch_project(tag));
    host.splash.borrow_mut().pretend = splash;
    let bridge: Rc<dyn asterune_engine::HostBridge> = Rc::clone(&host) as _;
    let probe =
        shell::probe(&config(), bridge, (1600, 900), 6, false).expect("mount the Studio interface");
    assert!(probe.logs.is_empty(), "logged: {:?}", probe.logs);
    (host, probe)
}

fn cleanup(host: Rc<StudioHost>) {
    let root = host.project.borrow().root().to_path_buf();
    drop(host);
    let _ = std::fs::remove_dir_all(root);
}

#[test]
fn completed_window_skips_pending_splash() {
    let (host, probe) = mount("unseen", Some(None));
    assert!(probe.reveal_asked());
    cleanup(host);
}

#[test]
fn studio_window_waits_for_build_and_visible_splash() {
    let (host, mut probe) = mount("ready", Some(Some(0.2)));
    assert!(
        !probe.reveal_asked(),
        "not before the splash has been up a moment"
    );
    let said = host
        .splash
        .borrow()
        .said
        .clone()
        .expect("it told the splash");
    assert_eq!(said.status, "Opening Sunset Bay…");

    host.splash.borrow_mut().pretend = Some(Some(1.5));
    probe.step(2);
    assert!(probe.reveal_asked(), "then it shows its window");

    host.invoke("shell.revealed", &Value::Null).unwrap();
    assert!(!host.splash_state().show, "and the splash goes");
    cleanup(host);
}

#[test]
fn disabled_splash_skips_startup_delay() {
    let (host, probe) = mount("none", None);
    assert!(!host.splash_state().show);
    assert!(
        host.splash.borrow().said.is_none(),
        "nothing is told to no splash"
    );
    assert!(!probe.reveal_asked(), "the window was never hidden");
    cleanup(host);
}

#[test]
fn closing_studio_releases_window_scope() {
    let config = crate::studio_assets::with_entry(
        config(),
        "ShellLifetime",
        include_str!("shell_lifetime_feature.astra"),
    );
    let host = StudioHost::new(scratch_project("lifetime"));
    let bridge: Rc<dyn asterune_engine::HostBridge> = Rc::clone(&host) as _;
    let probe = shell::probe(&config, bridge, (1600, 900), 6, false)
        .expect("start Studio and close its mount");
    assert_eq!(probe.logs, ["shell lifetime cases passed"]);
    cleanup(host);
}
