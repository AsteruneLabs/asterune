#[path = "../../../tools/engine-bench/entities/harness.rs"]
mod harness;
#[path = "../../../tools/engine-bench/entities/kernels.rs"]
mod kernels;

use std::alloc::{GlobalAlloc, Layout, System};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::Instant;

use asterune_entities::glam::{Mat4, Quat, Vec3};
use asterune_entities::{
    CommandBuffer, Entity, EntityWorld, OwnerId, Phase, QueryState, Schedule, component,
};
use harness::{Bench, Options, sizes};
use serde_json::json;

struct Counting;

static ALLOCATIONS: AtomicU64 = AtomicU64::new(0);

// SAFETY: forwards to the system allocator.
unsafe impl GlobalAlloc for Counting {
    unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
        ALLOCATIONS.fetch_add(1, Ordering::Relaxed);
        // SAFETY: the caller's layout.
        unsafe { System.alloc(layout) }
    }

    unsafe fn dealloc(&self, ptr: *mut u8, layout: Layout) {
        // SAFETY: allocated by `alloc`.
        unsafe { System.dealloc(ptr, layout) }
    }

    unsafe fn realloc(&self, ptr: *mut u8, layout: Layout, new_size: usize) -> *mut u8 {
        ALLOCATIONS.fetch_add(1, Ordering::Relaxed);
        // SAFETY: the caller's pointer and layout.
        unsafe { System.realloc(ptr, layout, new_size) }
    }
}

#[global_allocator]
static GLOBAL: Counting = Counting;

component! { struct Transform { m: Mat4 } }
component! { struct Position { v: Vec3 } }
component! { struct Rotation { v: Vec3 } }
component! { struct Velocity { v: Vec3 } }

component! { struct Pose { position: Vec3, rotation: Quat, scale: f32 } }
component! { struct Motion { linear: Vec3, angular: Vec3 } }

component! { struct A { v: f32 } }
component! { struct B { v: f32 } }
component! { struct C { v: f32 } }
component! { struct D { v: f32 } }
component! { struct E { v: f32 } }
component! { struct Data { v: f32 } }

fn standard() -> (Transform, Position, Rotation, Velocity) {
    (
        Transform {
            m: Mat4::from_scale(Vec3::ONE),
        },
        Position { v: Vec3::X },
        Rotation { v: Vec3::X },
        Velocity { v: Vec3::X },
    )
}

fn pose_bundle(i: usize) -> (Pose, Motion) {
    let (position, rotation, linear, angular) = kernels::motion_state(i);
    (
        Pose {
            position,
            rotation,
            scale: 1.0,
        },
        Motion { linear, angular },
    )
}

macro_rules! fragmented {
    ($world:ident; $($name:ident),*) => {
        $(
            component! { struct $name { v: f32 } }
            $world.spawn_batch(
                OwnerId::NONE,
                (0..sizes::FRAGMENTED_PER_TYPE).map(|_| ($name { v: 0.0 }, Data { v: 1.0 })),
                None,
            );
        )*
    };
}

struct MotionSystem {
    query: QueryState,
    position: asterune_entities::Field<Vec3>,
    rotation: asterune_entities::Field<Quat>,
    linear: asterune_entities::Field<Vec3>,
    angular: asterune_entities::Field<Vec3>,
}

impl MotionSystem {
    fn new(world: &mut EntityWorld) -> Self {
        MotionSystem {
            query: world.query().write::<Pose>().read::<Motion>().build(),
            position: world.field(Pose::position),
            rotation: world.field(Pose::rotation),
            linear: world.field(Motion::linear),
            angular: world.field(Motion::angular),
        }
    }

    fn run(&mut self, world: &mut EntityWorld) {
        let (position, rotation, linear, angular) =
            (self.position, self.rotation, self.linear, self.angular);
        self.query.par_for_each_chunk(world, |chunk| {
            let p = chunk.write(position);
            let r = chunk.write(rotation);
            let l = chunk.read(linear);
            let a = chunk.read(angular);
            for i in 0..chunk.len() {
                kernels::integrate(&mut p[i], &mut r[i], l[i], a[i], kernels::DT);
            }
        });
    }
}

