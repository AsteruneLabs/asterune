use asterune_game_core::instance::ClassId;

use super::*;
use crate::document::ScriptProperty;

fn project_with(scripts: &[(&str, ClassId, &str)]) -> (StudioProject, Vec<u64>) {
    let root = asterune_testkit::scratch_path("studio-lang");
    let mut project = StudioProject::create(&root, "Scratch").expect("create the scratch project");
    let storage = {
        let document = project.document();
        let arena = document.arena();
        arena.children(document.root()).into_iter().find(|id| {
            arena
                .get(*id)
                .is_some_and(|node| node.class == ClassId::Shared)
        })
    };
    let mut ids = Vec::new();
    for (name, class, source) in scripts {
        let id = project
            .document_mut()
            .insert_instance(*class, storage)
            .expect("insert a script");
        project
            .document_mut()
            .set_script_property(id, ScriptProperty::Source((*source).to_owned()))
            .expect("give it a source");
        project.document_mut().rename(id, *name).expect("name it");
        ids.push(id);
    }
    (project, ids)
}

#[test]
fn completes_and_hovers_across_scene() {
    let (project, ids) = project_with(&[
        (
            "Util",
            ClassId::ModuleScript,
            "local Util = {}\n--- Adds one.\nfunction Util.increment(n: number): number\n\treturn n + 1\nend\nreturn Util\n",
        ),
        (
            "Main",
            ClassId::Script,
            "local Util = require(script.Parent.Util)\nlocal n = Util.increment(1)\n",
        ),
        (
            "Broken",
            ClassId::Script,
            "--!strict\nlocal x: number = \"no\"\nprint(x)\n",
        ),
    ]);
    let host = StudioHost::new(project);
    let main = ids[1];

    let found = host
        .invoke(
            "lang.complete",
            &json!({ "id": main, "line": 2, "column": 16 }),
        )
        .expect("completions");
    let labels: Vec<&str> = found["value"]["items"]
        .as_array()
        .expect("items")
        .iter()
        .filter_map(|item| item["label"].as_str())
        .collect();
    assert!(labels.contains(&"increment"), "{labels:?}");
    assert_eq!(found["value"]["context"], json!("member"));

    let hover = host
        .invoke(
            "lang.hover",
            &json!({ "id": main, "line": 2, "column": 18 }),
        )
        .expect("a hover");
    assert_eq!(
        hover["value"]["code"],
        json!("function Util.increment(n: number): number")
    );
    assert_eq!(hover["value"]["documentation"], json!("Adds one."));
    assert_eq!(hover["value"]["range"]["line"], json!(2));

    host.invoke(
        "lang.sync",
        &json!({ "id": main, "source": "local Util = require(script.Parent.Util)\nlocal s: string = Util.increment(1)\nlocal game = world.\n" }),
    )
    .expect("synced");
    let found = host
        .invoke(
            "lang.complete",
            &json!({ "id": main, "line": 3, "column": 24 }),
        )
        .expect("completions");
    let labels: Vec<&str> = found["value"]["items"]
        .as_array()
        .expect("items")
        .iter()
        .filter_map(|item| item["label"].as_str())
        .collect();
    assert!(
        labels.contains(&"Gravity") || labels.contains(&"Terrain"),
        "world members: {labels:?}"
    );

    let definition = host
        .invoke(
            "lang.definition",
            &json!({ "id": main, "line": 2, "column": 25 }),
        )
        .expect("definition");
    assert_eq!(definition["rows"][0]["kind"], json!("source"));
    assert_eq!(definition["rows"][0]["id"], json!(ids[0]));
    assert_eq!(definition["rows"][0]["line"], json!(3));

    let problems = host
        .invoke("lang.problems", &Value::Null)
        .expect("problems");
    let scripts = problems["scripts"].as_array().expect("grouped by script");
    assert!(
        scripts.iter().all(|script| !script["path"]
            .as_str()
            .unwrap_or_default()
            .starts_with("EngineUI.")),
        "the engine's core scripts stay out: {problems}"
    );
    let broken = scripts
        .iter()
        .find(|script| script["id"] == json!(ids[2]))
        .expect("the broken script is listed");
    assert_eq!(broken["class"], json!("Script"));
    assert_eq!(broken["path"], json!("Shared.Broken"));
    let coded = |code: &str| {
        broken["problems"]
            .as_array()
            .and_then(|problems| {
                problems
                    .iter()
                    .find(|problem| problem["code"] == json!(code))
            })
            .unwrap_or_else(|| panic!("no {code} in {broken}"))
            .clone()
    };
    assert_eq!(coded("type-mismatch")["line"], json!(2));
    let inert = coded("inert-script");
    assert_eq!(inert["severity"], json!("warning"));
    assert!(
        inert["text"]
            .as_str()
            .is_some_and(|text| text.contains("never runs")),
        "a Script in Shared is told it never runs: {inert}"
    );
    assert!(
        problems["errors"].as_u64().unwrap_or_default() >= 1,
        "{problems}"
    );

    let highlights = host
        .invoke("lang.highlights", &json!({ "id": main }))
        .expect("highlights");
    let first = &highlights["lines"]["1"];
    assert_eq!(
        first[0],
        json!({ "column": 1, "length": 5, "kind": "keyword", "modifiers": 0 }),
        "`local` leads line 1: {first}"
    );
    let window = host
        .invoke(
            "lang.highlights",
            &json!({ "id": main, "from": 2, "to": 2 }),
        )
        .expect("highlight window");
    assert_eq!(window["lines"], json!({ "2": highlights["lines"]["2"] }));
}

