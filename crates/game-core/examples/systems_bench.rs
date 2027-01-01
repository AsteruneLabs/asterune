use std::time::Instant;

use asterune_game_core::ScriptHost;
use asterune_game_core::WorldRef;
use asterune_game_core::reflection::Variant;
use asterune_game_core::schedule::{EngineSystem, ScriptSystem};
use asterune_game_core::scripting::ScriptLogLevel;
use asterune_game_core::world::World;
use serde::Serialize;

#[derive(Serialize)]
struct Report {
    rows: usize,
    frames: usize,
    lanes: usize,
    serial_system_ms: f64,
    parallel_barrier_ms: f64,
    parallel_workers: usize,
    get_tagged_attributes_ms: f64,
    get_tagged_components_ms: f64,
}

fn median(mut samples: Vec<f64>) -> f64 {
    samples.sort_by(f64::total_cmp);
    samples[samples.len() / 2]
}

const DEFINITIONS: &str = r#"
    local function definition(name, source)
        local def = Instance.new("ComponentDefinition")
        def.Name = name
        def.Source = source
        def.Parent = game.Shared
    end
    definition("Vitality", "return Component.define({ Current = Component.number(0), Max = Component.number(1e9) })")
    definition("Regen", "return Component.define({ Rate = Component.number(1.5) })")
"#;

fn place(rows: usize) -> String {
    format!(
        r#"
        {DEFINITIONS}
        local Vitality = require(game.Shared.Vitality)
        local Regen = require(game.Shared.Regen)
        local folder = Instance.new("Folder")
        folder.Name = "Zombies"
        folder.Parent = world
        for i = 1, {rows} do
            local zombie = Instance.new("Folder")
            zombie:AddComponent(Vitality)
            zombie:AddComponent(Regen)
            zombie:SetAttribute("Current", 0)
            zombie:SetAttribute("Rate", 1.5)
            zombie:AddTag("Zombie")
            zombie:AddTag("Quarter" .. (i % 4))
            zombie.Parent = folder
        end
        "#
    )
}

const LOOP: &str = r#"
        for _, health, regen in zombies do
            health.Current = health.Current + regen.Rate * dt
        end
"#;

fn host() -> (WorldRef, ScriptHost) {
    let world = WorldRef::new(World::new());
    let host = ScriptHost::new(world.clone(), "systems_bench").unwrap();
    (world, host)
}

fn run(host: &ScriptHost, source: &str) {
    host.run(source, "bench").unwrap();
    let errors: Vec<String> = host
        .drain_logs()
        .into_iter()
        .filter(|log| log.level == ScriptLogLevel::Error)
        .map(|log| log.message)
        .collect();
    assert!(errors.is_empty(), "{errors:?}");
}

fn frames(host: &ScriptHost, count: usize, mut sample: impl FnMut(&ScriptHost) -> f64) -> f64 {
    for _ in 0..3 {
        host.step(1.0 / 60.0);
    }
    let samples = (0..count)
        .map(|_| {
            host.step(1.0 / 60.0);
            sample(host)
        })
        .collect();
    median(samples)
}

fn serial_system(rows: usize, count: usize) -> f64 {
    let (_world, host) = host();
    run(&host, &place(rows));
    run(
        &host,
        &format!(
            r#"
            local s = Instance.new("System")
            s.Name = "Regen"
            s.Source = [[
                local Vitality = require(game.Shared.Vitality)
                local Regen = require(game.Shared.Regen)
                local zombies = Query.new(Vitality, Regen)
                return System.define({{ phase = "Update" }}, function(dt)
                    {LOOP}
                end)
            ]]
            s.Parent = game.Server
            "#
        ),
    );
    frames(&host, count, |host| {
        host.schedule_report()
            .systems
            .iter()
            .find(|entry| entry.name == "Regen")
            .map(|entry| entry.time_ms)
            .unwrap()
    })
}

