use std::path::{Path, PathBuf};

use asterune_game_core::scripting::{ScriptHost, ScriptLogLevel};

use asterune_game_core::WorldRef;
use asterune_game_core::world::World;

const PLACE_DIRECTORIES: &[&str] = &[
    "../../tests/places",
    "../../engine/assets/scripts/places",
    "../../engine/dev/places/demos",
    "../../engine/dev/places/lighting",
    "../../engine/dev/places/water",
    "../../engine/dev/places/audio",
    "../../engine/dev/places/performance",
];

fn places() -> Vec<PathBuf> {
    let root = Path::new(env!("CARGO_MANIFEST_DIR"));
    let mut found = Vec::new();
    for directory in PLACE_DIRECTORIES {
        let directory = root.join(directory);
        let entries = std::fs::read_dir(&directory)
            .unwrap_or_else(|error| panic!("{} is not readable: {error}", directory.display()));
        for entry in entries {
            let path = entry.expect("directory entry").path();
            if path
                .extension()
                .is_some_and(|extension| extension == "astra")
            {
                found.push(path);
            }
        }
    }
    found.sort();
    found
}

fn boot(source: &str, name: &str) -> Vec<String> {
    let world = WorldRef::new(World::new());
    world
        .borrow_mut()
        .add_player_standing(1, "BootPlayer", glam::Vec3::ZERO);
    let host = ScriptHost::new(world.clone(), "PlaceBoot").expect("script host");
    host.fire_player_added(1);

    let mut errors: Vec<String> = Vec::new();
    if let Err(error) = host.run(source, name) {
        errors.push(format!("failed to compile: {error}"));
    }
    for _ in 0..10 {
        host.step(1.0 / 60.0);
    }
    for log in host.drain_logs() {
        if log.level == ScriptLogLevel::Error {
            let first = log.message.lines().next().unwrap_or_default().to_owned();
            if !errors.contains(&first) {
                errors.push(first);
            }
        }
    }
    errors
}

#[cfg(feature = "navigation")]
#[test]
#[ignore = "opens a sample or dev place in the old place format"]
fn shipped_places_boot_without_errors() {
    let places = places();
    assert!(
        places.len() >= 40,
        "found only {} places; the directory list is probably wrong",
        places.len()
    );

    let next = std::sync::atomic::AtomicUsize::new(0);
    let threads = std::thread::available_parallelism().map_or(4, |count| count.get());
    let mut broken: Vec<(usize, String)> = std::thread::scope(|scope| {
        let workers: Vec<_> = (0..threads.min(places.len()))
            .map(|_| {
                scope.spawn(|| {
                    let mut broken = Vec::new();
                    loop {
                        let index = next.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
                        let Some(path) = places.get(index) else {
                            return broken;
                        };
                        let name = path
                            .file_name()
                            .and_then(|name| name.to_str())
                            .unwrap_or_default()
                            .to_owned();
                        let source = std::fs::read_to_string(path).unwrap_or_else(|error| {
                            panic!("{} is not readable: {error}", path.display())
                        });
                        for error in boot(&source, &name) {
                            broken.push((index, format!("  {name}: {error}")));
                        }
                    }
                })
            })
            .collect();
        workers
            .into_iter()
            .flat_map(|worker| worker.join().expect("a place's boot panicked"))
            .collect()
    });
    broken.sort();
    let broken: Vec<String> = broken.into_iter().map(|(_, line)| line).collect();

    assert!(
        broken.is_empty(),
        "these places raise while loading, and a place that raises stops — \
         everything after the raise never runs, so the symptom is a missing \
         world rather than a broken line:\n{}",
        broken.join("\n")
    );
}

#[test]
#[ignore = "opens a sample or dev place in the old place format"]
fn performance_places_build_workloads() {
    for (name, class, expected) in [
        ("idle", "Object", 1),
        ("static-city", "Object", 6401),
        ("moving-parts", "Object", 577),
        ("physics-yard", "Object", 513),
        ("light-storm", "PointLight", 128),
        ("particle-storm", "ParticleEmitter", 96),
        ("water-glass", "Object", 577),
        ("gui-wall", "TextLabel", 1200),
        ("avatar-crowd", "Sound", 64),
        ("read-city", "Object", 1601),
    ] {
        let source = std::fs::read_to_string(
            Path::new(env!("CARGO_MANIFEST_DIR"))
                .join("../../engine/dev/places/performance")
                .join(format!("{name}.astra")),
        )
        .unwrap();
        let world = WorldRef::new(World::new());
        world
            .borrow_mut()
            .add_player_standing(1, "BootPlayer", glam::Vec3::ZERO);
        let host = ScriptHost::new(world.clone(), "PerformanceBoot").unwrap();
        host.fire_player_added(1);
        host.run(&source, name).unwrap();
        let count = world
            .borrow()
            .instances()
            .iter()
            .filter(|n| n.class.name() == class)
            .count();
        assert!(
            count >= expected,
            "{name}: expected {expected} {class}, got {count}"
        );
        let moving = world
            .borrow()
            .drawables()
            .find(|p| world.borrow().node(p.id).unwrap().name == "Mover")
            .map(|p| (p.id, p.world.position));
        for _ in 0..180 {
            host.step(1.0 / 60.0);
        }
        if let Some((id, before)) = moving {
            assert_ne!(world.borrow().world_pose(id).unwrap().position, before);
        }
        if name == "physics-yard" {
            assert_eq!(
                world
                    .borrow()
                    .drawables()
                    .filter(|p| p
                        .object
                        .body
                        .as_ref()
                        .is_some_and(|body| body.linear_velocity.y == 16.0))
                    .count(),
                512
            );
        }
        let errors: Vec<_> = host
            .drain_logs()
            .into_iter()
            .filter(|l| l.level == ScriptLogLevel::Error)
            .collect();
        assert!(errors.is_empty(), "{name}: {errors:?}");
    }
}
