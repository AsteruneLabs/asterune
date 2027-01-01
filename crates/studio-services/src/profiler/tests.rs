use serde_json::{Value, json};

use super::fixture::populate as fixture;
use super::model::{Store, profile_record};
use super::query::{Snapshot, snapshot};
use super::{Range, chrome_trace, read_capture, write_capture};

const PREFIX: &str = "\u{1e}asterune-log feed ";

#[test]
#[ignore = "manual query timing; run with --ignored --nocapture"]
fn profile_query_benchmark() {
    let mut store = Store {
        history_seconds: 10_000.0,
        ..Store::default()
    };
    fixture(&mut store, "Client", 20_000);
    fixture(&mut store, "Baseline", 20_000);
    for kind in ["calltree", "flame", "scripts"] {
        let request: Snapshot = serde_json::from_value(json!({
            "source":"Client", "baseline":"Baseline",
            "view":{"follow":true,"seconds":10000},
            "detail":{"kind":kind,"expandHot":true},
        }))
        .unwrap();
        let started = std::time::Instant::now();
        for _ in 0..20 {
            std::hint::black_box(snapshot(&store, &request));
        }
        eprintln!(
            "{kind}: {:.2} ms/query (20,000 selected + 20,000 baseline frames)",
            started.elapsed().as_secs_f64() * 1000.0 / 20.0
        );
    }
}

fn ask(store: &Store, request: Value) -> Value {
    let request: Snapshot = serde_json::from_value(request).unwrap();
    serde_json::to_value(snapshot(store, &request)).unwrap()
}

#[test]
fn equal_cost_samples_use_stable_semantic_order() {
    use super::model::Function;
    let mut store = Store::default();
    fixture(&mut store, "Client", 1);
    let source = store.source_mut("Client");
    std::sync::Arc::make_mut(&mut source.epochs[0]).functions =
        ["Script.C", "Script.B", "Script.A"]
            .into_iter()
            .flat_map(|source| {
                [2, 1].map(|line| Function {
                    name: "work".into(),
                    source: source.into(),
                    line,
                    kind: "lua".into(),
                })
            })
            .collect();
    std::sync::Arc::make_mut(&mut source.epochs[0]).nodes =
        (1..=6).map(|function| [0, function]).collect();
    std::sync::Arc::make_mut(&mut source.epochs[0]).labels =
        vec!["C".into(), "B".into(), "A".into()];
    std::sync::Arc::make_mut(&mut source.frames[0].wire).s =
        (1..=6).map(|id| (id, 1_000.0, 1)).collect();
    std::sync::Arc::make_mut(&mut source.frames[0].wire).l = (1..=6)
        .map(|id| (id, if id % 2 == 0 { 1 } else { 2 }, 1_000.0))
        .collect();
    std::sync::Arc::make_mut(&mut source.frames[0].wire).m =
        (1..=3).map(|id| (id, 1_000.0, 1)).collect();
    for _ in 0..8 {
        let calls = ask(&store, json!({"detail":{"kind":"calltree"}}));
        for field in ["rows", "functions"] {
            let keys: Vec<_> = calls["detail"]["view"][field]
                .as_array()
                .unwrap()
                .iter()
                .map(|row| {
                    (
                        row["source"].as_str().unwrap(),
                        row["line"].as_i64().unwrap(),
                    )
                })
                .collect();
            assert_eq!(
                keys,
                [
                    ("Script.A", 1),
                    ("Script.A", 2),
                    ("Script.B", 1),
                    ("Script.B", 2),
                    ("Script.C", 1),
                    ("Script.C", 2)
                ]
            );
        }
        let scripts = ask(&store, json!({"detail":{"kind":"scripts"}}));
        let sources: Vec<_> = scripts["detail"]["view"]["scripts"]
            .as_array()
            .unwrap()
            .iter()
            .map(|row| row["source"].as_str().unwrap())
            .collect();
        assert_eq!(sources, ["Script.A", "Script.B", "Script.C"]);
        for row in scripts["detail"]["view"]["scripts"].as_array().unwrap() {
            assert_eq!(
                row["hottest"]["line"], 1,
                "equal-cost functions choose the first semantic key"
            );
        }
        let lines: Vec<_> = scripts["detail"]["view"]["lines"]
            .as_array()
            .unwrap()
            .iter()
            .map(|row| {
                (
                    row["source"].as_str().unwrap(),
                    row["line"].as_u64().unwrap(),
                )
            })
            .collect();
        assert_eq!(
            lines,
            [
                ("Script.A", 1),
                ("Script.A", 2),
                ("Script.B", 1),
                ("Script.B", 2),
                ("Script.C", 1),
                ("Script.C", 2)
            ]
        );
        let scopes = ask(&store, json!({"detail":{"kind":"scopes"}}));
        let labels: Vec<_> = scopes["detail"]["view"]["rows"]
            .as_array()
            .unwrap()
            .iter()
            .map(|row| row["label"].as_str().unwrap())
            .collect();
        assert_eq!(labels, ["A", "B", "C"]);
    }
}

