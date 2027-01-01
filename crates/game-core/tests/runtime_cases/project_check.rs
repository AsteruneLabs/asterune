use std::path::{Path, PathBuf};

use asterune_game_core::layout::check::{CheckReport, Problem, check_project};

struct Project(PathBuf);

impl Project {
    fn new(name: &str) -> Self {
        let project = Self(asterune_testkit::scratch_path(name));
        project.write(
            "asterune.json",
            r#"{ "format": 1, "projectId": "check", "name": "Check", "start": "main" }"#,
        );
        project.write("scenes/main/scene.json", r#"{ "class": "Folder" }"#);
        project
    }

    fn write(&self, path: &str, text: &str) {
        let path = self.0.join(path);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, text).unwrap();
    }

    fn check(&self) -> CheckReport {
        check_project(Path::new(&self.0), false, &[]).unwrap()
    }
}

impl Drop for Project {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn holder(components: &str) -> String {
    format!(r#"{{ "class": "Object", "components": {{ {components} }} }}"#)
}

fn said(problems: &[Problem]) -> Vec<(Option<&str>, &str)> {
    problems
        .iter()
        .map(|problem| (problem.place.as_deref(), problem.message.as_str()))
        .collect()
}

const LOOT: &str = r#"return Component.define({
    Gold = Component.integer(1),
    Label = Component.string(""),
}, { on = { "Object" } })"#;

