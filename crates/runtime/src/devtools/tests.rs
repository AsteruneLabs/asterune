use serde_json::json;

use super::*;

fn fresh() -> std::sync::MutexGuard<'static, ()> {
    static LOCK: Mutex<()> = Mutex::new(());
    let guard = LOCK
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    reset_for_test();
    guard
}

#[test]
fn overlays_require_enabled_tools() {
    let _guard = fresh();
    apply(&json!({ "stat": "unit", "debugView": 3, "console": true })).unwrap();
    assert_eq!(state(), State::default(), "off, every field reads as off");
    assert!(take_actions().is_empty(), "and nothing is done");
    assert_eq!(debug_view(), None);
}

#[test]
fn stat_toggles_single_overlay_and_overlays_sets_all() {
    let _guard = fresh();
    apply(&json!({ "enabled": true, "stat": "unit" })).unwrap();
    if !available() {
        assert!(
            !state().enabled,
            "a build without dev tools never enables them"
        );
        return;
    }
    assert!(state().shows(Overlay::Unit));
    apply(&json!({ "stat": "UnitGraph" })).unwrap();
    assert_eq!(state().to_json()["overlays"], json!(["unit", "unitgraph"]));
    apply(&json!({ "stat": "unit" })).unwrap();
    assert_eq!(state().to_json()["overlays"], json!(["unitgraph"]));
    apply(&json!({ "overlays": ["fps", "gpu"] })).unwrap();
    assert_eq!(state().to_json()["overlays"], json!(["fps", "gpu"]));
    let before = revision();
    apply(&json!({ "stat": "none" })).unwrap();
    assert_eq!(state().overlays().count(), 0);
    assert_eq!(revision(), before + 1);
    apply(&json!({ "stat": "none" })).unwrap();
    assert_eq!(revision(), before + 1, "the same state again is no change");
}

#[test]
fn invalid_patch_is_rejected_atomically() {
    let _guard = fresh();
    assert!(apply(&json!({ "debugView": 8 })).is_err(), "8 is no view");
    assert!(apply(&json!({ "stat": "everything" })).is_err());
    assert!(apply(&json!({ "nonsense": true })).is_err());
    assert!(apply(&json!({ "console": "sometimes" })).is_err());
    assert!(apply(&json!({ "startAt": [1, 2] })).is_err());
    assert!(apply(&json!({ "startAt": [1, 2, 3, 4, 5] })).is_err());
    assert!(apply(&json!({ "console": true, "startAt": [1, 2] })).is_err());
    assert!(
        take_actions().is_empty(),
        "a rejected patch queues no actions"
    );
    assert!(apply(&json!({ "enabled": true, "panel": true, "debugView": 8 })).is_err());
    let kept = inner().state;
    assert!(!kept.enabled && !kept.panel, "none of it is kept");
}

#[test]
fn tool_actions_run_once_and_preserve_start_position() {
    let _guard = fresh();
    apply(&json!({ "startAt": [1, 2, 3, 0.5], "console": "toggle" })).unwrap();
    assert_eq!(
        take_actions(),
        vec![Action::StartAt {
            position: [1.0, 2.0, 3.0],
            yaw: Some(0.5)
        }]
    );
    assert!(take_actions().is_empty());
    apply(&json!({ "enabled": true, "console": true })).unwrap();
    if available() {
        assert_eq!(take_actions(), vec![Action::Console(Some(true))]);
    }
}

#[test]
fn control_lines_are_recognised_by_envelope() {
    let _guard = fresh();
    assert!(!receive(r#"{"profiler":{"streaming":true}}"#));
    assert!(receive(r#"{"devtools":{"enabled":true,"stat":"fps"}}"#));
    assert_eq!(state().shows(Overlay::Fps), available());
}

#[test]
fn lit_is_explicit_view_while_tools_are_enabled() {
    let _guard = fresh();
    apply(&json!({ "enabled": true, "debugView": 3 })).unwrap();
    assert_eq!(debug_view(), available().then_some(3));
    apply(&json!({ "debugView": 0.0 })).unwrap();
    assert_eq!(debug_view(), available().then_some(0));
    let (tools, at) = snapshot();
    assert_eq!(tools, state());
    assert_eq!(at, revision());
    assert!(validate(&json!({ "debugView": 3.0 })).is_ok());
    assert!(validate(&json!({ "debugView": 3.5 })).is_err());
    assert!(validate(&json!({ "startAt": [1, 2, 3], "console": true })).is_ok());
    assert!(
        take_actions().is_empty(),
        "validation does not queue actions"
    );
}

#[test]
fn debug_views_are_unique_and_supported_by_shader() {
    let mut seen = std::collections::HashSet::new();
    for (view, _) in DEBUG_VIEWS {
        assert!(seen.insert(*view), "{view} listed twice");
        assert!(![VIEW_OBJECT_TINT, VIEW_CLAY, VIEW_BLACK].contains(view));
    }
    assert_eq!(shader_view(VIEW_WIREFRAME), VIEW_CLAY);
    assert_eq!(shader_view(VIEW_LIT_WIREFRAME), 0);
    assert_eq!(shader_view(VIEW_OVERDRAW), VIEW_BLACK);
    assert_eq!(shader_view(VIEW_LOD), VIEW_OBJECT_TINT);
    assert_eq!(shader_view(3), 3);
    assert_eq!(view_pass(VIEW_LIT_WIREFRAME), Some(ViewPass::Wireframe));
    assert_eq!(view_pass(VIEW_UNLIT), None);
    assert_eq!(view_tint(VIEW_PHYSICS_SLEEP), Some(ViewTint::PhysicsSleep));
    assert!(view_shows_colliders(VIEW_COLLISION));
    assert_eq!(view_group(VIEW_UV_CHECKER), "Textures");
}

#[test]
fn new_views_are_accepted_from_studio() {
    let _guard = fresh();
    assert!(validate(&json!({ "debugView": VIEW_WIREFRAME })).is_ok());
    assert!(
        validate(&json!({ "debugView": VIEW_CLAY })).is_err(),
        "not offered"
    );
}

#[test]
fn tint_density_runs_green_to_red() {
    assert_eq!(tint::density(0.01), [0.10, 0.75, 0.20]);
    assert_eq!(tint::density(5.0), [0.85, 0.08, 0.08]);
    let middle = tint::density(0.3);
    assert!(middle[0] > 0.10 && middle[0] < 0.85);
    assert_eq!(tint::lod(9), tint::LOD[3]);
}