#[test]
fn capture_and_trace_match_reversed_viewer_selection() {
    let mut store = Store::default();
    fixture(&mut store, "Client", 20);
    let range = Range { from: 11, to: 3 };
    let answer = ask(
        &store,
        json!({"selection":{"from":range.from,"to":range.to}}),
    );
    assert_eq!(answer["summary"]["frames"], 9);
    let root = asterune_testkit::scratch("profile-selection");
    let path = root.join("selected.asprof");
    let source = store.source("Client").unwrap();
    assert_eq!(write_capture(source, Some(range), None, &path).unwrap(), 9);
    let capture = read_capture(&path).unwrap();
    assert_eq!(capture.frames.first().unwrap().2, *source.frames[2].wire);
    assert_eq!(capture.frames.last().unwrap().2, *source.frames[10].wire);
    assert_eq!(
        chrome_trace(source, Some(range)),
        chrome_trace(source, Some(Range { from: 3, to: 11 }))
    );
    std::fs::remove_dir_all(root).unwrap();
}

#[test]
fn duplicate_scope_labels_merge_time_per_frame() {
    let mut store = Store::default();
    fixture(&mut store, "Client", 2);
    let source = store.source_mut("Client");
    std::sync::Arc::make_mut(&mut source.epochs[0]).labels =
        vec!["Same scope".into(), "Same scope".into()];
    std::sync::Arc::make_mut(&mut source.frames[0].wire).m = vec![(1, 1_000.0, 1), (2, 2_000.0, 2)];
    std::sync::Arc::make_mut(&mut source.frames[1].wire).m = vec![(1, 500.0, 1)];
    let answer = ask(&store, json!({"detail":{"kind":"scopes"}}));
    let row = &answer["detail"]["view"]["rows"][0];
    assert_eq!(row["total"], 3.5);
    assert_eq!(row["frames"], 2);
    assert_eq!(row["calls"], 4);
    assert_eq!(
        row["max"], 3.0,
        "the maximum is the combined time of one frame"
    );
}

#[test]
fn snapshots_refresh_samples_for_each_source_and_selection() {
    let mut store = Store::default();
    fixture(&mut store, "A", 2);
    fixture(&mut store, "B", 1);
    std::sync::Arc::make_mut(&mut store.source_mut("A").frames[0].wire).s = vec![(1, 1_000.0, 1)];
    std::sync::Arc::make_mut(&mut store.source_mut("A").frames[1].wire).s = vec![(1, 2_000.0, 1)];
    std::sync::Arc::make_mut(&mut store.source_mut("B").frames[0].wire).s = vec![(1, 9_000.0, 1)];
    for kind in ["calltree", "scripts"] {
        let request = |source: &str, seq| {
            json!({
                "source":source,"baseline":"B","selection":{"from":seq,"to":seq},"detail":{"kind":kind},
            })
        };
        assert_eq!(
            ask(&store, request("A", 1))["detail"]["view"]["totalMs"],
            1.0
        );
        assert_eq!(
            ask(&store, request("A", 2))["detail"]["view"]["totalMs"],
            2.0
        );
        assert_eq!(
            ask(&store, request("B", 1))["detail"]["view"]["totalMs"],
            9.0
        );
        std::sync::Arc::make_mut(&mut store.source_mut("A").frames[0].wire).s =
            vec![(1, 3_000.0, 1)];
        let refreshed = ask(&store, request("A", 1));
        assert_eq!(refreshed["detail"]["view"]["totalMs"], 3.0);
        assert_eq!(refreshed["baseline"]["summary"]["astraMs"], 9.0);
        std::sync::Arc::make_mut(&mut store.source_mut("A").frames[0].wire).s =
            vec![(1, 1_000.0, 1)];
    }
}

