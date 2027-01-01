use std::time::Instant;

use asterune_game_core::WorldRef;
use asterune_game_core::entities::storage::glam::Vec3;
use asterune_game_core::schedule::{Frame, Role, run_frame};
use asterune_game_core::scripting::HeadlessHost;
use asterune_game_core::scripting::ScriptHost;
use asterune_game_core::system_phase::SystemPhase;
use asterune_game_core::world::{SimulationAuthority, World};

const WARMUP: usize = 30;
const FRAMES: usize = 120;

const ENTITIES: usize = 100_000;
const PARTS: usize = 10_000;

#[derive(serde::Serialize)]
struct Row {
    way: &'static str,
    label: &'static str,
    entities: usize,
    threads: usize,
    ns_per_entity: f64,
    note: String,
}

fn frames(host: &ScriptHost, n: usize, mut each: impl FnMut()) {
    for _ in 0..n {
        let dt = 1.0 / 60.0;
        let mut frame =
            Frame::new(dt, Role::Solo).with_world_step(dt, SimulationAuthority::Standalone);
        run_frame(&mut HeadlessHost(host), &mut frame);
        each();
    }
}

fn checked(host: &ScriptHost, source: &str, name: &str) {
    host.run(source, name)
        .unwrap_or_else(|error| panic!("{name}: {error}"));
    for log in host.drain_logs() {
        if log.message.contains("rror") {
            panic!("{name}: {}", log.message);
        }
    }
}

fn printed_ms(host: &ScriptHost) -> Vec<f64> {
    host.drain_logs()
        .into_iter()
        .filter_map(|log| {
            if log.message.contains("rror") {
                panic!("{}", log.message);
            }
            log.message
                .strip_prefix("BENCH_MS ")
                .and_then(|n| n.trim().parse().ok())
        })
        .collect()
}

fn median(mut v: Vec<f64>) -> f64 {
    assert!(!v.is_empty(), "no samples");
    v.sort_by(f64::total_cmp);
    v[v.len() / 2]
}

const SPAWN: &str = r#"
local N = ...
Entities.spawn(N, {
    [Entity.Transform] = function(i)
        local a, r = i * 2.399963, 40 + (i % 160)
        return { Position = Vector3.new(math.cos(a) * r, 30 + (i * 7919) % 60, math.sin(a) * r) }
    end,
    [Entity.Velocity] = function(i)
        local a = i * 2.399963 + math.pi / 2
        return { Linear = Vector3.new(math.cos(a), 0, math.sin(a)) * 6 }
    end,
}, { owner = world })
"#;

const ASTRA_KERNEL: &str = r#"
local goal = vector.create(0, 50, 0)
local function steer(dt, chunk)
    local pos, vel = chunk[Entity.Transform].Position, chunk[Entity.Velocity].Linear
    local n = chunk.count
    local centre, heading = vector.zero, vector.zero
    for i = 1, n do
        centre += pos[i]
        heading += vel[i]
    end
    centre /= n
    heading /= n
    for i = 1, n do
        local p, v = pos[i], vel[i]
        v += ((centre - p) * 0.2 + (heading - v) * 0.5 + (goal - p) * 0.01) * dt
        local speed = vector.magnitude(v)
        if speed > 8 then
            v *= 8 / speed
        elseif speed < 3 then
            v *= 3 / math.max(speed, 1e-3)
        end
        vel[i] = v
    end
end
"#;

fn fresh() -> (WorldRef, ScriptHost) {
    let world = WorldRef::new(World::new());
    let host = ScriptHost::new(world.clone(), "Bench").expect("a script host");
    (world, host)
}

fn spawn(host: &ScriptHost, n: usize) {
    checked(
        host,
        &SPAWN.replace("local N = ...", &format!("local N = {n}")),
        "spawn",
    );
}