fn motion_world(count: usize) -> (EntityWorld, MotionSystem) {
    let mut world = EntityWorld::new();
    world.spawn_batch(OwnerId::NONE, (0..count).map(pose_bundle), None);
    let system = MotionSystem::new(&mut world);
    (world, system)
}

#[unsafe(no_mangle)]
#[inline(never)]
pub fn entities_bench_measured(f: &mut dyn FnMut()) {
    f();
}

fn allocations_during(mut f: impl FnMut()) -> u64 {
    for _ in 0..10 {
        f();
    }
    let before = ALLOCATIONS.load(Ordering::Relaxed);
    f();
    ALLOCATIONS.load(Ordering::Relaxed) - before
}

fn main() {
    let mut options = Options::from_args();
    let rest = std::mem::take(&mut options.rest);
    let flag = |name: &str| rest.iter().any(|a| a == name);
    let value = |name: &str| {
        rest.iter()
            .position(|a| a == name)
            .and_then(|i| rest.get(i + 1))
            .cloned()
    };
    if let Some(workload) = value("--count") {
        rayon::ThreadPoolBuilder::new()
            .num_threads(1)
            .use_current_thread()
            .build_global()
            .expect("the rayon pool starts once");
        let runs = value("--runs").and_then(|r| r.parse().ok()).unwrap_or(10);
        count_instructions(&workload, runs);
        return;
    }
    rayon::ThreadPoolBuilder::new()
        .num_threads(options.threads)
        .build_global()
        .expect("the rayon pool starts once");

    let levels_only = flag("--bandwidth") || flag("--scaling");
    if levels_only && !flag("--all") {
        options.filter = vec!["none".into()];
    }
    let mut bench = Bench::new("asterune", options);
    let threads = bench.options().threads;
    let mut allocations = serde_json::Map::new();
    if !(levels_only && !flag("--all")) {
        level_one(&mut bench, threads, &mut allocations);
    }
    let mut extra = serde_json::Map::new();
    extra.insert("allocations_per_run".into(), allocations.into());
    if flag("--bandwidth") || flag("--all") {
        extra.insert("bandwidth".into(), level_two(threads));
    }
    if flag("--scaling") || flag("--all") {
        extra.insert("scaling".into(), level_three(flag("--quick-scaling")));
    }
    bench.finish_with(extra.into());
}