#[test]
fn parser_distinguishes_profile_lines() {
    assert!(profile_record("hello", PREFIX).is_none());
    assert!(profile_record(&format!("{PREFIX}{{\"schedule\":{{}}}}"), PREFIX).is_none());
    assert!(
        profile_record(
            "\u{1e}asterune-log other {\"profile\":{\"epoch\":1}}",
            PREFIX
        )
        .is_none(),
        "another run's token"
    );
    assert!(profile_record(&format!("{PREFIX}{{\"profile\":{{\"epoch\":1}}}}"), PREFIX).is_some());
}

#[test]
fn timeline_buckets_use_worst_frame() {
    let mut store = Store::default();
    fixture(&mut store, "Client", 600);
    let answer = ask(
        &store,
        json!({ "view": { "follow": true, "seconds": 5.0, "buckets": 100, "budgetMs": 16.667 } }),
    );
    assert_eq!(answer["source"], "Client");
    let timeline = &answer["timeline"];
    let buckets = timeline["buckets"].as_array().unwrap();
    assert_eq!(buckets.len(), 100);
    let count = timeline["count"].as_u64().unwrap();
    assert!((280..=320).contains(&count), "about 5 s of 60 fps: {count}");
    assert_eq!(timeline["to"], timeline["last"]);
    assert_eq!(buckets[0]["cats"].as_array().unwrap().len(), 10);
    let hitch = buckets
        .iter()
        .max_by(|left, right| {
            left["value"]
                .as_f64()
                .unwrap()
                .total_cmp(&right["value"].as_f64().unwrap())
        })
        .unwrap();
    assert!(
        hitch["value"].as_f64().unwrap() > 20.0,
        "the hitch shows: {hitch}"
    );
    let shares: f64 = hitch["cats"]
        .as_array()
        .unwrap()
        .iter()
        .map(|value| value.as_f64().unwrap())
        .sum();
    assert!(
        (shares - hitch["value"].as_f64().unwrap()).abs() < 0.05,
        "a bar's categories add up to it: {shares} vs {}",
        hitch["value"]
    );
    let summary = &answer["summary"];
    assert!(summary["fps"].as_f64().unwrap() > 50.0);
    assert!(summary["hitches"].as_u64().unwrap() >= 1);
    assert!(summary["interval"]["p99"].as_f64().unwrap() > 16.0);
    assert!(summary["astraMs"].as_f64().unwrap() > 1.0);
    assert_eq!(summary["astraHeap"]["peak"], summary["astraHeap"]["latest"]);
}

#[test]
fn history_drops_oldest_frames() {
    let mut store = Store::default();
    store.set_history(5.0);
    fixture(&mut store, "Client", 600);
    let source = store.source("Client").unwrap();
    let seconds = (source.frames.back().unwrap().at - source.frames.front().unwrap().at) / 1_000.0;
    assert!(seconds <= 5.0, "{seconds}");
    assert!(source.first_seq().unwrap() > 1);
    assert_eq!(source.last_seq(), Some(600));
}

#[test]
fn expired_selection_returns_empty_frame_detail() {
    let mut store = Store::default();
    store.set_history(5.0);
    fixture(&mut store, "Client", 600);
    let answer = ask(
        &store,
        json!({
            "selection": { "from": 1, "to": 10 }, "detail": { "kind": "frame" },
        }),
    );
    assert!(answer["summary"].is_null());
    assert!(answer["detail"].is_null());
}