#[test]
fn renames_across_scripts() {
    let (project, ids) = project_with(&[
        (
            "Util",
            ClassId::ModuleScript,
            "local Util = {}\nfunction Util.increment(n: number): number\n\treturn n + 1\nend\nreturn Util\n",
        ),
        (
            "Main",
            ClassId::Script,
            "local Util = require(script.Parent.Util)\nprint(Util.increment(1))\n",
        ),
    ]);
    let host = StudioHost::new(project);
    let answer = host
        .invoke(
            "lang.rename",
            &json!({ "id": ids[1], "line": 2, "column": 13, "name": "bump" }),
        )
        .expect("renamed");
    let scripts = answer["scripts"].as_array().expect("scripts");
    assert_eq!(scripts.len(), 2, "{answer}");
    let util = scripts
        .iter()
        .find(|script| script["id"] == json!(ids[0]))
        .unwrap();
    assert!(
        util["source"]
            .as_str()
            .unwrap()
            .contains("function Util.bump(n: number)")
    );
}

#[test]
fn rust_build_errors_group_by_file() {
    use asterune_build::native::{Diagnostic, Level};
    let (project, _) = project_with(&[]);
    let root = asterune_fs::canonicalize(project.root()).unwrap();
    let host = StudioHost::new(project);
    host.playtest.borrow_mut().pretend_native_diagnostics(vec![
        Diagnostic {
            level: Level::Error,
            message: "cannot find value `speeed` in this scope".into(),
            code: Some("E0425".into()),
            location: Some((root.join("game/src/shared.rs"), 12, 9)),
            rendered: String::new(),
            end: None,
        },
        Diagnostic {
            level: Level::Warning,
            message: "unused variable: `dt`".into(),
            code: Some("unused_variables".into()),
            location: Some((root.join("game/src/shared.rs"), 4, 5)),
            rendered: String::new(),
            end: None,
        },
        Diagnostic {
            level: Level::Note,
            message: "a note is not a problem".into(),
            code: None,
            location: None,
            rendered: String::new(),
            end: None,
        },
    ]);
    let problems = host.invoke("lang.problems", &Value::Null).unwrap();
    let file = problems["scripts"]
        .as_array()
        .unwrap()
        .iter()
        .find(|group| group["path"] == "game/src/shared.rs")
        .expect("the Rust file is listed");
    assert_eq!(file["class"], "Script", "listed as a script is");
    assert_eq!(file["script"], "shared");
    assert_eq!(file["errors"], 1);
    assert_eq!(file["warnings"], 1);
    assert_eq!(file["problems"][0]["code"], "E0425");
    assert_eq!(file["problems"][0]["line"], 12);
    assert!(problems["errors"].as_u64().unwrap() >= 1);
}

