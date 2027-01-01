use asterune_engine::shell;
use asterune_game_core::serialize;

use super::*;
use crate::document::StudioDocument;

#[test]
fn import_dialog_reads_model() {
    let models = asterune_testkit::scratch_path("import-probe");
    std::fs::create_dir_all(&models).expect("the model directory");
    std::fs::write(
        models.join("crate.obj"),
        "o Crate\nv -0.5 -0.5 -0.5\nv 0.5 -0.5 -0.5\nv 0.5 0.5 -0.5\nv -0.5 0.5 -0.5\n\
         v -0.5 -0.5 0.5\nv 0.5 -0.5 0.5\nv 0.5 0.5 0.5\nv -0.5 0.5 0.5\n\
         f 1 4 3 2\nf 5 6 7 8\nf 1 2 6 5\nf 2 3 7 6\nf 3 4 8 7\nf 4 1 5 8\n",
    )
    .expect("the model");
    std::fs::write(models.join("readme.txt"), "not a model").expect("the decoy");

    let _process = asterune_engine::GpuLease::acquire();

    let host = StudioHost::new(scratch_project("import"));

    assert_eq!(
        host.invoke("import.state", &Value::Null).expect("state")["stage"],
        json!("idle"),
    );
    let refused = host
        .invoke(
            "import.open",
            &json!({ "path": models.join("readme.txt").display().to_string() }),
        )
        .expect_err("a text file is not a model");
    assert!(
        refused.message.contains("Unsupported model file"),
        "{refused}"
    );

    let opened = host
        .invoke(
            "import.open",
            &json!({ "path": models.join("crate.obj").display().to_string() }),
        )
        .expect("open");
    assert!(
        opened["stage"] == json!("reading") || opened["stage"] == json!("ready"),
        "{opened}"
    );
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(20);
    let state = loop {
        let state = host.invoke("import.state", &Value::Null).expect("state");
        if state["stage"] != json!("reading") {
            break state;
        }
        assert!(
            std::time::Instant::now() < deadline,
            "the model never finished reading"
        );
        std::thread::sleep(std::time::Duration::from_millis(5));
    };
    assert_eq!(state["stage"], json!("ready"), "{state}");
    assert_eq!(state["faces"], json!(6), "{state}");
    assert_eq!(state["triangles"], json!(12), "{state}");
    assert_eq!(state["objects"], json!(1), "{state}");

    let mut probe = shell::probe(&config(), Rc::clone(&host) as _, (1600, 900), 12, false)
        .expect("mount the Studio interface");
    assert!(
        probe.logs.is_empty(),
        "logged while mounting: {:?}",
        probe.logs
    );
    *host.model_import.next_choice.borrow_mut() = Some(vec![models.join("crate.obj")]);
    assert!(
        probe.press("Ribbon_import", 20),
        "the Home tab offers Import"
    );
    assert!(
        !probe.holds("MenuEntry_model"),
        "and goes straight to the file chooser, asking no kind first"
    );
    let mut frames = 0;
    while !probe.holds("ImportStat_metres") && frames < 600 {
        probe.step(3);
        frames += 3;
    }
    assert!(
        probe.holds("ImportDialog"),
        "the dialog opens on the model picked"
    );
    assert!(probe.holds("ImportFile"), "naming the file");
    assert!(probe.holds("ImportReport"), "and reporting what is in it");
    assert!(probe.holds("Setting_grouping") && probe.holds("Setting_fit"));
    probe.resize(960, 540, 40);
    let sheet = probe.rect("DialogSheet").expect("the import sheet");
    assert!(
        sheet[1] >= 0.0 && sheet[1] + sheet[3] <= 540.0,
        "dialog must fit a small window: {sheet:?}"
    );
    let action = probe.rect("ImportConfirm").expect("the import action");
    assert!(
        action[1] >= 0.0 && action[1] + action[3] <= 540.0,
        "the footer stays reachable: {action:?}"
    );
    assert!(probe.press("ImportCancel", 12), "and it closes");
    assert!(!probe.holds("ImportDialog"));
    assert!(probe.logs.is_empty(), "logged: {:?}", probe.logs);

    let _ = std::fs::remove_dir_all(&models);
}