#[test]
fn hitch_detection_includes_offscreen_nonpeak_frames() {
    let mut store = Store::default();
    fixture(&mut store, "Client", 80);
    let source = store.source_mut("Client");
    std::sync::Arc::make_mut(&mut source.frames[70].wire).dt = 100.0;
    std::sync::Arc::make_mut(&mut source.frames[79].wire).dt = 50.0;
    let answer = ask(
        &store,
        json!({
            "view": { "buckets": 8, "budgetMs": 16.0, "after": 79 },
        }),
    );
    let timeline = &answer["timeline"];
    assert_eq!(timeline["buckets"][7]["worst"], 71);
    assert_eq!(timeline["newHitch"], json!({ "seq": 80, "value": 50.0 }));
    let caught = ask(&store, json!({ "view": { "after": 80 } }));
    assert!(caught["timeline"]["newHitch"].is_null());
    let source = store.source_mut("Client");
    std::sync::Arc::make_mut(&mut source.frames[70].wire).dt = 16.0;
    std::sync::Arc::make_mut(&mut source.frames[79].wire).dt = 16.0;
    std::sync::Arc::make_mut(&mut source.frames[20].wire).dt = 50.0;
    let answer = ask(
        &store,
        json!({ "view": { "follow": true, "seconds": 0.25, "after": 20 } }),
    );
    assert!(answer["timeline"]["from"].as_u64().unwrap() > 21);
    assert_eq!(
        answer["timeline"]["newHitch"],
        json!({ "seq": 21, "value": 50.0 })
    );
}

#[test]
fn history_prunes_epochs_and_preserves_current_dictionary() {
    let mut store = Store::default();
    store.set_history(5.0);
    fixture(&mut store, "Client", 1);
    let header = serde_json::to_value(
        &store
            .source("Client")
            .unwrap()
            .layout
            .as_ref()
            .unwrap()
            .header,
    )
    .unwrap();
    let batch = serde_json::from_value(json!({
        "epoch": 2, "header": header,
        "dict": { "labels": [[1, "new scope"]] },
        "frames": [{ "i": 2, "t": 6000.0, "dt": 16.0, "cpu": 1.0, "m": [[1, 1000.0, 1]] }],
    }))
    .unwrap();
    store.ingest("Client", batch);
    let source = store.source("Client").unwrap();
    assert_eq!(source.epochs.len(), 1);
    assert_eq!(source.epochs[0].number, 2);
    assert_eq!(source.frames[0].epoch, 0);
    assert_eq!(
        ask(&store, json!({ "detail": { "kind": "scopes" } }))["detail"]["view"]["rows"][0]["label"],
        "new scope"
    );
    store.clear(Some("Client"));
    store.ingest("Client", serde_json::from_value(json!({
        "epoch": 2, "frames": [{ "i": 3, "t": 6016.0, "dt": 16.0, "cpu": 1.0, "m": [[1, 500.0, 1]] }],
    })).unwrap());
    assert_eq!(
        ask(&store, json!({ "detail": { "kind": "scopes" } }))["detail"]["view"]["rows"][0]["label"],
        "new scope"
    );
}