#[test]
fn astra_script_is_formatted_fixed_and_imports_organized() {
    let (project, ids) = project_with(&[(
        "Round",
        ClassId::Script,
        "local Workspace = game:GetService(\"Workspace\")\nlocal Http = game:GetService(\"Http\")\n\nif true then\nprint(Players)\nend\n",
    )]);
    let host = StudioHost::new(project);
    let id = ids[0];
    let formatted = host
        .invoke("lang.format", &json!({ "id": id, "indent": "\t" }))
        .unwrap();
    assert_eq!(
        formatted["text"],
        "local Workspace = game:GetService(\"Workspace\")\nlocal Http = game:GetService(\"Http\")\n\nif true then\n\tprint(Players)\nend\n"
    );
    let organized = host
        .invoke("lang.organizeImports", &json!({ "id": id }))
        .unwrap();
    let organized = organized["text"].as_str().unwrap();
    assert!(
        organized.starts_with("local Http = game:GetService(\"Http\")\nlocal Workspace"),
        "{organized}"
    );
    let fixes = host
        .invoke(
            "lang.actions",
            &json!({ "id": id, "line": 5, "column": 7, "endLine": 5, "endColumn": 7 }),
        )
        .unwrap();
    let fetch = fixes["rows"]
        .as_array()
        .unwrap()
        .iter()
        .find(|fix| fix["title"] == "Get the Players service")
        .unwrap_or_else(|| panic!("{fixes}"));
    assert_eq!(
        fetch["edits"][0]["line"], 3,
        "after the services it already gets"
    );
}

#[test]
fn astra_local_shows_inferred_type() {
    let (project, ids) = project_with(&[(
        "Speed",
        ClassId::Script,
        "local speed = 4\nlocal name: string = \"x\"\nlocal _hidden = true\nfor index = 1, 3 do end\n",
    )]);
    let host = StudioHost::new(project);
    let hints = host
        .invoke("lang.inlays", &json!({ "id": ids[0], "from": 1, "to": 10 }))
        .unwrap();
    assert_eq!(hints["lines"]["1"], "speed: number", "{hints}");
    assert!(hints["lines"]["2"].is_null(), "annotated: {hints}");
    assert!(hints["lines"]["3"].is_null(), "named unused: {hints}");
    assert_eq!(hints["lines"]["4"], "index: number", "{hints}");
}

#[test]
fn pending_language_replies_wait_for_editor() {
    use std::cell::Cell;

    use asterune_game_core::{HostFailure, ScriptHost, ScriptLogLevel, World, WorldRef};

    #[derive(Default)]
    struct Replay {
        calls: Cell<usize>,
        current_calls: Cell<usize>,
        finished: Cell<usize>,
    }

    impl HostBridge for Replay {
        fn invoke(&self, wire: &str, payload: &Value) -> Result<Value, HostFailure> {
            match wire {
                "lang.highlights" => Ok(json!({ "kind": "pending" })),
                "lang.complete" => {
                    assert_eq!(payload["line"], 3);
                    assert_eq!(payload["column"], 7);
                    let calls = self.calls.get() + 1;
                    self.calls.set(calls);
                    if payload["id"] == 1 {
                        return Ok(json!({ "kind": "pending" }));
                    }
                    let current_calls = self.current_calls.get() + 1;
                    self.current_calls.set(current_calls);
                    if current_calls == 1 {
                        return Ok(json!({ "kind": "pending" }));
                    }
                    Ok(json!({
                        "kind": "done",
                        "value": {
                            "line": 3, "column": 7, "endLine": 3, "endColumn": 7,
                            "items": [{
                                "label": "print", "kind": "function", "insert": "print($0)",
                                "sort": "print", "deprecated": false,
                                "edits": [{ "line": 1, "column": 1, "endLine": 1, "endColumn": 1, "text": "-- import\n" }],
                            }],
                            "context": "name",
                        },
                    }))
                }
                "lang.sync" => {
                    match payload["id"].as_u64() {
                        Some(1) => assert_eq!(payload["source"], "cancelled"),
                        Some(2) => assert_eq!(payload["source"], "completed"),
                        id => panic!("unexpected completion marker {id:?}"),
                    }
                    self.finished.set(self.finished.get() + 1);
                    Ok(Value::Null)
                }
                other if other.starts_with("lang.") => {
                    panic!("unexpected language request {other}")
                }
                other => Err(HostFailure::new(
                    "unavailable",
                    format!("{other} is outside the replay"),
                )),
            }
        }
    }

    fn run_checked(host: &ScriptHost, source: &str, name: &str) {
        host.run_internal(source, name).expect("execute the spec");
        for log in host.drain_logs() {
            assert_ne!(log.level, ScriptLogLevel::Error, "{}", log.message);
        }
    }

    let mut world = World::new();
    crate::studio_assets::install_modules(&mut world);
    let host = ScriptHost::new_studio(WorldRef::new(world), "language replay").unwrap();
    let replay = Rc::new(Replay::default());
    host.set_host_bridge(replay.clone())
        .expect("install the replay");
    run_checked(
        &host,
        include_str!("language_feature.astra"),
        "language_feature",
    );
    assert_eq!(replay.calls.get(), 2, "both questions yielded on pending");
    assert_eq!(replay.finished.get(), 0);
    host.step(1.0 / 30.0);
    run_checked(&host, "", "language replay completion");
    assert_eq!(replay.finished.get(), 2, "both language questions finished");
    assert_eq!(
        replay.calls.get(),
        3,
        "only one pending question was retried"
    );
}

