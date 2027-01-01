use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::time::Instant;

use asterune_game_core::WorldRef;
use asterune_game_core::datamodel::RuntimeContext;
use asterune_game_core::providers::{Providers, Side};
use asterune_game_core::schedule::{Frame, FrameHost, HostSystem, Role, run_frame};
use asterune_game_core::scripting;
use asterune_game_core::scripting::{ScriptHost, ScriptLogLevel};
use asterune_game_core::serialize::load_astx;
use asterune_game_core::world::{SimulationAuthority, World};
use serde::Serialize;

const DT: f32 = 1.0 / 60.0;
const JOIN_AT: u32 = 30;
const SAMPLED: usize = 48;

#[derive(Serialize)]
struct Sample {
    frame: u32,
    parts: usize,
    loose: Vec<(String, [f32; 3])>,
    bodies: Vec<(i64, [f32; 3])>,
}

#[derive(Serialize)]
struct PlaceTrace {
    samples: Vec<Sample>,
    errors: BTreeMap<String, usize>,
    prints: usize,
    frame_ms: f64,
}

struct Solo<'a> {
    scripts: &'a ScriptHost,
    services: &'a mut Providers,
}

impl FrameHost for Solo<'_> {
    fn scripts(&self) -> Option<&dyn asterune_game_core::schedule::ScriptRuntime> {
        Some(self.scripts)
    }

    fn world(&self) -> &WorldRef {
        self.scripts.world_ref()
    }

    fn run(&mut self, system: HostSystem, _: &mut Frame) {
        if system == HostSystem::ServiceRequests {
            self.scripts.deliver_local_remotes();
            self.scripts
                .settle_service_requests(self.services, Side::Authority);
        }
    }
}

fn step(scripts: &ScriptHost, services: &mut Providers) {
    let mut frame = Frame::new(DT, Role::Solo).with_world_step(DT, SimulationAuthority::Standalone);
    run_frame(&mut Solo { scripts, services }, &mut frame);
}

fn places(arguments: &[String]) -> Vec<PathBuf> {
    fn walk(path: &Path, found: &mut Vec<PathBuf>) {
        if path.is_dir() {
            let mut entries: Vec<PathBuf> = std::fs::read_dir(path)
                .map(|entries| entries.flatten().map(|entry| entry.path()).collect())
                .unwrap_or_default();
            entries.sort();
            for entry in entries {
                walk(&entry, found);
            }
        } else if path
            .extension()
            .is_some_and(|extension| extension == "astx")
        {
            found.push(path.to_path_buf());
        }
    }
    let mut found = Vec::new();
    if arguments.is_empty() {
        let corpus = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../engine/dev/places");
        walk(&corpus, &mut found);
    }
    for argument in arguments {
        walk(Path::new(argument), &mut found);
    }
    found
}

fn sample(world: &World, frame: u32) -> Sample {
    let mut loose: Vec<(u64, String, [f32; 3])> = world
        .objects()
        .filter(|(_, object)| object.body.is_some())
        .filter_map(|(id, _)| {
            let name = world.node(id)?.name.clone();
            Some((id, name, world.world_pose(id)?.position.to_array()))
        })
        .collect();
    loose.sort_by_key(|(id, _, _)| *id);
    Sample {
        frame,
        parts: world.objects().count(),
        loose: loose
            .into_iter()
            .take(SAMPLED)
            .map(|(_, name, position)| (name, position))
            .collect(),
        bodies: world
            .player_bodies()
            .into_iter()
            .filter_map(|(player, body)| {
                Some((player, world.world_pose(body)?.position.to_array()))
            })
            .collect(),
    }
}

fn run(path: &Path, frames: u32) -> Option<PlaceTrace> {
    let bytes = std::fs::read(path).ok()?;
    let arena = load_astx(&bytes).ok()?;
    let world = WorldRef::new(World::from_instance_arena(RuntimeContext::Server, arena).ok()?);
    scripting::install_asterune_packages(&mut world.borrow_mut());
    let scripts = ScriptHost::new(world.clone(), "frame bench").ok()?;
    scripts.allow_local_scripts();
    scripts.set_gui_viewport((1280, 720));
    let mut services = Providers::in_memory();
    let mut trace = PlaceTrace {
        samples: Vec::new(),
        errors: BTreeMap::new(),
        prints: 0,
        frame_ms: 0.0,
    };
    let mut timed = 0.0f64;
    for frame in 1..=frames {
        if frame == JOIN_AT {
            world.borrow_mut().add_player_standing(
                1,
                "BenchPlayer",
                glam::Vec3::new(0.0, 5.0, 0.0),
            );
            scripts.fire_player_added(1);
        }
        let started = Instant::now();
        step(&scripts, &mut services);
        if frame > JOIN_AT {
            timed += started.elapsed().as_secs_f64() * 1000.0;
        }
        for log in scripts.drain_logs() {
            match log.level {
                ScriptLogLevel::Error => *trace.errors.entry(log.message).or_default() += 1,
                _ => trace.prints += 1,
            }
        }
        if frame == 60 || frame == 120 || frame == frames {
            trace.samples.push(sample(&world.borrow(), frame));
        }
    }
    trace.frame_ms = timed / f64::from(frames.saturating_sub(JOIN_AT).max(1));
    Some(trace)
}

fn main() {
    let mut arguments: Vec<String> = std::env::args().skip(1).collect();
    let mut take = |flag: &str| {
        let at = arguments.iter().position(|argument| argument == flag)?;
        arguments.remove(at);
        (at < arguments.len()).then(|| arguments.remove(at))
    };
    let frames: u32 = take("--frames")
        .and_then(|value| value.parse().ok())
        .unwrap_or(180);
    let trace_path = take("--trace");
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../engine/dev/places");
    let mut traces = BTreeMap::new();
    let mut total = 0.0;
    for path in places(&arguments) {
        let key = path
            .strip_prefix(&root)
            .unwrap_or(&path)
            .to_string_lossy()
            .replace('\\', "/");
        let Some(trace) = run(&path, frames) else {
            println!("{key:<70} not a whole place");
            continue;
        };
        println!(
            "{key:<70} {:>8.4} ms/frame  {} errors",
            trace.frame_ms,
            trace.errors.values().sum::<usize>()
        );
        total += trace.frame_ms;
        traces.insert(key, trace);
    }
    println!(
        "{} places, {:.3} ms/frame summed over them",
        traces.len(),
        total
    );
    if let Some(path) = trace_path {
        std::fs::write(&path, serde_json::to_vec_pretty(&traces).unwrap()).unwrap();
        println!("trace written to {path}");
    }
}