fn rust() -> Row {
    let (world, host) = fresh();
    spawn(&host, ENTITIES);
    let mut world = world.borrow_mut();
    let entities = world.entities_mut();
    let (ids, f) = (entities.ids(), entities.fields());
    let mut query = entities
        .world_mut()
        .query()
        .read_id(ids.transform)
        .write_id(ids.velocity)
        .build();
    let goal = Vec3::new(0.0, 50.0, 0.0);
    let dt = 1.0 / 60.0;
    let mut samples = Vec::new();
    for frame in 0..WARMUP + FRAMES {
        let started = Instant::now();
        query.for_each_chunk(entities.world_mut(), |chunk| {
            let pos = chunk.read(f.position);
            let vel = chunk.write(f.linear);
            let n = pos.len() as f32;
            let centre = pos.iter().copied().sum::<Vec3>() / n;
            let heading = vel.iter().copied().sum::<Vec3>() / n;
            for (p, v) in pos.iter().zip(vel.iter_mut()) {
                let mut next =
                    *v + ((centre - *p) * 0.2 + (heading - *v) * 0.5 + (goal - *p) * 0.01) * dt;
                let speed = next.length();
                if speed > 8.0 {
                    next *= 8.0 / speed;
                } else if speed < 3.0 {
                    next *= 3.0 / speed.max(1e-3);
                }
                *v = next;
            }
        });
        if frame >= WARMUP {
            samples.push(started.elapsed().as_secs_f64() * 1000.0);
        }
    }
    row(
        "rust",
        "Rust (an engine system)",
        ENTITIES,
        1,
        median(samples),
        "",
    )
}

fn rust_pool() -> Row {
    let (world, host) = fresh();
    spawn(&host, ENTITIES);
    {
        let mut world = world.borrow_mut();
        let entities = world.entities_mut();
        let (ids, f) = (entities.ids(), entities.fields());
        let query = entities
            .world_mut()
            .query()
            .read_id(ids.transform)
            .write_id(ids.velocity)
            .build();
        let goal = Vec3::new(0.0, 50.0, 0.0);
        entities.schedule_mut().add(
            "steer",
            asterune_game_core::entities::storage::Phase(
                SystemPhase::BeforeSimulation.index() as u8
            ),
            vec![query],
            move |ctx| {
                let dt = ctx.dt;
                ctx.par_for_each_chunk(0, |chunk, _| {
                    let pos = chunk.read(f.position);
                    let vel = chunk.write(f.linear);
                    let n = pos.len() as f32;
                    let centre = pos.iter().copied().sum::<Vec3>() / n;
                    let heading = vel.iter().copied().sum::<Vec3>() / n;
                    for (p, v) in pos.iter().zip(vel.iter_mut()) {
                        let mut next = *v
                            + ((centre - *p) * 0.2 + (heading - *v) * 0.5 + (goal - *p) * 0.01)
                                * dt;
                        let speed = next.length();
                        if speed > 8.0 {
                            next *= 8.0 / speed;
                        } else if speed < 3.0 {
                            next *= 3.0 / speed.max(1e-3);
                        }
                        *v = next;
                    }
                });
            },
        );
    }
    let mut samples = Vec::new();
    frames(&host, WARMUP, || {});
    frames(&host, FRAMES, || {
        let world = world.borrow();
        let row = world
            .entities()
            .schedule_rows()
            .into_iter()
            .find(|r| r.name == "steer")
            .expect("the steer system is listed");
        assert!(
            row.rows as usize >= ENTITIES,
            "the steer system visits every boid"
        );
        samples.push(f64::from(row.ms));
    });
    let _ = printed_ms(&host);
    row(
        "rust_pool",
        "Rust, a schedule system (entity pool)",
        ENTITIES,
        8,
        median(samples),
        "a Rust system on the entity schedule, on the 8-thread entity pool",
    )
}

fn astra_chunk() -> Row {
    let (world, host) = fresh();
    spawn(&host, ENTITIES);
    checked(
        &host,
        &format!(
            "{ASTRA_KERNEL}\nEntities.system(\"Steer\", {{ owner = world }})\
             :query(Entity.Transform, Entity.Velocity):writes(Entity.Velocity):eachChunk(steer)"
        ),
        "astra_chunk",
    );
    let mut samples = Vec::new();
    frames(&host, WARMUP, || {});
    frames(&host, FRAMES, || {
        let world = world.borrow();
        let row = world
            .entities()
            .schedule_rows()
            .into_iter()
            .find(|r| r.name == "Steer")
            .expect("the system is listed");
        samples.push(f64::from(row.ms));
    });
    let _ = printed_ms(&host);
    row(
        "astra_chunk",
        "Astra, per chunk",
        ENTITIES,
        1,
        median(samples),
        "the system's whole run: gathering chunks, filling and writing back columns, Astra",
    )
}

