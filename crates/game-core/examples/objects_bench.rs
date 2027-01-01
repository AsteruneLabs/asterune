use std::alloc::{GlobalAlloc, Layout, System};
use std::path::Path;
use std::sync::atomic::{AtomicU64, Ordering::Relaxed};
use std::time::Instant;

use asterune_game_core::WorldRef;
use asterune_game_core::instance::object::{ComponentKind, Pose};
use asterune_game_core::instance::{ClassId, InstanceId};
use asterune_game_core::layout;
use asterune_game_core::schedule::{
    Frame, FrameHost, HostSystem, Role, ScriptRuntime, Stage, run_frame,
};
use asterune_game_core::scripting;
use asterune_game_core::scripting::{ScriptHost, ScriptLogLevel};
use asterune_game_core::world::{SimulationAuthority, World};
use glam::{Quat, Vec3};
use serde_json::json;

struct Counting;
static LIVE: AtomicU64 = AtomicU64::new(0);
unsafe impl GlobalAlloc for Counting {
    unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
        LIVE.fetch_add(layout.size() as u64, Relaxed);
        unsafe { System.alloc(layout) }
    }
    unsafe fn alloc_zeroed(&self, layout: Layout) -> *mut u8 {
        LIVE.fetch_add(layout.size() as u64, Relaxed);
        unsafe { System.alloc_zeroed(layout) }
    }
    unsafe fn dealloc(&self, pointer: *mut u8, layout: Layout) {
        LIVE.fetch_sub(layout.size() as u64, Relaxed);
        unsafe { System.dealloc(pointer, layout) };
    }
    unsafe fn realloc(&self, pointer: *mut u8, layout: Layout, size: usize) -> *mut u8 {
        LIVE.fetch_sub(layout.size() as u64, Relaxed);
        LIVE.fetch_add(size as u64, Relaxed);
        unsafe { System.realloc(pointer, layout, size) }
    }
}
#[global_allocator]
static ALLOCATOR: Counting = Counting;

const DT: f32 = 1.0 / 60.0;

fn rss_mib() -> f64 {
    std::fs::read_to_string("/proc/self/status")
        .ok()
        .and_then(|status| {
            status
                .lines()
                .find(|line| line.starts_with("VmRSS:"))
                .and_then(|line| line.split_whitespace().nth(1)?.parse::<f64>().ok())
        })
        .map_or(0.0, |kib| kib / 1024.0)
}

fn live_mib() -> f64 {
    LIVE.load(Relaxed) as f64 / (1024.0 * 1024.0)
}

struct Host<'a> {
    world: &'a WorldRef,
    scripts: Option<&'a ScriptHost>,
}

impl FrameHost for Host<'_> {
    fn scripts(&self) -> Option<&dyn ScriptRuntime> {
        self.scripts.map(|scripts| scripts as &dyn ScriptRuntime)
    }
    fn world(&self) -> &WorldRef {
        self.world
    }
    fn run(&mut self, _: HostSystem, _: &mut Frame) {}
}

fn frame(host: &mut Host<'_>) -> (f64, f64) {
    let mut frame = Frame::new(DT, Role::Solo).with_world_step(DT, SimulationAuthority::Standalone);
    let started = Instant::now();
    run_frame(host, &mut frame);
    (
        started.elapsed().as_secs_f64() * 1000.0,
        f64::from(frame.timings().stage(Stage::Simulation)),
    )
}

fn median(mut samples: Vec<f64>) -> f64 {
    samples.sort_by(f64::total_cmp);
    samples[samples.len() / 2]
}

fn mean(samples: &[f64]) -> f64 {
    samples.iter().sum::<f64>() / samples.len() as f64
}

fn p95(mut samples: Vec<f64>) -> f64 {
    samples.sort_by(f64::total_cmp);
    samples[(samples.len() * 95 / 100).min(samples.len() - 1)]
}