fn level_one(
    bench: &mut Bench,
    threads: usize,
    allocations: &mut serde_json::Map<String, serde_json::Value>,
) {
    bench.iter(
        "simple_insert",
        sizes::SIMPLE_INSERT,
        1,
        || (),
        |_| {
            let mut world = EntityWorld::new();
            world.spawn_batch(
                OwnerId::NONE,
                (0..sizes::SIMPLE_INSERT).map(|_| standard()),
                None,
            );
            world
        },
    );

    bench.iter(
        "simple_iter",
        sizes::SIMPLE_ITER,
        1,
        || {
            let mut world = EntityWorld::new();
            world.spawn_batch(
                OwnerId::NONE,
                (0..sizes::SIMPLE_ITER).map(|_| standard()),
                None,
            );
            let query = world.query().read::<Velocity>().write::<Position>().build();
            let (p, v) = (world.field(Position::v), world.field(Velocity::v));
            (world, query, p, v)
        },
        |(world, query, p, v)| {
            let (p, v) = (*p, *v);
            query.for_each_chunk(world, |chunk| {
                let position = chunk.write(p);
                let velocity = chunk.read(v);
                for (position, velocity) in position.iter_mut().zip(velocity) {
                    *position += *velocity;
                }
            });
        },
    );

    bench.iter(
        "fragmented_iter",
        sizes::FRAGMENTED_PER_TYPE * sizes::FRAGMENTED_TYPES,
        1,
        || {
            let mut world = EntityWorld::new();
            fragmented!(world; Z0, Z1, Z2, Z3, Z4, Z5, Z6, Z7, Z8, Z9, Z10, Z11, Z12, Z13, Z14, Z15, Z16, Z17, Z18, Z19, Z20, Z21, Z22, Z23, Z24, Z25);
            let query = world.query().write::<Data>().build();
            let data = world.field(Data::v);
            (world, query, data)
        },
        |(world, query, data)| {
            let data = *data;
            query.for_each_chunk(world, |chunk| {
                for d in chunk.write(data) {
                    *d *= 2.0;
                }
            });
        },
    );

    bench.iter(
        "heavy_compute",
        sizes::HEAVY_COMPUTE,
        threads,
        || {
            let mut world = EntityWorld::new();
            world.spawn_batch(
                OwnerId::NONE,
                (0..sizes::HEAVY_COMPUTE).map(|_| {
                    (
                        Transform {
                            m: Mat4::from_axis_angle(Vec3::X, 1.2),
                        },
                        Position { v: Vec3::X },
                        Rotation { v: Vec3::X },
                        Velocity { v: Vec3::X },
                    )
                }),
                None,
            );
            let query = world
                .query()
                .write::<Position>()
                .write::<Transform>()
                .build();
            let (p, m) = (world.field(Position::v), world.field(Transform::m));
            (world, query, p, m)
        },
        |(world, query, p, m)| {
            let (p, m) = (*p, *m);
            query.par_for_each_chunk(world, |chunk| {
                let position = chunk.write(p);
                let matrix = chunk.write(m);
                for (position, matrix) in position.iter_mut().zip(matrix) {
                    kernels::heavy(matrix, position);
                }
            });
        },
    );

    bench.iter(
        "add_remove",
        sizes::ADD_REMOVE,
        1,
        || {
            let mut world = EntityWorld::new();
            let mut entities = Vec::new();
            world.spawn_batch(
                OwnerId::NONE,
                (0..sizes::ADD_REMOVE).map(|_| (A { v: 0.0 },)),
                Some(&mut entities),
            );
            (world, entities)
        },
        |(world, entities)| {
            for &entity in entities.iter() {
                world.insert(entity, B { v: 0.0 });
            }
            for &entity in entities.iter() {
                world.remove::<B>(entity);
            }
        },
    );

    let mut schedule_state = schedule_world();
    allocations.insert(
        "schedule".into(),
        allocations_during(|| {
            schedule_state
                .1
                .run_phase(&mut schedule_state.0, Phase(0), 0.0)
        })
        .into(),
    );
    bench.iter(
        "schedule",
        sizes::SCHEDULE_PER_SET * 4,
        threads,
        schedule_world,
        |(world, schedule)| schedule.run_phase(world, Phase(0), 0.0),
    );

    bench.iter(
        "serialize",
        sizes::SERIALIZE,
        1,
        || {
            let mut world = EntityWorld::new();
            world.spawn_batch(
                OwnerId::NONE,
                (0..sizes::SERIALIZE).map(|_| standard()),
                None,
            );
            let query = world
                .query()
                .read::<Transform>()
                .read::<Position>()
                .read::<Rotation>()
                .read::<Velocity>()
                .build();
            (world, query, Vec::<u8>::with_capacity(1 << 20))
        },
        |(world, query, out)| {
            out.clear();
            world.save_query(query, out);
            out.len()
        },
    );

    bench.iter_batched("spawn_batch", sizes::SPAWN_BATCH, 1, spawn_world, |world| {
        world.spawn_batch(
            OwnerId::NONE,
            (0..sizes::SPAWN_BATCH).map(pose_bundle),
            None,
        )
    });
    {
        let mut world = spawn_world();
        allocations.insert(
            "spawn_batch".into(),
            allocations_during(|| {
                world.spawn_batch(
                    OwnerId::NONE,
                    (0..sizes::SPAWN_BATCH).map(pose_bundle),
                    None,
                );
            })
            .into(),
        );
    }

    bench.iter_batched(
        "despawn_batch",
        sizes::DESPAWN_BATCH,
        1,
        || {
            let mut world = EntityWorld::new();
            let mut entities = Vec::new();
            world.spawn_batch(
                OwnerId::NONE,
                (0..sizes::DESPAWN_BATCH).map(pose_bundle),
                Some(&mut entities),
            );
            (world, entities)
        },
        |(world, entities)| {
            for &entity in entities.iter() {
                world.despawn(entity);
            }
        },
    );

    let mut cell_state = cell_world();
    cell_step(&mut cell_state);
    allocations.insert(
        "cell_move".into(),
        allocations_during(|| cell_step(&mut cell_state)).into(),
    );
    bench.iter(
        "cell_move",
        sizes::CELL_MOVE,
        threads,
        cell_world,
        cell_step,
    );

    bench.iter(
        "changed_scan",
        sizes::CHANGED_SCAN,
        1,
        || {
            let mut world = EntityWorld::new();
            let mut entities = Vec::new();
            world.spawn_batch(
                OwnerId::NONE,
                (0..sizes::CHANGED_SCAN).map(pose_bundle),
                Some(&mut entities),
            );
            let changed = world.query().changed::<Pose>().build();
            (world, entities, changed)
        },
        |(world, entities, changed)| {
            for &entity in entities.iter().take(sizes::CHANGED_COUNT) {
                let mut pose = world.get::<Pose>(entity).expect("alive");
                pose.position.x += 1.0;
                world.set(entity, pose);
            }
            let mut rows = 0;
            changed.for_each_chunk_ref(world, |chunk| rows += chunk.len());
            rows
        },
    );

    let mut command_state = command_world();
    command_step(&mut command_state);
    allocations.insert(
        "command_apply".into(),
        allocations_during(|| command_step(&mut command_state)).into(),
    );
    bench.iter(
        "command_apply",
        sizes::COMMAND_APPLY,
        1,
        command_world,
        command_step,
    );

    let (mut world, mut system) = motion_world(1_000_000);
    system.run(&mut world);
    allocations.insert(
        "motion".into(),
        allocations_during(|| system.run(&mut world)).into(),
    );
    drop((world, system));
    bench.iter(
        "motion",
        1_000_000,
        threads,
        || motion_world(1_000_000),
        |(world, system)| system.run(world),
    );
}