fn astra_chunk_parallel() -> Row {
    let (world, host) = fresh();
    spawn(&host, ENTITIES);
    let source = format!(
        "{ASTRA_KERNEL}\nEntities.system(\"Steer\", {{ parallel = true }})\
         :query(Entity.Transform, Entity.Velocity):writes(Entity.Velocity):eachChunk(steer)"
    );
    checked(
        &host,
        &format!(
            r#"
            for g = 1, 8 do
                local group = Instance.new("ExecutionGroup")
                group.ExecutionMode = Enum.ExecutionMode.Parallel
                group.Parent = world
                local script = Instance.new("Script")
                script.Source = [==[{source}]==]
                script.Parent = group
            end
            "#
        ),
        "astra_parallel",
    );
    let mut samples = Vec::new();
    frames(&host, WARMUP, || {});
    frames(&host, FRAMES, || {
        let ms = world.borrow().entities().phase_ms()[SystemPhase::Parallel.index()];
        samples.push(f64::from(ms));
    });
    if std::env::var_os("BENCH_SPREAD").is_some() {
        let mut sorted = samples.clone();
        sorted.sort_by(f64::total_cmp);
        let at = |q: f64| sorted[((sorted.len() - 1) as f64 * q) as usize];
        eprintln!(
            "parallel: p50 {:.3} p90 {:.3} p99 {:.3} max {:.3} ms",
            at(0.5),
            at(0.9),
            at(0.99),
            at(1.0)
        );
    }
    let _ = printed_ms(&host);
    let lanes = host.parallel_barrier_stats().lanes;
    row(
        "astra_chunk_parallel",
        "Astra, per chunk, 8 Parallel ExecutionGroups",
        ENTITIES,
        lanes,
        median(samples),
        "wall time of the barrier's entity share: gathering, the slowest lane, taking them back",
    )
}