#[test]
fn recursive_samples_aggregate_once_across_epochs() {
    let mut store = Store::default();
    fixture(&mut store, "Client", 1);
    let source = store.source_mut("Client");
    std::sync::Arc::make_mut(&mut source.epochs[0]).nodes = vec![[0, 5], [1, 5]];
    let mut epoch = source.epochs[0].clone();
    std::sync::Arc::make_mut(&mut epoch).number = 2;
    std::sync::Arc::make_mut(&mut epoch).functions[4].name = "other".into();
    source.epochs.push(epoch);
    let mut frame = source.frames[0].clone();
    source.frames.clear();
    for seq in 1..=4 {
        frame.seq = seq;
        frame.epoch = if seq <= 2 { 0 } else { 1 };
        std::sync::Arc::make_mut(&mut frame.wire).s = vec![(1, 250.0, 1), (2, 750.0, 3)];
        source.frames.push_back(frame.clone());
    }
    for mode in ["top-down", "bottom-up"] {
        let answer = ask(
            &store,
            json!({ "detail": { "kind": "calltree", "mode": mode } }),
        );
        assert_eq!(answer["detail"]["view"]["totalMs"], 4.0);
        let functions = answer["detail"]["view"]["functions"].as_array().unwrap();
        assert_eq!(functions.len(), 2);
        for function in functions {
            assert_eq!(function["own"], 2.0);
            assert_eq!(function["total"], 2.0);
            assert_eq!(function["samples"], 8);
            assert_eq!(function["perFrame"], 0.5);
        }
    }
    let answer = ask(&store, json!({ "detail": { "kind": "scripts" } }));
    assert_eq!(answer["detail"]["view"]["scripts"][0]["own"], 4.0);
    assert_eq!(answer["detail"]["view"]["scripts"][0]["total"], 4.0);
}

#[test]
fn breakdown_opens_at_requested_location() {
    let mut store = Store::default();
    fixture(&mut store, "Client", 300);
    let request = |open: Value| {
        json!({
            "view": { "follow": true, "seconds": 60.0 },
            "detail": { "kind": "breakdown", "open": open, "sort": "time" },
        })
    };
    let closed = ask(&store, request(json!([])));
    let rows = closed["detail"]["view"]["rows"].as_array().unwrap();
    assert!(rows.iter().all(|row| row["depth"] == 0), "{rows:?}");
    assert_eq!(rows[0]["id"], "update", "the costliest first");
    let open = ask(&store, request(json!(["update", "stage.Simulation"])));
    let rows = open["detail"]["view"]["rows"].as_array().unwrap();
    let physics = rows
        .iter()
        .find(|row| row["id"] == "sys.physics")
        .expect("opened");
    assert_eq!(physics["depth"], 2);
    assert_eq!(physics["category"], "physics");
    assert!(physics["max"].as_f64().unwrap() > 28.0);
    assert!(open["detail"]["view"]["gpu"].as_array().unwrap().len() == 5);
}

#[test]
fn frame_tracks_use_contiguous_layout() {
    let mut store = Store::default();
    fixture(&mut store, "Client", 300);
    let answer = ask(
        &store,
        json!({ "view": { "follow": true, "seconds": 60.0 }, "frame": 201, "detail": { "kind": "frame" } }),
    );
    let detail = &answer["detail"]["view"];
    assert_eq!(detail["seq"], 201);
    let cpu = detail["cpu"].as_array().unwrap();
    let span = |id: &str| cpu.iter().find(|span| span["id"] == id).unwrap().clone();
    assert_eq!(span("update")["start"], 0.0);
    let scene = span("scene");
    assert!(
        (scene["start"].as_f64().unwrap() - span("update")["ms"].as_f64().unwrap()).abs() < 1e-3,
        "scene begins where update ends"
    );
    let physics = span("sys.physics");
    let simulation = span("stage.Simulation");
    assert_eq!(
        physics["start"], simulation["start"],
        "the first child starts with its parent"
    );
    assert_eq!(detail["gpu"].as_array().unwrap().len(), 5);
    assert_eq!(detail["scopes"][1]["label"], "Pathfinding");
    assert_eq!(detail["previous"], 200);
    assert_eq!(detail["next"], 202);
    assert_eq!(detail["functions"][0]["name"], "steer");
}

