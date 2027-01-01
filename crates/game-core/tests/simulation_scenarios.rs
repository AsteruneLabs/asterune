use std::fs;
use std::path::PathBuf;

use asterune_game_core::SimulationScenario;

fn scene_paths() -> Vec<PathBuf> {
    let directory = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../tests/simulation/places");
    let mut paths: Vec<_> = fs::read_dir(directory)
        .unwrap()
        .map(|entry| entry.unwrap().path())
        .filter(|path| {
            path.extension()
                .is_some_and(|extension| extension == "json")
        })
        .collect();
    paths.sort();
    paths
}

#[test]
fn simulation_scenarios_repeatable() {
    let paths = scene_paths();
    assert!(!paths.is_empty(), "no simulation scenarios found");
    for path in paths {
        let source = fs::read_to_string(&path).unwrap();
        let scene: SimulationScenario = serde_json::from_str(&source).unwrap();
        let first = scene.run().unwrap();
        let second = scene.run().unwrap();
        if let Some(tolerance) = scene.repeat_tolerance {
            let divergence = first.first_divergence_beyond(&second, tolerance);
            assert!(
                divergence.is_none(),
                "{}: {}",
                scene.name,
                divergence.unwrap_or_default()
            );
        }
        for trace in [&first, &second] {
            trace
                .validate(&scene.expectations)
                .unwrap_or_else(|error| panic!("{}: {error}", scene.name));
        }
    }
}

#[test]
fn player_scenes_distributed() {
    let mut ran = 0;
    for path in scene_paths() {
        let source = fs::read_to_string(&path).unwrap();
        let scene: SimulationScenario = serde_json::from_str(&source).unwrap();
        if scene.players.is_empty() {
            continue;
        }
        ran += 1;
        let distributed = scene.run_distributed().unwrap();
        for (index, trace) in distributed.peers().enumerate() {
            let peer = if index == 0 {
                "server".to_owned()
            } else {
                format!("client {index}")
            };
            trace
                .validate(&scene.expectations)
                .unwrap_or_else(|error| panic!("{} on the {peer}: {error}", scene.name));
        }
    }
    assert!(ran > 0, "no networked simulation scenarios found");
}

#[test]
#[ignore = "opens a sample or dev place in the old place format"]
fn server_barrage_reaches_two_clients_within_budget() {
    use asterune_game_core::entities::net::SERVER_BYTES_PER_SECOND;
    let place = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../../engine/dev/places/entities/barrage.astra");
    let source = fs::read_to_string(place)
        .unwrap()
        .replace(
            "local PROJECTILES, DEBRIS = 100000, 50000",
            "local PROJECTILES, DEBRIS = 6000, 1000",
        )
        .replace("local MODE = \"Local\"", "local MODE = \"Server\"");
    assert!(source.contains("MODE = \"Server\"") && source.contains("6000, 1000"));
    let scene: SimulationScenario = serde_json::from_value(serde_json::json!({
        "version": 1,
        "name": "entities-barrage-server",
        "duration_ticks": 480,
        "sample_every": 240,
        "tracked": ["BenchFloor"],
        "players": [[10.0, 1.0, 10.0], [-90.0, 1.0, 130.0]],
        "setup_astra": source,
    }))
    .unwrap();
    let trace = scene.run_distributed().unwrap();
    assert_eq!(trace.entities.len(), 2);
    for (index, client) in trace.entities.iter().enumerate() {
        let rate = client.bytes_per_second();
        assert!(
            rate <= SERVER_BYTES_PER_SECOND as f64,
            "client {index}: {rate:.0} B/s, over the {SERVER_BYTES_PER_SECOND} budget ({client:?})"
        );
        assert!(client.server_near > 10, "client {index}: {client:?}");
        assert!(
            client.mirrored_near * 10 >= client.server_near * 9,
            "client {index} holds too few of what is near it: {client:?}"
        );
        assert!(client.max_error < 0.25, "client {index}: {client:?}");
    }
}
