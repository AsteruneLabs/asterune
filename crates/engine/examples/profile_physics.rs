use std::time::Instant;

use asterune_game_core::World;
use asterune_game_core::datamodel::RuntimeContext;
use asterune_game_core::serialize::load_astx;

fn main() -> anyhow::Result<()> {
    let available = std::thread::available_parallelism().map_or(1, usize::from);
    let threads = asterune_env::PHYSICS_THREADS
        .parse::<usize>()
        .filter(|threads| *threads > 0)
        .unwrap_or(available.min(4));
    rayon::ThreadPoolBuilder::new()
        .num_threads(threads)
        .build_global()?;
    println!("{threads} physics workers");
    let path = std::env::args()
        .nth(1)
        .expect("usage: profile_physics <place.astx>");
    let arena = load_astx(&std::fs::read(path)?)?;
    let mut world = World::from_instance_arena(RuntimeContext::Server, arena)?;
    let dynamic: Vec<_> = world
        .objects()
        .filter(|(_, object)| object.body.is_some())
        .map(|(id, _)| id)
        .collect();
    println!(
        "{} objects, {} bodies",
        world.objects().count(),
        dynamic.len()
    );
    let describe = |world: &World, id: u64| {
        let name = world
            .node(id)
            .map_or("?", |node| node.name.as_str())
            .to_owned();
        let mesh = world
            .drawable(id)
            .and_then(|drawn| drawn.mesh())
            .map(|mesh| {
                let baked = mesh.baked();
                (baked.vertices.len(), baked.indices.len() / 3)
            });
        let size = world
            .object(id)
            .map_or(glam::Vec3::ZERO, |object| object.size());
        (name, size, mesh)
    };
    for id in &dynamic {
        let (name, size, mesh) = describe(&world, *id);
        let pose = world.world_pose(*id).unwrap_or_default();
        println!("{id} {name} {:?} {size:?} geometry={mesh:?}", pose.position);
    }
    let repeat_contact = std::env::args().any(|arg| arg == "--repeat-contact");
    let initial: Vec<_> = dynamic
        .iter()
        .map(|id| (*id, world.world_pose(*id).unwrap_or_default()))
        .collect();
    println!("repeat authored contacts: {repeat_contact}");
    for second in 0..12 {
        let started = Instant::now();
        for _ in 0..240 {
            if repeat_contact {
                for (id, pose) in &initial {
                    let _ = world.set_object_world_frame(*id, "Transform", *pose);
                    if let Some(body) = world
                        .object_mut(*id)
                        .and_then(|object| object.body.as_mut())
                    {
                        body.linear_velocity = glam::Vec3::ZERO;
                        body.angular_velocity = glam::Vec3::ZERO;
                    }
                }
            }
            world.step(1.0 / 240.0);
        }
        println!(
            "second {second}: {:.3} ms/step",
            started.elapsed().as_secs_f64() * 1000.0 / 240.0
        );
        for id in &dynamic {
            let (Some(pose), Some(body)) = (
                world.world_pose(*id),
                world.object(*id).and_then(|object| object.body.as_ref()),
            ) else {
                continue;
            };
            println!(
                "  {id} {:?} velocity={:?}",
                pose.position, body.linear_velocity
            );
            for other in world.touching_objects(*id) {
                let (name, size, mesh) = describe(&world, other);
                println!("    contact {other} {name} {size:?} geometry={mesh:?}");
            }
        }
    }
    Ok(())
}