fn astra_entity() -> Row {
    let (_world, host) = fresh();
    let n = PARTS;
    checked(
        &host,
        &format!(
            r#"
            local handles = table.create({n})
            for i = 1, {n} do
                handles[i] = Entities.spawn({{
                    [Entity.Transform] = {{ Position = Vector3.new(i % 100, 30, i // 100) }},
                    [Entity.Velocity] = {{ Linear = Vector3.new(6, 0, 0) }},
                }}, {{ owner = world }})
            end
            local goal = vector.create(0, 50, 0)
            game:GetService("Time").BeforeSimulation:Connect(function(dt)
                local t0 = os.clock()
                local centre, heading = vector.zero, vector.zero
                for _, e in handles do
                    centre += Entities.get(e, Entity.Transform).Position
                    heading += Entities.get(e, Entity.Velocity).Linear
                end
                centre /= #handles
                heading /= #handles
                for _, e in handles do
                    local p = Entities.get(e, Entity.Transform).Position
                    local v = Entities.get(e, Entity.Velocity).Linear
                    v += ((centre - p) * 0.2 + (heading - v) * 0.5 + (goal - p) * 0.01) * dt
                    local speed = vector.magnitude(v)
                    if speed > 8 then v *= 8 / speed elseif speed < 3 then v *= 3 / math.max(speed, 1e-3) end
                    Entities.set(e, Entity.Velocity, {{ Linear = v }})
                end
                print("BENCH_MS", (os.clock() - t0) * 1000)
            end)
            "#
        ),
        "astra_entity",
    );
    measure_printed(
        &host,
        "astra_entity",
        "Astra, per entity (Entities.get / Entities.set)",
        n,
    )
}

fn instance_components() -> Row {
    let (world, host) = fresh();
    {
        let mut world = world.borrow_mut();
        let shared = world
            .data_model
            .get_service(asterune_game_core::instance::ClassId::Shared)
            .expect("Shared");
        let id = world.instances_mut().allocate(
            asterune_game_core::instance::ClassId::ComponentDefinition,
            "Boid",
            asterune_game_core::instance::InstanceComponent::Script(
                asterune_game_core::instance::ScriptComponent {
                    source: "return Component.define({ velocity = Component.vector3() })"
                        .to_owned(),
                    ..Default::default()
                },
            ),
        );
        world.instances_mut().set_parent(id, Some(shared)).unwrap();
    }
    frames(&host, 1, || {});
    let n = PARTS;
    checked(
        &host,
        &format!(
            r#"
            local Boid = require(game.Shared.Boid)
            for i = 1, {n} do
                local p = Object.block()
                p:RemoveComponent(RigidBody)
                p:GetComponent(Geometry).Size = Vector3.new(0.4, 0.4, 0.4)
                p.Position = Vector3.new(i % 100, 30, i // 100)
                p.Parent = world
                p:AddComponent(Boid, {{ velocity = Vector3.new(6, 0, 0) }})
            end
            local goal = vector.create(0, 50, 0)
            local boids = Query.new(Boid)
            game:GetService("Time").BeforeSimulation:Connect(function(dt)
                local t0 = os.clock()
                local centre, heading, count = vector.zero, vector.zero, 0
                for part, boid in boids do
                    centre += part.Position
                    heading += boid.velocity
                    count += 1
                end
                centre /= count
                heading /= count
                for part, boid in boids do
                    local p, v = part.Position, boid.velocity
                    v += ((centre - p) * 0.2 + (heading - v) * 0.5 + (goal - p) * 0.01) * dt
                    local speed = vector.magnitude(v)
                    if speed > 8 then v *= 8 / speed elseif speed < 3 then v *= 3 / math.max(speed, 1e-3) end
                    boid.velocity = v
                end
                print("BENCH_MS", (os.clock() - t0) * 1000)
            end)
            "#
        ),
        "instance_components",
    );
    measure_printed(
        &host,
        "instance_components",
        "Instance components on Parts (Query.new)",
        n,
    )
}

fn tagged_attributes() -> Row {
    let (_world, host) = fresh();
    let n = PARTS;
    checked(
        &host,
        &format!(
            r#"
            local Tags = game:GetService("Tags")
            for i = 1, {n} do
                local p = Object.block()
                p:RemoveComponent(RigidBody)
                p:GetComponent(Geometry).Size = Vector3.new(0.4, 0.4, 0.4)
                p.Position = Vector3.new(i % 100, 30, i // 100)
                p:SetAttribute("Velocity", Vector3.new(6, 0, 0))
                p:AddTag("Boid")
                p.Parent = world
            end
            local goal = vector.create(0, 50, 0)
            game:GetService("Time").BeforeSimulation:Connect(function(dt)
                local t0 = os.clock()
                local parts = Tags:GetTagged("Boid")
                local centre, heading = vector.zero, vector.zero
                for _, part in parts do
                    centre += part.Position
                    heading += part:GetAttribute("Velocity")
                end
                centre /= #parts
                heading /= #parts
                for _, part in parts do
                    local p, v = part.Position, part:GetAttribute("Velocity")
                    v += ((centre - p) * 0.2 + (heading - v) * 0.5 + (goal - p) * 0.01) * dt
                    local speed = vector.magnitude(v)
                    if speed > 8 then v *= 8 / speed elseif speed < 3 then v *= 3 / math.max(speed, 1e-3) end
                    part:SetAttribute("Velocity", v)
                end
                print("BENCH_MS", (os.clock() - t0) * 1000)
            end)
            "#
        ),
        "tagged_attributes",
    );
    measure_printed(
        &host,
        "tagged_attributes",
        "Tags:GetTagged with attributes",
        n,
    )
}

fn measure_printed(host: &ScriptHost, way: &'static str, label: &'static str, n: usize) -> Row {
    frames(host, WARMUP, || {});
    let _ = printed_ms(host);
    frames(host, FRAMES, || {});
    let samples = printed_ms(host);
    row(
        way,
        label,
        n,
        1,
        median(samples),
        "the loop, timed by os.clock in the script",
    )
}

fn row(
    way: &'static str,
    label: &'static str,
    entities: usize,
    threads: usize,
    ms: f64,
    note: &str,
) -> Row {
    let ns_per_entity = ms * 1e6 / entities as f64;
    eprintln!("{label:<48} {entities:>7} entities  {ms:>8.3} ms  {ns_per_entity:>8.1} ns/entity");
    Row {
        way,
        label,
        entities,
        threads,
        ns_per_entity,
        note: note.to_owned(),
    }
}

fn main() {
    let mut args = std::env::args().skip(1);
    let mut output = None;
    while let Some(arg) = args.next() {
        if arg == "--output" {
            output = args.next();
        }
    }
    let mut rows = vec![rust(), rust_pool()];
    rows.push(astra_chunk());
    rows.push(astra_entity());
    rows.push(instance_components());
    rows.push(tagged_attributes());
    rows.push(astra_chunk_parallel());
    let report = serde_json::json!({
        "kernel": "boids: steer towards the group's centre, mean heading and a goal, keep speed in 3..8 m/s; reads position and velocity, writes velocity",
        "frames": FRAMES,
        "warmup": WARMUP,
        "rows": rows,
    });
    let text = serde_json::to_string_pretty(&report).expect("json");
    match output {
        Some(path) => std::fs::write(&path, text + "\n").expect("write the report"),
        None => println!("{text}"),
    }
}