fn spawn_world() -> EntityWorld {
    let mut world = EntityWorld::new();
    let mut warm = Vec::new();
    world.spawn_batch(
        OwnerId::NONE,
        (0..sizes::SPAWN_BATCH).map(pose_bundle),
        Some(&mut warm),
    );
    for entity in warm {
        world.despawn(entity);
    }
    world
}

fn schedule_world() -> (EntityWorld, Schedule) {
    let mut world = EntityWorld::new();
    let zero = A { v: 0.0 };
    world.spawn_batch(
        OwnerId::NONE,
        (0..sizes::SCHEDULE_PER_SET).map(|_| (zero, B { v: 0.0 })),
        None,
    );
    world.spawn_batch(
        OwnerId::NONE,
        (0..sizes::SCHEDULE_PER_SET).map(|_| (zero, B { v: 0.0 }, C { v: 0.0 })),
        None,
    );
    world.spawn_batch(
        OwnerId::NONE,
        (0..sizes::SCHEDULE_PER_SET).map(|_| (zero, B { v: 0.0 }, C { v: 0.0 }, D { v: 0.0 })),
        None,
    );
    world.spawn_batch(
        OwnerId::NONE,
        (0..sizes::SCHEDULE_PER_SET).map(|_| (zero, B { v: 0.0 }, C { v: 0.0 }, E { v: 0.0 })),
        None,
    );
    let (a, b, c, d, e) = (
        world.field(A::v),
        world.field(B::v),
        world.field(C::v),
        world.field(D::v),
        world.field(E::v),
    );
    let mut schedule = Schedule::new();
    let ab = world.query().write::<A>().write::<B>().build();
    let cd = world.query().write::<C>().write::<D>().build();
    let ce = world.query().write::<C>().write::<E>().build();
    fn swap_system(
        x: asterune_entities::Field<f32>,
        y: asterune_entities::Field<f32>,
    ) -> impl FnMut(&mut asterune_entities::SystemContext<'_>) + Send + Sync + 'static {
        move |ctx| {
            ctx.par_for_each_chunk(0, |chunk, _| {
                let (x, y) = (chunk.write(x), chunk.write(y));
                for (x, y) in x.iter_mut().zip(y.iter_mut()) {
                    std::mem::swap(x, y);
                }
            })
        }
    }
    schedule.add("ab", Phase(0), vec![ab], swap_system(a, b));
    schedule.add("cd", Phase(0), vec![cd], swap_system(c, d));
    schedule.add("ce", Phase(0), vec![ce], swap_system(c, e));
    schedule.run_phase(&mut world, Phase(0), 0.0);
    (world, schedule)
}

type CellState = (
    EntityWorld,
    QueryState,
    asterune_entities::Field<Vec3>,
    bool,
);

fn cell_world() -> CellState {
    let mut world = EntityWorld::new();
    let position = world.field(Pose::position);
    world.set_spatial(position, 64.0);
    world.spawn_batch(
        OwnerId::NONE,
        (0..sizes::CELL_MOVE).map(|i| {
            let mut rng = harness::Rng::new(i as u64 + 7);
            let (_, rotation, linear, angular) = kernels::motion_state(i);
            (
                Pose {
                    position: Vec3::new(rng.range(0.0, 1024.0), 0.0, rng.range(0.0, 1024.0)),
                    rotation,
                    scale: 1.0,
                },
                Motion { linear, angular },
            )
        }),
        None,
    );
    let query = world.query().write::<Pose>().build();
    (world, query, position, false)
}

fn cell_step((world, query, position, back): &mut CellState) {
    let position = *position;
    let step = if *back { -64.0 } else { 64.0 };
    *back = !*back;
    query.for_each_chunk(world, |chunk| {
        for (i, p) in chunk.write(position).iter_mut().enumerate() {
            if (chunk.entities()[i].index % 10) == 0 {
                p.x += step;
            }
        }
    });
    world.maintain();
}

type CommandState = (EntityWorld, Vec<Entity>, CommandBuffer, QueryState);

fn command_world() -> CommandState {
    let mut world = EntityWorld::new();
    let mut entities = Vec::new();
    world.spawn_batch(
        OwnerId::NONE,
        (0..sizes::COMMAND_APPLY).map(pose_bundle),
        Some(&mut entities),
    );
    let all = world.query().with::<Pose>().build();
    (world, entities, CommandBuffer::new(), all)
}

fn command_step((world, entities, commands, all): &mut CommandState) {
    for &entity in entities.iter() {
        commands.despawn(entity);
    }
    for i in 0..sizes::COMMAND_APPLY {
        commands.spawn(pose_bundle(i));
    }
    world.apply(commands);
    entities.clear();
    all.for_each_chunk_ref(world, |chunk| entities.extend_from_slice(chunk.entities()));
}

fn stream_copy(src: &[u64], dst: &mut [u64]) {
    use rayon::prelude::*;
    dst.par_chunks_mut(1 << 16)
        .zip(src.par_chunks(1 << 16))
        .for_each(|(d, s)| d.copy_from_slice(s));
}

fn best_of(runs: usize, mut f: impl FnMut()) -> f64 {
    f();
    let mut best = f64::MAX;
    let mut samples = Vec::new();
    for _ in 0..runs {
        let start = Instant::now();
        f();
        let s = start.elapsed().as_secs_f64();
        samples.push(s);
        best = best.min(s);
    }
    samples.sort_by(f64::total_cmp);
    samples[samples.len() / 2]
}

fn level_two(threads: usize) -> serde_json::Value {
    let words = (1usize << 30) / 8;
    let src: Vec<u64> = (0..words as u64).collect();
    let mut dst = vec![0u64; words];
    let copy = best_of(9, || stream_copy(&src, &mut dst));
    let bandwidth = (2 * words * 8) as f64 / copy / 1e9;
    drop((src, dst));
    eprintln!("bandwidth  copy {bandwidth:.1} GB/s ({threads} threads)");

    let count = 10_000_000;
    let mut world = EntityWorld::new();
    world.spawn_batch(
        OwnerId::NONE,
        (0..count).map(|i| {
            (
                Position {
                    v: Vec3::splat(i as f32),
                },
                Velocity { v: Vec3::X },
            )
        }),
        None,
    );
    let (p, v) = (world.field(Position::v), world.field(Velocity::v));
    let mut q = world.query().write::<Position>().read::<Velocity>().build();
    let iter = best_of(9, || {
        q.par_for_each_chunk(&mut world, |chunk| {
            let position = chunk.write(p);
            let velocity = chunk.read(v);
            for (position, velocity) in position.iter_mut().zip(velocity) {
                *position += *velocity;
            }
        })
    });
    let iter_bytes = count * (12 + 12 + 12);
    let iter_bandwidth = iter_bytes as f64 / iter / 1e9;
    drop(world);

    let (mut world, mut system) = motion_world(count);
    let motion = best_of(9, || system.run(&mut world));
    let motion_bytes = count * (12 + 16 + 12 + 12 + 12 + 16);
    let motion_bandwidth = motion_bytes as f64 / motion / 1e9;
    drop((world, system));
    eprintln!(
        "bandwidth  simple_iter {iter_bandwidth:.1} GB/s ({:.0}%), motion {motion_bandwidth:.1} GB/s ({:.0}%)",
        100.0 * iter_bandwidth / bandwidth,
        100.0 * motion_bandwidth / bandwidth
    );
    json!({
        "threads": threads,
        "copy_bytes": 2 * words * 8,
        "copy_gb_per_s": bandwidth,
        "entities": count,
        "simple_iter_ms": iter * 1000.0,
        "simple_iter_gb_per_s": iter_bandwidth,
        "simple_iter_share": iter_bandwidth / bandwidth,
        "motion_ms": motion * 1000.0,
        "motion_gb_per_s": motion_bandwidth,
        "motion_share": motion_bandwidth / bandwidth,
    })
}

fn level_three(quick: bool) -> serde_json::Value {
    let counts: &[usize] = if quick {
        &[1_000, 100_000, 1_000_000]
    } else {
        &[1_000, 10_000, 100_000, 1_000_000, 10_000_000]
    };
    let thread_counts = [1usize, 2, 4, 8, 16];
    let mut rows = Vec::new();
    for &count in counts {
        let (mut world, mut system) = motion_world(count);
        let mut single = 0.0;
        for &threads in &thread_counts {
            let pool = rayon::ThreadPoolBuilder::new()
                .num_threads(threads)
                .build()
                .expect("a pool");
            let runs = (20_000_000 / count).clamp(9, 2000);
            let seconds = pool.install(|| best_of(runs, || system.run(&mut world)));
            if threads == 1 {
                single = seconds;
            }
            let efficiency = single / (seconds * threads as f64);
            let ns = seconds * 1e9 / count as f64;
            eprintln!(
                "scaling    {count:>9} entities {threads:>2}t  {:>10.3} ms  {ns:>6.2} ns/entity  efficiency {:>5.1}%",
                seconds * 1000.0,
                efficiency * 100.0
            );
            rows.push(json!({
                "entities": count,
                "threads": threads,
                "ms": seconds * 1000.0,
                "ns_per_entity": ns,
                "parallel_efficiency": efficiency,
            }));
        }
    }
    serde_json::Value::Array(rows)
}

fn count_instructions(workload: &str, runs: usize) {
    let run = |f: &mut dyn FnMut()| {
        for _ in 0..runs {
            entities_bench_measured(f);
        }
    };
    match workload {
        "simple_insert" => run(&mut || {
            let mut world = EntityWorld::new();
            world.spawn_batch(
                OwnerId::NONE,
                (0..sizes::SIMPLE_INSERT).map(|_| standard()),
                None,
            );
            std::hint::black_box(&world);
        }),
        "simple_iter" => {
            let mut world = EntityWorld::new();
            world.spawn_batch(
                OwnerId::NONE,
                (0..sizes::SIMPLE_ITER).map(|_| standard()),
                None,
            );
            let mut query = world.query().read::<Velocity>().write::<Position>().build();
            let (p, v) = (world.field(Position::v), world.field(Velocity::v));
            run(&mut || {
                query.for_each_chunk(&mut world, |chunk| {
                    let position = chunk.write(p);
                    for (position, velocity) in position.iter_mut().zip(chunk.read(v)) {
                        *position += *velocity;
                    }
                })
            });
        }
        "fragmented_iter" => {
            let mut world = EntityWorld::new();
            fragmented!(world; Z0, Z1, Z2, Z3, Z4, Z5, Z6, Z7, Z8, Z9, Z10, Z11, Z12, Z13, Z14, Z15, Z16, Z17, Z18, Z19, Z20, Z21, Z22, Z23, Z24, Z25);
            let mut query = world.query().write::<Data>().build();
            let data = world.field(Data::v);
            run(&mut || {
                query.for_each_chunk(&mut world, |chunk| {
                    for d in chunk.write(data) {
                        *d *= 2.0;
                    }
                })
            });
        }
        "add_remove" => {
            let mut world = EntityWorld::new();
            let mut entities = Vec::new();
            world.spawn_batch(
                OwnerId::NONE,
                (0..sizes::ADD_REMOVE).map(|_| (A { v: 0.0 },)),
                Some(&mut entities),
            );
            run(&mut || {
                for &entity in entities.iter() {
                    world.insert(entity, B { v: 0.0 });
                }
                for &entity in entities.iter() {
                    world.remove::<B>(entity);
                }
            });
        }
        "serialize" => {
            let mut world = EntityWorld::new();
            world.spawn_batch(
                OwnerId::NONE,
                (0..sizes::SERIALIZE).map(|_| standard()),
                None,
            );
            let mut query = world
                .query()
                .read::<Transform>()
                .read::<Position>()
                .read::<Rotation>()
                .read::<Velocity>()
                .build();
            let mut out = Vec::with_capacity(1 << 20);
            run(&mut || {
                out.clear();
                world.save_query(&mut query, &mut out);
            });
        }
        "spawn_batch" => {
            let mut world = spawn_world();
            run(&mut || {
                world.spawn_batch(
                    OwnerId::NONE,
                    (0..sizes::SPAWN_BATCH).map(pose_bundle),
                    None,
                );
                world.clear();
            });
        }
        "despawn_batch" => {
            let mut world = EntityWorld::new();
            let mut entities = Vec::new();
            run(&mut || {
                entities.clear();
                world.spawn_batch(
                    OwnerId::NONE,
                    (0..sizes::DESPAWN_BATCH).map(pose_bundle),
                    Some(&mut entities),
                );
                for &entity in entities.iter() {
                    world.despawn(entity);
                }
            });
        }
        "cell_move" => {
            let mut state = cell_world();
            run(&mut || cell_step(&mut state));
        }
        "changed_scan" => {
            let mut world = EntityWorld::new();
            let mut entities = Vec::new();
            world.spawn_batch(
                OwnerId::NONE,
                (0..sizes::CHANGED_SCAN).map(pose_bundle),
                Some(&mut entities),
            );
            let mut changed = world.query().changed::<Pose>().build();
            run(&mut || {
                for &entity in entities.iter().take(sizes::CHANGED_COUNT) {
                    let mut pose = world.get::<Pose>(entity).expect("alive");
                    pose.position.x += 1.0;
                    world.set(entity, pose);
                }
                let mut rows = 0;
                changed.for_each_chunk_ref(&world, |chunk| rows += chunk.len());
                std::hint::black_box(rows);
            });
        }
        "command_apply" => {
            let mut state = command_world();
            run(&mut || command_step(&mut state));
        }
        other => panic!("no instruction count for {other}"),
    }
}