#[test]
fn models_read_side_by_side() {
    let models = asterune_testkit::scratch_path("import-keys");
    let _ = std::fs::remove_dir_all(&models);
    std::fs::create_dir_all(&models).expect("the model directory");
    let triangle = models.join("tri.obj");
    std::fs::write(&triangle, "v 0 0 0\nv 1 0 0\nv 0 1 0\nf 1 2 3\n").expect("a model");
    let quad = models.join("quad.obj");
    std::fs::write(&quad, "v 0 0 0\nv 1 0 0\nv 1 1 0\nv 0 1 0\nf 1 2 3 4\n").expect("a model");

    let _process = asterune_engine::GpuLease::acquire();

    let host = StudioHost::new(scratch_project("import-keys"));
    for (key, file) in [("a", &triangle), ("b", &quad)] {
        host.invoke(
            "import.open",
            &json!({ "path": file.display().to_string(), "key": key }),
        )
        .expect("open");
    }
    let settled = |payload: &Value| {
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(20);
        loop {
            let state = host.invoke("import.state", payload).expect("state");
            if state["stage"] != json!("reading") {
                return state;
            }
            assert!(
                std::time::Instant::now() < deadline,
                "{payload} never finished"
            );
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
    };
    let first = json!({ "key": "a" });
    let second = json!({ "key": "b" });
    assert_eq!(settled(&first)["name"], json!("tri.obj"));
    let original = settled(&second);
    assert_eq!(
        original["name"],
        json!("quad.obj"),
        "each row keeps its own model"
    );
    assert_eq!(
        host.invoke("import.state", &Value::Null).expect("state")["stage"],
        json!("idle"),
        "and the unnamed one is untouched"
    );

    std::fs::remove_file(&triangle).expect("the open import has already read this file");
    let fit = json!({ "key": "a", "options": { "scale": 1.0, "fit": 10.0 } });
    let planned = settled(&fit);
    assert_eq!(planned["stage"], json!("ready"), "{planned}");
    let longest = planned["size"]
        .as_array()
        .expect("the revised model has a size")
        .iter()
        .map(|value| value.as_f64().expect("a numeric dimension"))
        .fold(0.0, f64::max);
    assert!((longest - 10.0).abs() < 0.01, "{planned}");
    let unchanged = host.invoke("import.state", &fit).expect("state");
    assert_eq!(unchanged["stage"], json!("ready"), "{unchanged}");
    assert_eq!(unchanged["size"], planned["size"]);
    assert_eq!(settled(&second)["size"], original["size"]);

    let refused = host
        .invoke(
            "import.open",
            &json!({ "path": models.join("missing.obj").display().to_string(), "key": "c" }),
        )
        .expect_err("a missing file");
    let state = host
        .invoke("import.state", &json!({ "key": "c" }))
        .expect("state");
    assert_eq!(state["stage"], json!("failed"), "{state}");
    assert_eq!(state["error"], json!(refused.message), "the row says why");

    host.invoke("import.close", &json!({ "key": "a" }))
        .expect("close");
    assert_eq!(
        host.invoke("import.state", &json!({ "key": "a" }))
            .expect("state")["stage"],
        json!("idle")
    );
    assert_eq!(
        settled(&second)["stage"],
        json!("ready"),
        "closing one keeps the other"
    );
    host.invoke("import.close", &Value::Null)
        .expect("close all");
    assert_eq!(
        host.invoke("import.state", &second).expect("state")["stage"],
        json!("idle")
    );

    let _ = std::fs::remove_dir_all(&models);
}

#[test]
fn mixed_import_uses_single_chooser() {
    let _process = asterune_engine::GpuLease::acquire();
    let host = StudioHost::new(scratch_project("import-route"));
    let picked: Vec<String> = [
        "a.glb",
        "b_albedo.png",
        "b_normal.png",
        "c.wav",
        "d.astx",
        "e.vox",
        "f.txt",
    ]
    .iter()
    .map(|name| format!("/picked/{name}"))
    .collect();
    let routed = host
        .invoke(
            "import.route",
            &json!({ "paths": picked, "claims": [".VOX"] }),
        )
        .expect("route");
    let kinds: Vec<&str> = routed["groups"]
        .as_array()
        .unwrap()
        .iter()
        .map(|group| group["kind"].as_str().unwrap())
        .collect();
    assert_eq!(
        kinds,
        vec![
            "model",
            "instances",
            "material",
            "assets",
            "plugin",
            "unsupported"
        ],
        "{routed}"
    );
    assert_eq!(routed["groups"][3]["files"][0]["kind"], json!("audio"));

    assert_eq!(
        host.invoke("import.chosen", &Value::Null).unwrap()["stage"],
        json!("idle")
    );
    *host.model_import.next_choice.borrow_mut() =
        Some(vec![std::path::PathBuf::from("/picked/a.glb")]);
    assert_eq!(
        host.invoke(
            "import.choose",
            &json!({ "filters": [{ "label": "Voxels", "extensions": [".vox"] }] })
        )
        .unwrap()["stage"],
        json!("choosing")
    );
    let chosen = host.invoke("import.chosen", &Value::Null).unwrap();
    assert_eq!(chosen["stage"], json!("chosen"), "{chosen}");
    assert_eq!(chosen["paths"], json!(["/picked/a.glb"]));
    assert_eq!(
        host.invoke("import.chosen", &Value::Null).unwrap()["stage"],
        json!("idle"),
        "an answer is given once"
    );
}

#[test]
fn astx_import_command() {
    use asterune_game_core::instance::{ClassId, InstanceBuilder, InstanceComponent};

    let files = asterune_testkit::scratch_path("import-astx");
    std::fs::create_dir_all(&files).expect("the file directory");
    let mut authored = StudioDocument::blank();
    let world_root = authored
        .arena()
        .iter()
        .find(|node| node.class == ClassId::World)
        .expect("a world")
        .id;
    let folder = authored
        .edit("Insert Folder", |arena| {
            Ok(
                InstanceBuilder::new(ClassId::Folder, "Props", InstanceComponent::None)
                    .parent(world_root)
                    .build(arena),
            )
        })
        .expect("a folder");
    authored
        .edit("Insert Part", |arena| {
            Ok(
                InstanceBuilder::new(ClassId::Object, "Crate", InstanceComponent::None)
                    .parent(folder)
                    .build(arena),
            )
        })
        .expect("a part");
    let file = files.join("Props.astx");
    std::fs::write(
        &file,
        serialize::save_astx_subtree(authored.arena(), folder).unwrap(),
    )
    .expect("the file");
    std::fs::write(files.join("notes.txt"), "not a place").expect("the decoy");

    fn named(host: &StudioHost, name: &str) -> bool {
        host.project
            .borrow()
            .document()
            .arena()
            .iter()
            .any(|node| node.name == name)
    }

    let _process = asterune_engine::GpuLease::acquire();

    let host = StudioHost::new(scratch_project("import-astx"));
    let answer = host
        .invoke(
            "document.command",
            &json!({
                "command": {
                    "command": "importFile", "path": file.display().to_string() },
            }),
        )
        .expect("the file comes in");
    assert_eq!(
        answer["instances"],
        json!(2),
        "the folder and its part: {answer}"
    );
    assert_eq!(
        answer["into"],
        json!(["World"]),
        "World, which holds the scene: {answer}"
    );
    assert!(
        named(&host, "Crate"),
        "the part in the file is in the place"
    );
    host.invoke(
        "document.command",
        &json!({ "command": { "command": "undo" } }),
    )
    .expect("undo");
    assert!(!named(&host, "Crate"), "one Ctrl+Z takes it back out");

    let refused = host
        .invoke(
            "document.command",
            &json!({
                "command": {
                    "command": "importFile", "path": files.join("notes.txt").display().to_string() },
            }),
        )
        .expect_err("a text file holds no instances");
    assert!(refused.message.contains("notes.txt"), "{refused}");

    host.invoke(
        "import.insertFile",
        &json!({ "path": file.display().to_string() }),
    )
    .expect("the Import dialog's Asterune file row");
    let events = host.poll();
    assert!(
        events.iter().any(|event| {
            event["kind"] == "output"
                && event["text"]
                    .as_str()
                    .is_some_and(|text| text.contains("Props.astx") && text.contains("2 instances"))
        }),
        "the console says what came in: {events:?}"
    );
    assert!(named(&host, "Crate"), "and what it holds is in the place");
    assert!(
        events.iter().any(|event| {
            event["kind"] == "imported"
                && event["ids"].as_array().is_some_and(|ids| !ids.is_empty())
        }),
        "the import names what it made: {events:?}"
    );

    let _ = std::fs::remove_dir_all(&files);
}

#[test]
fn import_feature_reads_and_rejects_models() {
    super::tasks::run_feature_spec(include_str!("import_feature.astra"), "import_feature");
}
