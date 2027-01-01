use asterune_game_core::SimulationScenario;
use asterune_game_core::entities::net::SERVER_BYTES_PER_SECOND;

const SECONDS: u32 = 6;

fn percentile(mut v: Vec<f32>, q: f32) -> f32 {
    if v.is_empty() {
        return 0.0;
    }
    v.sort_by(f32::total_cmp);
    v[((v.len() - 1) as f32 * q).round() as usize]
}

fn run(source: &str, clients: usize) -> serde_json::Value {
    let players: Vec<[f32; 3]> = (0..clients)
        .map(|k| {
            let a = k as f32 * 2.399963;
            let r = 10.0 + 200.0 * (k as f32 / clients as f32).sqrt();
            [a.cos() * r, 1.0, a.sin() * r]
        })
        .collect();
    let scene: SimulationScenario = serde_json::from_value(serde_json::json!({
        "version": 1,
        "name": format!("entities-barrage-server-{clients}"),
        "duration_ticks": SECONDS * 240,
        "sample_every": SECONDS * 240,
        "tracked": ["BenchFloor"],
        "players": players,
        "setup_astra": source,
    }))
    .expect("a scenario");
    let started = std::time::Instant::now();
    let trace = scene
        .run_distributed()
        .expect("the barrage runs distributed");
    let wall = started.elapsed().as_secs_f32();
    let rates: Vec<f64> = trace
        .entities
        .iter()
        .map(|c| c.bytes_per_second())
        .collect();
    let mean = rates.iter().sum::<f64>() / rates.len() as f64;
    let max = rates.iter().copied().fold(0.0, f64::max);
    let near: usize = trace.entities.iter().map(|c| c.server_near).sum();
    let held: usize = trace.entities.iter().map(|c| c.mirrored_near).sum();
    let error = trace
        .entities
        .iter()
        .map(|c| c.max_error)
        .fold(0.0f32, f32::max);
    let mirrored = trace.entities.iter().map(|c| c.mirrored).sum::<usize>() as f64 / clients as f64;
    let largest = trace
        .entities
        .iter()
        .map(|c| c.largest_pass)
        .max()
        .unwrap_or(0);
    let frame = trace.server_frame_ms.clone();
    let publish = trace.entity_publish_ms.clone();
    let within = max <= SERVER_BYTES_PER_SECOND as f64;
    eprintln!(
        "{clients:>2} clients: {:.1} KiB/s mean, {:.1} max (budget {} KiB/s, {}); held near {held}/{near}, \
         worst error {error:.3} m; server frame p50 {:.2} ms p99 {:.2}; publish p50 {:.2} ms p99 {:.2} \
         per pass; {wall:.1} s wall",
        mean / 1024.0,
        max / 1024.0,
        SERVER_BYTES_PER_SECOND / 1024,
        if within { "within" } else { "OVER" },
        percentile(frame.clone(), 0.5),
        percentile(frame.clone(), 0.99),
        percentile(publish.clone(), 0.5),
        percentile(publish.clone(), 0.99),
    );
    serde_json::json!({
        "clients": clients,
        "seconds": SECONDS,
        "bytes_per_second_mean": mean,
        "bytes_per_second_max": max,
        "budget_bytes_per_second": SERVER_BYTES_PER_SECOND,
        "within_budget": within,
        "largest_pass_bytes": largest,
        "mirrored_per_client": mirrored,
        "server_near": near,
        "mirrored_near": held,
        "near_share": if near == 0 { 0.0 } else { held as f64 / near as f64 },
        "max_error_m": error,
        "server_frame_ms_p50": percentile(frame.clone(), 0.5),
        "server_frame_ms_p99": percentile(frame, 0.99),
        "publish_ms_per_pass_p50": percentile(publish.clone(), 0.5),
        "publish_ms_per_pass_p99": percentile(publish, 0.99),
        "wall_seconds": wall,
    })
}

fn main() {
    let mut args = std::env::args().skip(1);
    let mut output = None;
    let mut counts = vec![2usize, 8, 32];
    while let Some(arg) = args.next() {
        match arg.as_str() {
            "--output" => output = args.next(),
            "--clients" => {
                counts = args
                    .next()
                    .expect("--clients 2,8")
                    .split(',')
                    .map(|n| n.parse().expect("a number"))
                    .collect()
            }
            _ => {}
        }
    }
    let place = concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../../engine/dev/places/entities/barrage.astra"
    );
    let source = std::fs::read_to_string(place)
        .expect("the barrage place")
        .replace("local MODE = \"Local\"", "local MODE = \"Server\"");
    assert!(
        source.contains("local MODE = \"Server\""),
        "the place has its MODE"
    );
    let rows: Vec<serde_json::Value> = counts.iter().map(|&n| run(&source, n)).collect();
    let report = serde_json::json!({
        "scene": "entities-barrage, projectiles in Server mode (100,000 live), debris Local",
        "harness": "simulation_trace::run_distributed, 240 Hz, replication at 20 Hz",
        "budget_bytes_per_second": SERVER_BYTES_PER_SECOND,
        "rows": rows,
    });
    let text = serde_json::to_string_pretty(&report).expect("json");
    match output {
        Some(path) => std::fs::write(&path, text + "\n").expect("write the report"),
        None => println!("{text}"),
    }
}