#[test]
fn call_tree_folds_samples_top_down_and_bottom_up() {
    let mut store = Store::default();
    fixture(&mut store, "Client", 180);
    let top = ask(
        &store,
        json!({ "view": { "follow": true, "seconds": 60.0 }, "detail": { "kind": "calltree", "expandHot": true } }),
    );
    let detail = &top["detail"]["view"];
    let rows = detail["rows"].as_array().unwrap();
    assert_eq!(
        rows[0]["source"], "Script.EnemyDirector",
        "the busiest script first"
    );
    let opened = detail["opened"].as_array().unwrap();
    assert!(opened.len() >= 2, "the hot path opens: {opened:?}");
    let find_path = rows
        .iter()
        .find(|row| row["name"] == "findPath")
        .expect("hot path shown");
    assert_eq!(find_path["depth"], 2);
    let mut open: Vec<Value> = opened.clone();
    open.push(find_path["key"].clone());
    let deeper = ask(
        &store,
        json!({ "view": { "follow": true, "seconds": 60.0 }, "detail": { "kind": "calltree", "open": open } }),
    );
    let raycast = deeper["detail"]["view"]["rows"]
        .as_array()
        .unwrap()
        .iter()
        .find(|row| row["name"] == "Raycast")
        .cloned()
        .expect("and all the way to the engine call");
    assert_eq!(raycast["depth"], 3);
    assert_eq!(raycast["kind"], "native");
    assert!(detail["functions"][0]["own"].as_f64().unwrap() > 0.0);

    let bottom = ask(
        &store,
        json!({ "view": { "follow": true, "seconds": 60.0 }, "detail": { "kind": "calltree", "mode": "bottom-up" } }),
    );
    let rows = bottom["detail"]["view"]["rows"].as_array().unwrap();
    assert!(rows.iter().all(|row| row["depth"] == 0));
    let leaves: Vec<&str> = rows
        .iter()
        .map(|row| row["name"].as_str().unwrap())
        .collect();
    assert!(
        leaves.contains(&"Raycast") && leaves.contains(&"steer"),
        "{leaves:?}"
    );
    let key = rows.iter().find(|row| row["name"] == "Raycast").unwrap()["key"]
        .as_str()
        .unwrap()
        .to_owned();
    let callers = ask(
        &store,
        json!({ "view": { "follow": true, "seconds": 60.0 }, "detail": { "kind": "calltree", "mode": "bottom-up", "open": [key] } }),
    );
    let rows = callers["detail"]["view"]["rows"].as_array().unwrap();
    let caller = rows
        .iter()
        .find(|row| row["depth"] == 1)
        .expect("its caller");
    assert_eq!(caller["name"], "findPath");

    let searched = ask(
        &store,
        json!({ "view": { "follow": true, "seconds": 60.0 }, "detail": { "kind": "calltree", "query": "lerp" } }),
    );
    let rows = searched["detail"]["view"]["rows"].as_array().unwrap();
    let names: Vec<&str> = rows
        .iter()
        .map(|row| row["name"].as_str().unwrap())
        .collect();
    assert_eq!(
        names,
        ["", "follow", "lerp"],
        "the match and the path to it"
    );
    assert_eq!(rows[2]["match"], true);
}

#[test]
fn flame_graph_nests_and_zooms() {
    let mut store = Store::default();
    fixture(&mut store, "Client", 180);
    let answer = ask(
        &store,
        json!({ "view": { "follow": true, "seconds": 60.0 }, "detail": { "kind": "flame" } }),
    );
    let rects = answer["detail"]["view"]["rects"].as_array().unwrap();
    let roots: f64 = rects
        .iter()
        .filter(|rect| rect["depth"] == 0)
        .map(|rect| rect["width"].as_f64().unwrap())
        .sum();
    assert!((roots - 1.0).abs() < 0.01, "roots span the width: {roots}");
    let director = rects
        .iter()
        .find(|rect| rect["source"] == "Script.EnemyDirector" && rect["depth"] == 0)
        .unwrap();
    let key = director["key"].as_str().unwrap().to_owned();
    let zoomed = ask(
        &store,
        json!({ "view": { "follow": true, "seconds": 60.0 }, "detail": { "kind": "flame", "focus": key } }),
    );
    let detail = &zoomed["detail"]["view"];
    assert_eq!(detail["focus"], key.as_str());
    assert_eq!(
        detail["rects"][0]["width"], 1.0,
        "the focus fills the width"
    );
    assert_eq!(detail["crumbs"].as_array().unwrap().len(), 1);
}

