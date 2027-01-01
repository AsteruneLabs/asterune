use serde_json::json;

use super::preferences::{Kind, SECTIONS, section, value};
use asterune_game_core::project_settings::SCHEMA;

#[test]
fn every_player_setting_has_row() {
    let rows: Vec<&str> = SECTIONS
        .iter()
        .flat_map(|section| &section.rows)
        .filter(|row| matches!(row.kind, Kind::Setting(_)))
        .map(|row| row.key)
        .collect();
    let players: Vec<&str> = SCHEMA
        .iter()
        .filter(|spec| spec.user)
        .map(|spec| spec.store)
        .collect();
    let mut sorted = rows.clone();
    sorted.sort_unstable();
    let mut expected = players.clone();
    expected.sort_unstable();
    assert_eq!(sorted, expected);
}

#[test]
fn web_defers_frame_pacing_to_browser() {
    let page = super::preferences::sections_for(true);
    let missing: Vec<&str> = SECTIONS
        .iter()
        .flat_map(|section| &section.rows)
        .filter(|row| !page.iter().any(|section| section.rows.contains(row)))
        .map(|row| row.key)
        .collect();
    assert_eq!(missing, ["vsync", "vsyncMode", "frameCap"]);
}

#[test]
fn rows_show_and_change_setting() {
    let graphics = section("Graphics").unwrap();
    let quality = graphics
        .rows
        .iter()
        .find(|row| row.key == "quality")
        .unwrap();
    let settings = json!({ "quality": "ultra" });
    assert_eq!(quality.shows(&settings), "Ultra");
    assert_eq!(quality.choices()[quality.chosen(&settings)].id, "ultra");
    let asked = quality.choose(0).unwrap();
    assert_eq!(asked.name, "quality");
    assert_eq!(
        asked.value,
        asterune_game_core::world_api::CoreSettingValue::Text("low".into())
    );
    assert_eq!(quality.choose(4), None, "it has four");

    let frame_cap = graphics
        .rows
        .iter()
        .find(|row| row.key == "frameCap")
        .unwrap();
    assert!(!frame_cap.applies(&json!({ "vsync": true })));
    assert!(frame_cap.applies(&json!({ "vsync": false })));

    let interface = section("Interface").unwrap();
    let size = interface
        .rows
        .iter()
        .find(|row| row.key == "uiScale")
        .unwrap();
    assert_eq!(size.shows(&json!({ "uiScale": 1.15 })), "Large");
    assert_eq!(
        size.choose(3).unwrap().value,
        asterune_game_core::world_api::CoreSettingValue::Number(1.3)
    );

    let audio = section("Audio").unwrap();
    let volume = audio.rows.iter().find(|row| row.key == "volume").unwrap();
    assert_eq!(volume.shows(&json!({})), "80%");
    assert_eq!(
        value(&json!({}), "vrTurn"),
        json!("snap"),
        "a default from the schema"
    );

    let vr = super::preferences::sections(true)
        .find(|section| section.id == "VR")
        .expect("headset players get VR settings");
    assert!(
        vr.rows
            .iter()
            .any(|row| row.kind == Kind::Action("recenter"))
    );
    assert!(super::preferences::sections(false).all(|section| section.id != "VR"));
}

#[test]
fn graphics_settings_group_by_heading() {
    let graphics = section("Graphics").unwrap();
    let mut headings: Vec<&str> = graphics.rows.iter().map(|row| row.group).collect();
    headings.dedup();
    assert_eq!(headings, ["", "Display", "Image", "Lighting", "Sky"]);
    assert_eq!(graphics.rows[0].key, "quality");
}
