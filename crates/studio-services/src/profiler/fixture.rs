use serde_json::json;

use super::{Store, profile_record};

const PREFIX: &str = "\u{1e}asterune-log feed ";

pub fn populate(store: &mut Store, label: &str, frames: u64) {
    let header = json!({
        "role": "Solo",
        "tracks": [
            { "id": "update", "label": "Update", "category": "engine" },
            { "id": "stage.Input", "label": "Input", "parent": "update", "category": "engine" },
            { "id": "sys.client_input", "label": "client input", "parent": "stage.Input", "category": "engine" },
            { "id": "stage.Events", "label": "Events", "parent": "update", "category": "engine" },
            { "id": "sys.instance_events", "label": "instance events", "parent": "stage.Events", "category": "scripts" },
            { "id": "stage.Timers", "label": "Timers", "parent": "update", "category": "engine" },
            { "id": "sys.clock", "label": "clock", "parent": "stage.Timers", "category": "scripts" },
            { "id": "stage.Animation", "label": "Animation", "parent": "update", "category": "engine" },
            { "id": "sys.animations", "label": "animations", "parent": "stage.Animation", "category": "animation" },
            { "id": "stage.Simulation", "label": "Simulation", "parent": "update", "category": "engine" },
            { "id": "sys.physics", "label": "physics", "parent": "stage.Simulation", "category": "physics" },
            { "id": "sys.touches", "label": "touches", "parent": "stage.Simulation", "category": "scripts" },
            { "id": "stage.Render", "label": "Render", "parent": "update", "category": "engine" },
            { "id": "sys.Render", "label": "Render", "parent": "stage.Render", "category": "scripts" },
            { "id": "scene", "label": "Scene sync", "category": "rendering" },
            { "id": "scene.7", "label": "Objects", "parent": "scene", "category": "rendering" },
            { "id": "interface", "label": "Interface", "category": "ui" },
            { "id": "interface.13", "label": "Core UI", "parent": "interface", "category": "ui" },
            { "id": "prepare", "label": "Render prep", "category": "rendering" },
            { "id": "prepare.19", "label": "Audio", "parent": "prepare", "category": "audio" },
            { "id": "prepare.20", "label": "Light collect", "parent": "prepare", "category": "rendering" },
            { "id": "render", "label": "Render", "category": "rendering" },
            { "id": "render.28", "label": "Cull", "parent": "render", "category": "rendering" },
            { "id": "render.29", "label": "Present wait", "parent": "render", "category": "wait" },
            { "id": "render.32", "label": "Opaque", "parent": "render", "category": "rendering" },
            { "id": "render.36", "label": "GUI", "parent": "render", "category": "ui" },
        ],
        "gpu": ["shadows", "opaque", "transparent", "post", "gui"],
        "counters": [
            { "id": "objects", "label": "Objects", "unit": "count", "group": "Scene" },
            { "id": "draws", "label": "Draw calls", "unit": "count", "group": "Rendering" },
            { "id": "astraHeap", "label": "Astra heap", "unit": "bytes", "group": "Memory" },
            { "id": "resident", "label": "Process memory", "unit": "bytes", "group": "Memory" },
            { "id": "received", "label": "Received", "unit": "bytes/s", "group": "Network" },
        ],
        "astra": true, "scopes": true, "intervalUs": 250, "pid": 4242,
    });
    let dict = json!({
        "functions": [
            [1, "", "Script.EnemyDirector", 0, "script"],
            [2, "updateEnemies", "Script.EnemyDirector", 12, "lua"],
            [3, "findPath", "ModuleScript.Pathfinding", 40, "lua"],
            [4, "Raycast", "", -1, "native"],
            [5, "steer", "ModuleScript.Steering", 8, "lua"],
            [6, "", "Script.CameraRig", 0, "script"],
            [7, "follow", "Script.CameraRig", 22, "lua"],
            [8, "lerp", "ModuleScript.MathUtil", 3, "lua"],
            [9, "refresh", "Script.Hud", 51, "lua"],
            [10, "", "Script.Hud", 0, "script"],
            [11, "Core scripts", "", -1, "core"],
            [12, "applyProps", "ModuleScript.Reconciler", 70, "lua"],
        ],
        "nodes": [
            [1, 0, 1], [2, 1, 2], [3, 2, 3], [4, 3, 4], [5, 2, 5],
            [6, 0, 6], [7, 6, 7], [8, 7, 8], [9, 0, 10], [10, 9, 9],
            [11, 0, 11], [12, 11, 12],
        ],
        "labels": [[1, "AI tick"], [2, "Pathfinding"]],
    });
    let mut seed: u64 = 0x2545_f491_4f6c_dd1d;
    let mut noise = move || {
        seed ^= seed << 13;
        seed ^= seed >> 7;
        seed ^= seed << 17;
        (seed % 1_000) as f32 / 1_000.0
    };
    let mut batch = Vec::new();
    let mut at = 0.0f64;
    for index in 0..frames {
        let spike = index % 90 == 45;
        let hitch = index % 240 == 200;
        let path_ms = if spike {
            5.5 + noise() * 2.0
        } else {
            0.4 + noise() * 0.2
        };
        let steer = 0.6 + noise() * 0.2;
        let camera = 0.3 + noise() * 0.1;
        let hud = 0.2 + noise() * 0.1;
        let events = path_ms + steer + 0.3;
        let clock = hud + 0.05;
        let prerender = camera + 0.05;
        let physics = 1.8 + noise() * 0.6 + if hitch { 28.0 } else { 0.0 };
        let touches = 0.1;
        let animations = 0.5 + noise() * 0.1;
        let input = 0.05;
        let update = input + events + clock + animations + physics + touches + prerender;
        let scene = 0.8 + noise() * 0.2;
        let core_ui = 0.25;
        let audio = 0.1;
        let lights = 0.3 + noise() * 0.1;
        let cull = 0.35;
        let present = 1.0 + noise() * 3.0;
        let opaque = 1.2 + noise() * 0.3;
        let gui = 0.3;
        let render = cull + present + opaque + gui + 0.1;
        let tracks = vec![
            update,
            input,
            input,
            events,
            events,
            clock,
            clock,
            animations,
            animations,
            physics + touches,
            physics,
            touches,
            prerender,
            prerender,
            scene,
            scene,
            core_ui,
            core_ui,
            audio + lights,
            audio,
            lights,
            render,
            cull,
            present,
            opaque,
            gui,
        ];
        let cpu = update + scene + core_ui + audio + lights + render + 0.2;
        let dt = (1_000.0f32 / 60.0).max(cpu + 0.3);
        let micros = |ms: f32| (ms * 1_000.0).round();
        batch.push(json!({
            "i": index + 1,
            "t": at,
            "dt": dt,
            "cpu": cpu,
            "k": tracks,
            "g": [1.1 + noise() * 0.3, 2.4 + noise() * 0.5, 0.6, 0.9, 0.3],
            "c": [1200 + index / 30, 380 + (index % 7), 18_000_000 + index * 2_000, 540_000_000, 12_000],
            "s": [
                [1, micros(0.05), 1],
                [2, micros(0.3), 1],
                [3, micros(path_ms * 0.6), 3],
                [4, micros(path_ms * 0.4), 2],
                [5, micros(steer), 3],
                [7, micros(camera * 0.4), 1],
                [8, micros(camera * 0.6), 2],
                [10, micros(hud), 1],
                [12, micros(0.15), 1],
            ],
            "l": [
                [3, 44, micros(path_ms * 0.5)],
                [5, 9, micros(steer)],
                [8, 4, micros(camera * 0.6)],
                [12, 71, micros(2.0)],
            ],
            "m": [[1, micros(path_ms + steer), 1], [2, micros(path_ms), 3]],
            "z": [[1, 200.0, micros(path_ms + steer), 0], [2, 260.0, micros(path_ms), 1]],
        }));
        at += f64::from(dt);
    }
    for (chunk, frames) in batch.chunks(12).enumerate() {
        let mut profile = json!({ "epoch": 1, "frames": frames });
        if chunk == 0 {
            profile["header"] = header.clone();
            profile["dict"] = dict.clone();
        }
        let line = format!("{PREFIX}{}", json!({ "profile": profile }));
        let batch = profile_record(&line, PREFIX).expect("a profile line");
        store.ingest(label, batch);
    }
}

pub fn clear_samples(store: &mut Store, label: &str) {
    for frame in &mut store.source_mut(label).frames {
        let wire = std::sync::Arc::make_mut(&mut frame.wire);
        wire.s.clear();
        wire.l.clear();
    }
    store.revision += 1;
}