#[test]
fn script_timings_include_line_costs() {
    let mut store = Store::default();
    fixture(&mut store, "Client", 180);
    let answer = ask(
        &store,
        json!({ "view": { "follow": true, "seconds": 60.0 }, "detail": { "kind": "scripts" } }),
    );
    let detail = &answer["detail"]["view"];
    let scripts = detail["scripts"].as_array().unwrap();
    let path = scripts
        .iter()
        .find(|script| script["source"] == "ModuleScript.Pathfinding")
        .expect("a module that did work");
    assert!(
        path["native"].as_f64().unwrap() > 0.0,
        "its Raycasts are engine time it asked for"
    );
    let director = scripts
        .iter()
        .find(|script| script["source"] == "Script.EnemyDirector")
        .unwrap();
    assert!(
        director["total"].as_f64().unwrap() > director["own"].as_f64().unwrap(),
        "a script's total includes what it called"
    );
    assert!(
        scripts
            .iter()
            .any(|script| script["source"] == "(core scripts)"),
        "the engine's own scripts are one row"
    );
    assert!(
        scripts
            .iter()
            .all(|script| script["source"] != "ModuleScript.Reconciler"),
        "not a row each"
    );
    assert_eq!(
        detail["lines"][0]["source"], "ModuleScript.Steering",
        "a core script's line is not the game's to fix"
    );
    assert_eq!(detail["lines"][0]["line"], 9);
    assert_eq!(detail["lines"][0]["functionName"], "steer");

    let scopes = ask(
        &store,
        json!({ "view": { "follow": true, "seconds": 60.0 }, "detail": { "kind": "scopes" } }),
    );
    let rows = scopes["detail"]["view"]["rows"].as_array().unwrap();
    assert_eq!(rows[0]["label"], "AI tick");
    assert_eq!(rows[1]["callsPerFrame"], 3.0);
}

#[test]
fn counters_follow_view() {
    let mut store = Store::default();
    fixture(&mut store, "Client", 300);
    let answer = ask(
        &store,
        json!({ "view": { "follow": true, "seconds": 60.0 }, "detail": { "kind": "counters", "buckets": 30 } }),
    );
    let counters = answer["detail"]["view"]["counters"].as_array().unwrap();
    assert_eq!(counters.len(), 5);
    let heap = counters
        .iter()
        .find(|counter| counter["id"] == "astraHeap")
        .unwrap();
    assert_eq!(heap["series"].as_array().unwrap().len(), 30);
    assert!(heap["max"].as_f64() > heap["min"].as_f64());
    assert_eq!(heap["unit"], "bytes");
}

#[test]
fn first_report_replaces_previous_run() {
    let mut store = Store::default();
    fixture(&mut store, "Client", 120);
    store.end_run();
    assert!(!store.source("Client").unwrap().live);
    store.begin_run();
    assert_eq!(
        store.source("Client").unwrap().frames.len(),
        120,
        "kept until the new run reports"
    );
    fixture(&mut store, "Client", 30);
    let source = store.source("Client").unwrap();
    assert_eq!(source.frames.len(), 30);
    assert!(source.live);
    assert!(
        source.first_seq().unwrap() > 120,
        "sequence numbers never repeat"
    );
}