fn parallel_systems(rows: usize, count: usize) -> (f64, usize, usize) {
    let (_world, host) = host();
    run(&host, &place(rows));
    let groups: usize = std::env::var("BENCH_GROUPS")
        .ok()
        .and_then(|value| value.parse().ok())
        .unwrap_or(4);
    for quarter in 0..groups {
        run(
            &host,
            &format!(
                r#"
                local group = Instance.new("ExecutionGroup")
                group.Name = "Quarter{quarter}"
                group.ExecutionMode = Enum.ExecutionMode.Parallel
                group.Parent = game.Server
                local s = Instance.new("System")
                s.Name = "Regen"
                s.Source = [[
                    local Vitality = require(game.Shared.Vitality)
                    local Regen = require(game.Shared.Regen)
                    local zombies = Query.new(Vitality, Regen):with("{tag}")
                    return System.define({{ parallel = true }}, function(dt)
                        {LOOP}
                    end)
                ]]
                s.Parent = group
                "#,
                tag = if groups == 4 {
                    format!("Quarter{quarter}")
                } else {
                    format!("Group{groups}_{quarter}")
                }
            ),
        );
    }
    if groups != 4 {
        run(
            &host,
            &format!(
                r#"
                for i, zombie in game:GetService("Tags"):GetTagged("Zombie") do
                    zombie:AddTag("Group{groups}_" .. (i % {groups}))
                end
                "#
            ),
        );
    }
    let mut workers = 0;
    let barrier = frames(&host, count, |host| {
        workers = workers.max(host.parallel_barrier_stats().worker_threads);
        f64::from(
            host.frame_timings()
                .get(EngineSystem::Script(ScriptSystem::ParallelPhase)),
        )
    });
    (barrier, workers, host.lane_count())
}

fn get_tagged(rows: usize, count: usize, body: &str) -> f64 {
    let (_world, host) = host();
    run(&host, &place(rows));
    run(
        &host,
        &format!(
            r#"
            local Tags = game:GetService("Tags")
            local Vitality = require(game.Shared.Vitality)
            local Regen = require(game.Shared.Regen)
            game:GetService("Time").Update:Connect(function(dt)
                local started = os.clock()
                for _, zombie in Tags:GetTagged("Zombie") do
                    {body}
                end
                world:SetAttribute("ElapsedMs", (os.clock() - started) * 1000)
            end)
            "#
        ),
    );
    let world = host.world_ref().clone();
    frames(&host, count, |_| {
        let world = world.borrow();
        let world_root = world.world_root_id();
        match world.instances().attribute(world_root, "ElapsedMs") {
            Some(Variant::Float(ms)) => *ms,
            other => panic!("{other:?}"),
        }
    })
}

fn main() {
    let mut args = std::env::args().skip(1);
    let rows: usize = args.next().and_then(|s| s.parse().ok()).unwrap_or(10_000);
    let count: usize = args.next().and_then(|s| s.parse().ok()).unwrap_or(31);
    let started = Instant::now();
    let serial_system_ms = serial_system(rows, count);
    let (parallel_barrier_ms, parallel_workers, lanes) = parallel_systems(rows, count);
    let get_tagged_attributes_ms = get_tagged(
        rows,
        count,
        r#"zombie:SetAttribute("Current", zombie:GetAttribute("Current") + zombie:GetAttribute("Rate") * dt)"#,
    );
    let get_tagged_components_ms = get_tagged(
        rows,
        count,
        r#"local health = zombie:GetComponent(Vitality)
           health.Current = health.Current + zombie:GetComponent(Regen).Rate * dt"#,
    );
    let report = Report {
        rows,
        frames: count,
        lanes,
        serial_system_ms,
        parallel_barrier_ms,
        parallel_workers,
        get_tagged_attributes_ms,
        get_tagged_components_ms,
    };
    println!("{}", serde_json::to_string_pretty(&report).unwrap());
    eprintln!("systems_bench: {:.1} s", started.elapsed().as_secs_f64());
}