fn timed(
    host: &mut Host<'_>,
    frames: usize,
    mut edit: impl FnMut(&mut World, usize),
) -> (f64, f64) {
    let mut samples = Vec::with_capacity(frames);
    for index in 0..frames {
        let started = Instant::now();
        edit(&mut host.world.borrow_mut(), index);
        let (_, _) = frame(host);
        samples.push(started.elapsed().as_secs_f64() * 1000.0);
    }
    (median(samples.clone()), p95(samples))
}

fn count_spatial(world: &World) -> (usize, usize) {
    let instances = world.instances().iter().count();
    (instances, world.objects().count())
}

fn some_leaf(world: &World) -> InstanceId {
    world
        .objects()
        .find(|(_, object)| object.renderable.is_some() && object.body.is_none())
        .map(|(id, _)| id)
        .expect("a drawn Object with no body")
}

fn paint_leaf(world: &mut World, leaf: InstanceId, index: usize) {
    let shade = if index.is_multiple_of(2) { 0.2 } else { 0.8 };
    world
        .edit_builtin(
            leaf,
            ComponentKind::Renderable,
            "Renderable.Color",
            |object| {
                object.renderable.as_mut().unwrap().color = [shade, 0.5, 0.5, 1.0];
            },
        )
        .unwrap();
}

fn move_leaf(world: &mut World, leaf: InstanceId, origin: Vec3, index: usize) {
    let offset = Vec3::new(if index.is_multiple_of(2) { 0.5 } else { 0.0 }, 0.0, 0.0);
    let rotation = world.world_pose(leaf).unwrap().rotation;
    world
        .set_object_world_frame(leaf, "Position", Pose::new(origin + offset, rotation))
        .unwrap();
}

fn leaf_origin(world: &World, leaf: InstanceId) -> Vec3 {
    world.world_pose(leaf).unwrap().position
}

fn build_group(world: &mut World) -> InstanceId {
    let group = world.create_instance(ClassId::Object).unwrap();
    let root = world.world_root_id();
    world.set_instance_parent(group, Some(root));
    for index in 0..1000 {
        let position = Vec3::new(
            (index % 10) as f32 * 2.0,
            5000.0 + ((index / 10) % 10) as f32 * 2.0,
            (index / 100) as f32 * 2.0,
        );
        world.spawn_under(
            asterune_game_core::world_api::Object::block()
                .anchored()
                .size(Vec3::ONE)
                .at(position),
            group,
        );
    }
    group
}

fn build_synthetic(world: &mut World, count: usize) {
    let root = world.world_root_id();
    let mut folder = root;
    let mut group = root;
    for index in 0..count {
        if index % 1000 == 0 {
            folder = world.create_instance(ClassId::Folder).unwrap();
            world.set_instance_parent(folder, Some(root));
        }
        if index % 20 == 0 {
            group = world.create_instance(ClassId::Object).unwrap();
            world.set_instance_parent(group, Some(folder));
        }
        let cell = (index / 20) as f32;
        let position = Vec3::new(
            (cell % 50.0) * 30.0 + (index % 5) as f32 * 3.0,
            (index % 20 / 5) as f32 * 3.0,
            (cell / 50.0).floor() * 30.0,
        );
        world.spawn_under(
            asterune_game_core::world_api::Object::block()
                .anchored()
                .size(Vec3::splat(2.5))
                .at(position),
            group,
        );
    }
}

fn move_group(world: &mut World, group: InstanceId, index: usize) {
    let x = if index.is_multiple_of(2) { 1.0 } else { 0.0 };
    world
        .pivot_object(group, Pose::new(Vec3::new(x, 5009.0, 9.0), Quat::IDENTITY))
        .unwrap();
}

const VEHICLE: &str = include_str!("objects_vehicle.astra");