#[test]
fn capture_file_round_trip() {
    let mut store = Store::default();
    fixture(&mut store, "Client", 240);
    let dir = asterune_testkit::scratch_path("profiler");
    let path = dir.join("run.asprof");
    let source = store.source("Client").unwrap();
    let saved = write_capture(
        source,
        Some(Range { from: 11, to: 110 }),
        Some("Arena"),
        &path,
    )
    .unwrap();
    assert_eq!(saved, 100);
    let capture = read_capture(&path).unwrap();
    assert_eq!(capture.name, "run");
    assert_eq!(capture.frames.len(), 100);
    let label = store.add_capture(
        &capture.name,
        "run.asprof",
        capture.header,
        capture.epochs,
        capture.frames,
    );
    assert_eq!(label, "run (capture)");
    let answer = ask(
        &store,
        json!({ "source": label, "view": { "follow": true, "seconds": 600.0 }, "detail": { "kind": "calltree" } }),
    );
    assert_eq!(answer["summary"]["frames"], 100);
    assert!(
        !answer["detail"]["view"]["rows"]
            .as_array()
            .unwrap()
            .is_empty()
    );
    let listed = answer["sources"]
        .as_array()
        .unwrap()
        .iter()
        .find(|source| source["label"] == "run (capture)")
        .unwrap()
        .clone();
    assert_eq!(listed["live"], false);
    assert_eq!(listed["capture"], "run.asprof");

    store.clear(None);
    assert!(
        store.source("run (capture)").is_none(),
        "clearing all drops captures"
    );
    assert_eq!(store.source("Client").unwrap().frames.len(), 0);

    let trace = chrome_trace(source_after(&mut store), None);
    assert!(trace["traceEvents"].as_array().unwrap().len() > 4);
    let _ = std::fs::remove_dir_all(dir);
}

fn source_after(store: &mut Store) -> &super::model::Source {
    fixture(store, "Trace", 10);
    store.source("Trace").unwrap()
}

#[test]
fn chrome_trace_holds_frames_tracks_and_counters() {
    let mut store = Store::default();
    fixture(&mut store, "Client", 3);
    let trace = chrome_trace(store.source("Client").unwrap(), None);
    let events = trace["traceEvents"].as_array().unwrap();
    assert!(events.iter().any(|event| event["name"] == "Frame 1"));
    assert!(
        events
            .iter()
            .any(|event| event["name"] == "physics" && event["ph"] == "X")
    );
    assert!(
        events
            .iter()
            .any(|event| event["name"] == "opaque" && event["tid"] == 2)
    );
    assert!(
        events
            .iter()
            .any(|event| event["name"] == "Pathfinding" && event["tid"] == 3)
    );
    assert!(
        events
            .iter()
            .any(|event| event["name"] == "Objects" && event["ph"] == "C")
    );
}

#[test]
fn baseline_resolves_named_per_frame_values() {
    let mut store = Store::default();
    fixture(&mut store, "Client", 300);
    fixture(&mut store, "Before", 120);
    let answer = ask(
        &store,
        json!({ "source": "Client", "baseline": "Before", "view": { "follow": true, "seconds": 60.0 } }),
    );
    let baseline = &answer["baseline"];
    assert_eq!(baseline["label"], "Before");
    assert_eq!(baseline["summary"]["frames"], 120);
    assert!(baseline["tracks"]["sys.physics"].as_f64().unwrap() > 1.0);
    assert!(baseline["tracks"]["gpu.opaque"].as_f64().unwrap() > 1.0);
    assert!(
        baseline["scripts"]["ModuleScript.Steering"]
            .as_f64()
            .unwrap()
            > 0.5
    );
    assert!(
        baseline["functions"]["steer|ModuleScript.Steering|8"]
            .as_f64()
            .unwrap()
            > 0.5
    );
    let same = ask(
        &store,
        json!({ "source": "Client", "baseline": "Client", "view": { "follow": true, "seconds": 60.0 } }),
    );
    assert!(
        same["baseline"].is_null(),
        "a source is not its own baseline"
    );
}

#[test]
fn capture_excerpt_shares_samples_and_preserves_dictionary() {
    use std::sync::Arc;
    let mut store = Store::default();
    fixture(&mut store, "Client", 20);
    let source = store.source_mut("Client");
    let excerpt = source.excerpt(Some(Range { from: 3, to: 8 }));
    assert_eq!(excerpt.frames.len(), 6);
    assert!(Arc::ptr_eq(&excerpt.frames[0].wire, &source.frames[2].wire));
    assert!(Arc::ptr_eq(&excerpt.epochs[0], &source.epochs[0]));
    let original = excerpt.epochs[0].functions[0].name.clone();
    Arc::make_mut(&mut source.epochs[0]).functions[0].name = "Changed".into();
    assert_eq!(excerpt.epochs[0].functions[0].name, original);
    source.frames.clear();
    assert_eq!(excerpt.frames.len(), 6);
}