#[test]
fn unchanged_problem_digest_returns_cached_status() {
    let (project, ids) = project_with(&[(
        "Broken",
        ClassId::Script,
        "--!strict\nlocal x: number = \"no\"\nprint(x)\n",
    )]);
    let host = StudioHost::new(project);
    let first = host.invoke("lang.problems", &Value::Null).unwrap();
    let digest = first["digest"].as_str().expect("a digest").to_owned();
    assert!(!first["scripts"].as_array().unwrap().is_empty());

    let again = host
        .invoke("lang.problems", &json!({ "since": digest }))
        .unwrap();
    assert_eq!(again["same"], json!(true));
    assert_eq!(again["scripts"], json!([]));
    assert_eq!(again["errors"], first["errors"]);

    host.invoke(
        "document.command",
        &json!({ "command": { "command": "setProperty", "id": ids[0], "name": "Source", "value": "--!strict\nlocal x: number = 1\nprint(x)\n" } }),
    )
    .unwrap();
    let fixed = host
        .invoke("lang.problems", &json!({ "since": digest }))
        .unwrap();
    assert_ne!(fixed["same"], json!(true), "the fix changes the problems");
    assert_ne!(fixed["digest"], json!(digest));
}

#[test]
fn pending_problem_updates_are_throttled() {
    let scripts: Vec<(String, String)> = (0..12)
        .map(|index| {
            (
                format!("Broken{index}"),
                format!("--!strict\nlocal x{index}: number = \"no\"\nprint(x{index})\n"),
            )
        })
        .collect();
    let named: Vec<(&str, ClassId, &str)> = scripts
        .iter()
        .map(|(name, source)| (name.as_str(), ClassId::Script, source.as_str()))
        .collect();
    let (project, _) = project_with(&named);
    let host = StudioHost::new(project);
    let tiny = json!({ "budget": 0.0 });
    let first = host.invoke("lang.problems", &tiny).unwrap();
    assert_eq!(first["pending"], json!(true), "one script per call");
    let digest = first["digest"].clone();
    let held = host
        .invoke("lang.problems", &json!({ "budget": 0.0, "since": digest }))
        .unwrap();
    assert_eq!(
        held["same"],
        json!(true),
        "checking goes on, the list waits"
    );
    assert_eq!(held["pending"], json!(true));
    let other = host
        .invoke(
            "lang.problems",
            &json!({ "budget": 0.0, "since": "0123456789abcdef" }),
        )
        .unwrap();
    assert_ne!(other["same"], json!(true), "{other}");
    assert!(
        other["errors"].as_u64().unwrap() > 0,
        "what is known so far is sent: {other}"
    );

    let mut last = held;
    for _ in 0..40 {
        last = host.invoke("lang.problems", &tiny).unwrap();
        if last["pending"] != json!(true) {
            break;
        }
    }
    assert_eq!(last["pending"], json!(false));
    assert_eq!(last["errors"], json!(12), "every script checked: {last}");
}

#[test]
fn problems_follow_renames_inserts_and_deletes() {
    let (project, ids) = project_with(&[
        ("Util", ClassId::ModuleScript, "return { value = 1 }\n"),
        (
            "Main",
            ClassId::ModuleScript,
            "--!strict\nlocal name: string = require(script.Parent.Util).value\nreturn name\n",
        ),
        (
            "Broken",
            ClassId::ModuleScript,
            "--!strict\nlocal x: number = \"no\"\nreturn x\n",
        ),
    ]);
    let host = StudioHost::new(project);
    let codes = |host: &StudioHost, id: u64| -> Vec<String> {
        let problems = host.invoke("lang.problems", &Value::Null).unwrap();
        problems["scripts"]
            .as_array()
            .unwrap()
            .iter()
            .filter(|group| group["id"] == json!(id))
            .flat_map(|group| group["problems"].as_array().unwrap().iter())
            .filter_map(|problem| problem["code"].as_str().map(str::to_owned))
            .collect()
    };
    let mismatch = |host: &StudioHost| codes(host, ids[1]).contains(&"type-mismatch".to_owned());
    assert!(mismatch(&host), "Util's number is not a string");
    assert!(!codes(&host, ids[2]).is_empty());

    host.project
        .borrow_mut()
        .document_mut()
        .rename(ids[0], "Tools")
        .unwrap();
    assert!(
        !mismatch(&host),
        "Util is gone by that name: nothing is known of it"
    );
    host.project
        .borrow_mut()
        .document_mut()
        .rename(ids[0], "Util")
        .unwrap();
    assert!(mismatch(&host), "and back");

    host.project
        .borrow_mut()
        .document_mut()
        .delete(vec![ids[2]])
        .unwrap();
    assert!(
        codes(&host, ids[2]).is_empty(),
        "a deleted script has no problems"
    );

    let added = {
        let mut project = host.project.borrow_mut();
        let document = project.document_mut();
        let shared = document.arena().get(ids[0]).and_then(|node| node.parent);
        let added = document
            .insert_instance(ClassId::ModuleScript, shared)
            .unwrap();
        document
            .set_script_property(
                added,
                ScriptProperty::Source("--!strict\nlocal y: string = 1\nreturn y\n".to_owned()),
            )
            .unwrap();
        added
    };
    assert!(
        !codes(&host, added).is_empty(),
        "an added script is checked"
    );
}

