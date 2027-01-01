mod accessibility;
mod agent;
mod animation;
mod animgraph;
mod assets;
mod bakes;
mod chrome;
mod code;
mod collaborate;
mod components;
mod console;
mod debugger;
mod devices;
mod dock;
mod document_tabs;
mod editor;
mod editor_tools_project;
mod explorer;
mod export;
mod foliage;
mod fracture;
mod graph_canvas;
mod gui_edit;
mod home;
mod huge_project;
mod i18n;
mod icons;
mod import;
mod inspector;
mod keyboard;
mod language;
mod large_place;
mod lightmaps;
mod markdown;
mod modeling;
mod packages;
mod panel_bar;
mod playtest;
mod plugin;
mod plugin_access;
mod plugin_api;
mod plugin_dev;
mod profiler;
mod properties;
mod references;
mod scenes;
mod search;
mod session;
mod settings;
mod splash;
mod tasks;
mod terrain;
mod texture_graph;
mod timing;
mod toggles;
mod tools_bench;
mod tooltips;
mod viewport;
mod vr;

use asterune_engine::shell::{ShellConfig, ShellProbe};
use asterune_game_core::instance::InstanceComponent;

use super::*;
use crate::test_support;

const DELETE_KEY: &str = if cfg!(target_os = "macos") {
    "Backspace"
} else {
    "Delete"
};

fn scratch_project(tag: &str) -> StudioProject {
    test_support::scratch_project(&format!("studio-{tag}"), "Scratch")
}

fn config() -> ShellConfig {
    crate::shell_config("Studio test")
}

fn concat(lines: &[&str]) -> String {
    let mut joined = lines.join("\n");
    joined.push('\n');
    joined
}

fn children(host: &StudioHost, parent: Option<u64>) -> Vec<Value> {
    host.invoke(
        "document.children",
        &match parent {
            Some(id) => json!({ "parent": id }),
            None => Value::Null,
        },
    )
    .expect("the host lists a level of the tree")
    .as_array()
    .cloned()
    .unwrap_or_default()
}

fn transform(host: &StudioHost, id: u64) -> ([f32; 3], glam::Quat, [f32; 3]) {
    let project = host.project.borrow();
    let arena = project.document().arena();
    let object = arena
        .object(id)
        .unwrap_or_else(|| panic!("{id} is an Object still in the document"));
    let pose = arena.world_pose(id).expect("placed");
    (
        pose.position.to_array(),
        pose.rotation,
        object.size().to_array(),
    )
}

fn inspector_tools(probe: &mut ShellProbe) -> Vec<String> {
    if !probe.press("SubjectTools", 8) {
        return Vec::new();
    }
    let keys = probe
        .names_with_prefix("MenuEntry_")
        .into_iter()
        .map(|name| name["MenuEntry_".len()..].to_owned())
        .collect();
    probe.key("Escape", false, false, 6);
    keys
}

fn run_inspector_tool(probe: &mut ShellProbe, key: &str, frames: usize) -> bool {
    probe.press("SubjectTools", 8) && probe.press(&format!("MenuEntry_{key}"), frames)
}

fn centre(probe: &ShellProbe, name: &str) -> (f32, f32) {
    let rect = probe.rect(name).unwrap_or_else(|| panic!("{name} mounted"));
    (rect[0] + rect[2] / 2.0, rect[1] + rect[3] / 2.0)
}

fn scratch_game(tag: &str) -> std::path::PathBuf {
    let root = asterune_testkit::scratch_path(&format!("studio-game-{tag}"));
    crate::test_support::write_game(&root, "Scratch Game", &["lobby", "vault"]);
    for (key, script, tags) in [
        ("lobby", "Lobby", "[\"lobby\"]"),
        ("vault", "Vault", "[\"map\"]"),
    ] {
        let source = root.join("scenes").join(key);
        std::fs::create_dir_all(&source).unwrap();
        std::fs::write(source.join(format!("{script}.server.astra")), "print('hi')").unwrap();
        std::fs::write(
            root.join("scenes").join(key).join("scene.json"),
            format!("{{\n\t\"class\": \"Folder\",\n\t\"about\": {{ \"tags\": {tags} }}\n}}\n"),
        )
        .unwrap();
    }

    root
}

fn script_named(host: &StudioHost, name: &str) -> Option<u64> {
    let world = children(host, None)
        .into_iter()
        .find(|node| node["name"] == "World")
        .and_then(|node| node["id"].as_u64())?;
    children(host, Some(world))
        .into_iter()
        .find(|node| node["name"] == name)
        .and_then(|node| node["id"].as_u64())
}

fn settle_scene(host: &StudioHost, probe: &mut ShellProbe, key: &str) {
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(20);
    loop {
        probe.step(3);
        let pending = host
            .invoke("project.scenes", &Value::Null)
            .ok()
            .and_then(|places| {
                places["scenes"].as_array().map(|rows| {
                    rows.iter()
                        .any(|row| row["key"] == key && row["pending"] == true)
                })
            })
            .unwrap_or(false);
        if open_scene_key(host).as_deref() == Some(key) && !pending {
            probe.step(2);
            return;
        }
        assert!(
            std::time::Instant::now() < deadline,
            "'{key}' did not open in time; logs: {:?}",
            probe.logs
        );
        std::thread::sleep(std::time::Duration::from_millis(2));
    }
}

fn open_scene_key(host: &StudioHost) -> Option<String> {
    host.invoke("project.manifest", &Value::Null)
        .ok()?
        .get("scene")?
        .as_str()
        .map(str::to_owned)
}

fn scratch_heavy_game(tag: &str, files: usize) -> std::path::PathBuf {
    let root = scratch_game(tag);
    let source = root.join("Shared/Bulk");
    std::fs::create_dir_all(&source).unwrap();
    let threads = 8;
    std::thread::scope(|scope| {
        for first in 0..threads {
            let source = &source;
            scope.spawn(move || {
                for index in (first..files).step_by(threads) {
                    std::fs::write(
                        source.join(format!("Module{index:05}.astra")),
                        format!(
                            "return {{ index = {index}, note = \"{}\" }}",
                            "x".repeat(200)
                        ),
                    )
                    .unwrap();
                }
            });
        }
    });
    root
}

pub(super) fn show_panel(host: &StudioHost, probe: &mut ShellProbe, panel: &str) {
    host.mcp_call(
        "commands",
        &serde_json::json!({ "action": "run", "id": "layout.reveal", "target": panel }),
    )
    .unwrap_or_else(|error| panic!("show {panel}: {error:?}"));
    probe.step(4);
}

pub(super) fn press_in_bar(probe: &mut ShellProbe, bar: &str, name: &str, id: &str) -> bool {
    if probe.holds(name) {
        return probe.press(name, 12);
    }
    probe.press(&format!("{bar}More"), 10) && probe.press(&format!("MenuEntry_{id}"), 12)
}

pub(super) fn edit(name: &str, payload: serde_json::Value) -> serde_json::Value {
    let mut command = match payload {
        serde_json::Value::Object(fields) => fields,
        _ => serde_json::Map::new(),
    };
    command.insert("command".to_owned(), serde_json::Value::from(name));
    serde_json::json!({ "command": command })
}