fn static_place(project: &Path, place: &str, frames: usize) -> serde_json::Value {
    let before = (live_mib(), rss_mib());
    let started = Instant::now();
    let world = if project == Path::new("synthetic") {
        let mut world = World::new();
        build_synthetic(&mut world, place.parse().expect("a count"));
        world
    } else {
        layout::read_scene_world(project, place)
            .expect("the place reads")
            .0
    };
    let load_ms = started.elapsed().as_secs_f64() * 1000.0;
    let after = (live_mib(), rss_mib());
    let (instances, spatial) = count_spatial(&world);
    let world = WorldRef::new(world);
    let mut host = Host {
        world: &world,
        scripts: None,
    };
    for _ in 0..60 {
        frame(&mut host);
    }
    let first_frames = after.0;
    let idle = timed(&mut host, frames, |_, _| {});
    let leaf = some_leaf(&world.borrow());
    let origin = leaf_origin(&world.borrow(), leaf);
    let paint = timed(&mut host, frames, |world, index| {
        paint_leaf(world, leaf, index)
    });
    let moved = timed(&mut host, frames, |world, index| {
        move_leaf(world, leaf, origin, index)
    });
    let group = build_group(&mut world.borrow_mut());
    for _ in 0..30 {
        frame(&mut host);
    }
    let idle_with_group = timed(&mut host, frames, |_, _| {});
    let group_move = timed(&mut host, frames, |world, index| {
        move_group(world, group, index)
    });
    json!({
        "fixture": format!("{}:{place}", project.display()),
        "instances": instances,
        "spatial": spatial,
        "load_ms": load_ms,
        "heap_after_load_mib": first_frames - before.0,
        "rss_after_load_mib": after.1,
        "rss_growth_mib": after.1 - before.1,
        "idle_frame_ms": { "median": idle.0, "p95": idle.1 },
        "paint_leaf_frame_ms": { "median": paint.0, "p95": paint.1 },
        "move_leaf_frame_ms": { "median": moved.0, "p95": moved.1 },
        "idle_with_group_frame_ms": { "median": idle_with_group.0, "p95": idle_with_group.1 },
        "move_1k_group_frame_ms": { "median": group_move.0, "p95": group_move.1 },
        "rss_end_mib": rss_mib(),
        "heap_end_mib": live_mib(),
    })
}

fn vehicle(frames: usize) -> serde_json::Value {
    let world = WorldRef::new(World::new());
    scripting::install_asterune_packages(&mut world.borrow_mut());
    let scripts = ScriptHost::new(world.clone(), "objects bench").expect("a script host");
    scripts.run(VEHICLE, "vehicle").expect("the vehicle builds");
    for log in scripts.drain_logs() {
        assert!(log.level != ScriptLogLevel::Error, "{}", log.message);
    }
    let mut host = Host {
        world: &world,
        scripts: Some(&scripts),
    };
    let (first_frame_ms, _) = frame(&mut host);
    let mut whole = Vec::with_capacity(frames);
    let mut simulation = Vec::with_capacity(frames);
    for _ in 0..frames {
        let (all, sim) = frame(&mut host);
        whole.push(all);
        simulation.push(sim);
    }
    for log in scripts.drain_logs() {
        assert!(log.level != ScriptLogLevel::Error, "{}", log.message);
    }
    json!({
        "fixture": "vehicle: 16 cars, each a chassis + roof + sensor bumper + seat + 4 hinged wheels",
        "bodies": world.borrow().physics_body_count(),
        "sleeping_at_end": world.borrow().sleeping_body_count(),
        "first_frame_ms": first_frame_ms,
        "frame_ms": { "mean": mean(&whole), "median": median(whole.clone()), "p95": p95(whole) },
        "simulation_ms": {
            "mean": mean(&simulation),
            "median": median(simulation.clone()),
            "p95": p95(simulation),
        },
    })
}

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let result = match args.first().map(String::as_str) {
        Some("static") => {
            let project = Path::new(args.get(1).expect("a project directory"));
            let place = args.get(2).expect("a place key");
            let frames = args.get(3).and_then(|s| s.parse().ok()).unwrap_or(300);
            static_place(project, place, frames)
        }
        Some("vehicle") => vehicle(args.get(1).and_then(|s| s.parse().ok()).unwrap_or(600)),
        _ => panic!("objects_bench static PROJECT PLACE [frames] | vehicle [frames]"),
    };
    println!("{}", serde_json::to_string_pretty(&result).unwrap());
}