#[test]
fn large_delete_and_undo_keeps_unrelated_analyses() {
    let (project, ids) = project_with(&[
        ("Util", ClassId::ModuleScript, "return { value = 1 }\n"),
        (
            "Main",
            ClassId::ModuleScript,
            "--!strict\nlocal name: string = require(script.Parent.Util).value\nreturn name\n",
        ),
    ]);
    let host = StudioHost::new(project);
    let junk = {
        let mut project = host.project.borrow_mut();
        let document = project.document_mut();
        let junk = document.insert_instance(ClassId::Folder, None).unwrap();
        document
            .edit("junk", |arena| {
                for index in 0..2000 {
                    let part = arena.allocate(
                        ClassId::Folder,
                        format!("Junk{index}"),
                        InstanceComponent::None,
                    );
                    arena
                        .set_parent(part, Some(junk))
                        .map_err(|error| anyhow::anyhow!("{error}"))?;
                }
                Ok(())
            })
            .unwrap();
        junk
    };
    let problems = |host: &StudioHost| host.invoke("lang.problems", &Value::Null).unwrap();
    problems(&host);
    let before = host.held_analysis(ids[1]).expect("Main was checked");

    host.project
        .borrow_mut()
        .document_mut()
        .delete(vec![junk])
        .unwrap();
    problems(&host);
    let after_delete = host.held_analysis(ids[1]).unwrap();
    assert!(
        std::sync::Arc::ptr_eq(&before, &after_delete),
        "nothing Main reads changed"
    );

    host.project.borrow_mut().document_mut().undo().unwrap();
    let reply = problems(&host);
    assert!(std::sync::Arc::ptr_eq(
        &before,
        &host.held_analysis(ids[1]).unwrap()
    ));
    assert!(
        reply["scripts"]
            .as_array()
            .unwrap()
            .iter()
            .any(|group| group["id"] == json!(ids[1])),
        "Main's mismatch is still found: {reply}"
    );
}

#[test]
fn packages_follow_shared_asterune_folder() {
    let (project, ids) = project_with(&[(
        "Main",
        ClassId::ModuleScript,
        "--!strict\nlocal runtime = require(game.Shared.Asterune.Runtime)\nreturn runtime\n",
    )]);
    let host = StudioHost::new(project);
    let problems = |host: &StudioHost| -> Vec<String> {
        let reply = host.invoke("lang.problems", &Value::Null).unwrap();
        reply["scripts"]
            .as_array()
            .unwrap()
            .iter()
            .filter(|group| group["id"] == json!(ids[0]))
            .flat_map(|group| group["problems"].as_array().unwrap().iter())
            .map(|problem| problem.to_string())
            .collect()
    };
    assert!(problems(&host).is_empty(), "{:?}", problems(&host));
    let folder = {
        let mut project = host.project.borrow_mut();
        let document = project.document_mut();
        let shared = document.arena().get(ids[0]).and_then(|node| node.parent);
        let folder = document.insert_instance(ClassId::Folder, shared).unwrap();
        document.rename(folder, "Asterune").unwrap();
        folder
    };
    assert!(
        problems(&host).is_empty(),
        "a folder of the game's own takes the packages: {:?}",
        problems(&host)
    );
    host.project
        .borrow_mut()
        .document_mut()
        .rename(folder, "Tools")
        .unwrap();
    assert!(
        problems(&host).is_empty(),
        "and lets them go: {:?}",
        problems(&host)
    );
}