#[test]
fn check_names_file_and_line_of_syntax_error() {
    let project = Project::new("check-syntax");
    project.write(
        "Client/Fine.client.astra",
        "local x: number = 3\nprint(x)\n",
    );
    assert!(project.check().is_clean());

    project.write("Client/Bad.client.astra", "local a = 1\nlocal b = = 3\n");
    project.write("Server/Menu/init.server.astra", "if true then\n");
    project.write("Server/Menu/Row.astra", "return {}\n");
    project.write("scenes/other/scene.json", r#"{ "class": "Folder" }"#);
    let report = project.check();
    let mut problems = said(&report.problems);
    problems.sort();
    let [(None, client), (None, server)] = problems[..] else {
        panic!("{:?}", report.problems);
    };
    assert!(
        client.starts_with("Client/Bad.client.astra:2: "),
        "{client}"
    );
    assert!(
        server.starts_with("Server/Menu/init.server.astra:"),
        "{server}"
    );
}

#[test]
fn check_reports_refused_component_definition() {
    let project = Project::new("check-definition");
    project.write("Shared/Loot.component.astra", LOOT);
    project.write(
        "Shared/Chest.component.astra",
        r#"return Component.define({ Open = Component.boolean(false) }, { requires = { "Lott" } })"#,
    );
    project.write(
        "scenes/main/Box.json",
        &holder(r#""Chest": { "Open": { "t": "Bool", "v": true } }"#),
    );
    let report = project.check();
    let [(None, refused)] = said(&report.problems)[..] else {
        panic!("{:?}", report.problems);
    };
    assert!(
        refused.starts_with("Shared/Chest.component.astra: ") && refused.contains("Lott"),
        "{refused}"
    );
    assert!(report.warnings.is_empty(), "{:?}", report.warnings);
}

#[test]
fn invalid_value_error_includes_file_field_and_reason() {
    let project = Project::new("check-values");
    project.write("Shared/Loot.component.astra", LOOT);
    project.write(
        "scenes/main/Good.json",
        &holder(r#""Loot": { "Gold": { "t": "Int", "v": 5 } }"#),
    );
    assert!(project.check().is_clean());

    project.write(
        "scenes/main/Text.json",
        &holder(r#""Loot": { "Gold": { "t": "String", "v": "lots" } }"#),
    );
    project.write(
        "scenes/main/Torn.json",
        &holder(
            r#""Loot": { "Label": { "t": "String", "v": "x" }, "Gold": { "t": "Int", "v": "lots" } }"#,
        ),
    );
    project.write(
        "scenes/main/Shelf.json",
        r#"{ "class": "Folder", "components": { "Loot": {} } }"#,
    );
    let report = project.check();
    let problems = said(&report.problems);
    assert_eq!(problems.len(), 3, "{problems:?}");
    for (file, reasons) in [
        (
            "scenes/main/Text.json",
            ["Loot.Gold", "whole number", "lots"],
        ),
        (
            "scenes/main/Torn.json",
            ["Loot.Gold", "invalid type", "lots"],
        ),
        (
            "scenes/main/Shelf.json",
            ["Loot", "does not go on", "Folder"],
        ),
    ] {
        assert!(
            problems.iter().any(|(place, text)| *place == Some("main")
                && text.starts_with(file)
                && reasons.iter().all(|reason| text.contains(reason))),
            "{file}: {problems:?}"
        );
    }
}

#[test]
fn definition_error_reports_invalid_value_location() {
    let project = Project::new("message-values");
    project.write("Shared/Loot.component.astra", LOOT);
    for name in ["A", "B", "C", "D", "E"] {
        project.write(
            &format!("scenes/main/{name}.json"),
            &holder(r#""Loot": { "Gold": { "t": "Int", "v": "lots" } }"#),
        );
    }
    let (mut world, _) = asterune_game_core::layout::read_scene_world(&project.0, "main").unwrap();
    let messages = world.instances_mut().sync_component_definitions();
    let [message] = &messages[..] else {
        panic!("{messages:?}");
    };
    assert!(
        message
            .text
            .contains("5 saved Loot values could not be read"),
        "{}",
        message.text
    );
    assert!(message.text.contains("and 2 more"), "{}", message.text);
    let named = ["A", "B", "C", "D", "E"]
        .iter()
        .filter(|name| {
            message
                .text
                .contains(&format!("World.{name}: Loot.Gold: invalid type"))
        })
        .count();
    assert_eq!(named, 3, "{}", message.text);
}

#[test]
fn check_warns_on_unused_values() {
    let project = Project::new("check-unread");
    project.write("Shared/Loot.component.astra", LOOT);
    project.write(
        "scenes/main/Old.json",
        &holder(r#""Loot": { "Silver": { "t": "Int", "v": 5 } }"#),
    );
    project.write(
        "scenes/main/Typo.json",
        &holder(r#""Lott": { "Gold": { "t": "Int", "v": 5 } }"#),
    );
    project.write("scenes/main/Moved.json", &holder(r#""@Loot": {}"#));
    let report = project.check();
    assert!(report.is_clean(), "{:?}", report.problems);
    let warnings = said(&report.warnings);
    assert_eq!(warnings.len(), 3, "{warnings:?}");
    for (file, reason) in [
        ("Old", "has no field Silver"),
        ("Typo", "component Lott"),
        ("Moved", "Loot, without the @"),
    ] {
        assert!(
            warnings.iter().any(|(_, text)| {
                text.starts_with(&format!("scenes/main/{file}.json")) && text.contains(reason)
            }),
            "{warnings:?}"
        );
    }
}

#[test]
fn check_reports_unusable_materials_and_unknown_keys() {
    let project = Project::new("check-materials");
    let material = |name: &str, maps: &str| {
        project.write(
            &format!("assets/Materials/{name}/material.json"),
            &format!(r#"{{ "format": 1, "base": "Rock", "maps": {maps} }}"#),
        );
        project.write(&format!("assets/Materials/{name}/color.png"), "picture");
    };
    material("Good", r#"{ "color": "color.png" }"#);
    material(
        "Typo",
        r#"{ "color": "color.png", "rougness": "rough.png" }"#,
    );
    material(
        "Gone",
        r#"{ "color": "color.png", "normal": "normal.png" }"#,
    );
    material("Broken", r#"{ "colour": "color.png" }"#);
    let report = project.check();
    let warnings = said(&report.warnings);
    assert_eq!(warnings.len(), 1, "{warnings:?}");
    assert!(
        warnings[0].1.contains("Materials/Typo") && warnings[0].1.contains("maps.rougness"),
        "{warnings:?}"
    );
    let problems = said(&report.problems);
    assert_eq!(problems.len(), 2, "{problems:?}");
    for (name, reason) in [("Gone", "normal.png"), ("Broken", "maps.colour")] {
        let named = |(_, text): &(_, &str)| {
            text.contains(&format!("Materials/{name}:")) && text.contains(reason)
        };
        assert!(problems.iter().any(named), "{problems:?}");
    }
}

#[test]
fn check_reports_fault_in_instanced_scene_once() {
    let project = Project::new("check-instanced");
    project.write("Shared/Loot.component.astra", LOOT);
    project.write(
        "scenes/chest.json",
        &holder(r#""Loot": { "Gold": { "t": "Bool", "v": true } }"#),
    );
    project.write(
        "scenes/main/One.json",
        r#"{ "class": "Object", "scene": { "source": "chest" } }"#,
    );
    project.write(
        "scenes/main/Two.json",
        r#"{ "class": "Object", "scene": { "source": "chest" } }"#,
    );
    let report = project.check();
    let problems = said(&report.problems);
    let [(Some("chest"), text)] = problems[..] else {
        panic!("{problems:?}");
    };
    assert!(text.starts_with("scenes/chest.json"), "{text}");
}

fn unused(project: &Project) -> Vec<String> {
    project
        .check()
        .unused_assets
        .into_iter()
        .map(|asset| asset.path["assets/".len()..].to_owned())
        .collect()
}

#[test]
fn check_lists_unreferenced_assets() {
    let project = Project::new("check-unused");
    let all = [
        "Images/InScene.png",
        "Images/InScript.png",
        "Images/InModule.png",
        "Images/InGraph.png",
        "Images/icons/One.png",
        "Images/signs/Exit.png",
        "Images/Loose one.png",
        "Images/InScene.png.jpg",
        "Audio/Icon.ogg",
        "icon.png",
        "TextureGraphs/Rock.texgraph",
    ];
    for asset in all {
        project.write(&format!("assets/{asset}"), "0123456789");
    }
    let described = r#"{ "format": 1, "base": "Rock", "maps": { "color": "color.png" } }"#;
    for material in ["Worn", "Bare"] {
        for (file, text) in [("material.json", described), ("color.png", "0123456789")] {
            project.write(&format!("assets/Materials/{material}/{file}"), text);
        }
    }
    project.write(
        "assets/Images/Loose one.png.meta.json",
        r#"{ "source": "icon.png" }"#,
    );
    let left = |named: &[&str]| -> Vec<String> {
        let mut left: Vec<String> = all
            .iter()
            .chain(&["Materials/Bare", "Materials/Worn"])
            .filter(|asset| !named.contains(asset))
            .map(|asset| (*asset).to_owned())
            .collect();
        left.sort();
        left
    };
    let sorted = |mut found: Vec<String>| {
        found.sort();
        found
    };
    assert_eq!(sorted(unused(&project)), left(&[]));

    project.write(
        "scenes/main/Sign.json",
        r#"{ "class": "Object", "attributes": {
            "Picture": "asset://images/InScene.png",
            "Look": "asset://Materials/Worn",
            "Stone": "asset://TextureGraphs/Rock.texgraph#BaseColor"
        } }"#,
    );
    project.write(
        "assets/TextureGraphs/Rock.texgraph",
        r#"{ "nodes": [{ "Image": "asset://Images/InGraph.png" }] }"#,
    );
    project.write(
        "Client/Main.client.astra",
        r#"local Assets = require(game:GetService("Shared").Assets)
print("asset://Images/InScript.png", Assets.Images.InModule)
print("asset://Images/icons/" .. tostring(1))
local Signs = Assets.Images.Signs
print(Signs)
"#,
    );
    project.write(
        "Shared/Assets.astra",
        r#"return { Loose = "asset://Images/Loose one.png", Icon = "asset://Audio/Icon.ogg" }"#,
    );
    project.write(
        "asterune.json",
        r#"{ "format": 1, "projectId": "check", "name": "Check", "start": "main",
            "app": { "id": "game.check", "icon": "assets/icon.png" } }"#,
    );
    let report = project.check();
    assert!(report.is_clean(), "{:?}", report.problems);
    assert_eq!(
        sorted(unused(&project)),
        [
            "Audio/Icon.ogg",
            "Images/InScene.png.jpg",
            "Images/Loose one.png",
            "Materials/Bare"
        ]
    );
    let bare = |asset: &&asterune_game_core::layout::check::UnusedAsset| {
        asset.path == "assets/Materials/Bare"
    };
    let bytes = (described.len() + "0123456789".len()) as u64;
    assert_eq!(report.unused_assets.iter().find(bare).unwrap().bytes, bytes);
}

#[test]
fn prune_deletes_unused_pictures_of_imports_only() {
    let project = Project::new("check-prune-assets");
    let picture = |digit: &str| format!("assets/Images/imported/{}.png", digit.repeat(56));
    let [used, saved, stale] = ["a", "b", "c"].map(picture);
    let own = ["assets/Images/imported/mine.png", "assets/Images/mine.png"];
    for file in [&used, &saved, &stale]
        .into_iter()
        .map(String::as_str)
        .chain(own)
    {
        project.write(file, "0123456789");
        project.write(&format!("{file}.meta.json"), "{}");
    }
    let naming = |file: &str| {
        let reference = file.replace("assets/", "asset://");
        format!(r#"{{ "class": "Object", "attributes": {{ "Picture": "{reference}" }} }}"#)
    };
    project.write("scenes/main/Gun.json", &naming(&used));
    project.write(".asterune/history/1/scenes/main/Gun.json", &naming(&saved));
    let history = [project.0.join(".asterune/history")];
    let there = |file: &str| project.0.join(file).exists();

    project.write("Shared/Assets.astra", "return {}");

    project.write("scenes/main/Broken.json", "{ nope");
    let report = check_project(&project.0, true, &history).unwrap();
    assert!(report.unused_assets.is_empty() && there(&stale));

    std::fs::remove_file(project.0.join("scenes/main/Broken.json")).unwrap();
    let report = check_project(&project.0, true, &history).unwrap();
    let mut listed: Vec<(&str, bool)> = report
        .unused_assets
        .iter()
        .map(|asset| (asset.path.as_str(), asset.imported))
        .collect();
    listed.sort();
    let mut expected = vec![(stale.as_str(), true), (own[0], false), (own[1], false)];
    expected.sort();
    assert_eq!(listed, expected);
    assert!(!there(&stale) && !there(&format!("{stale}.meta.json")));
    let module = std::fs::read_to_string(project.0.join("Shared/Assets.astra")).unwrap();
    let names = |file: &str| module.contains(&file["assets/".len()..]);
    assert!(names(&used) && names(own[1]) && !names(&stale), "{module}");
    for kept in [used.as_str(), &saved, own[0], own[1]] {
        assert!(there(kept) && there(&format!("{kept}.meta.json")), "{kept}");
    }
}
