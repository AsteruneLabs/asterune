use std::collections::BTreeMap;

use asterune_game_core::WorldRef;
use asterune_game_core::datamodel::RuntimeContext;
use asterune_game_core::providers::{Providers, Side};
use asterune_game_core::scripting;
use asterune_game_core::scripting::{ScriptHost, ScriptLogLevel};
use asterune_game_core::serialize::load_astx;
use asterune_game_core::session::GameIdentity;
use asterune_game_core::world::World;

fn main() {
    if let Err(error) = run() {
        eprintln!("run-place: {error}");
        std::process::exit(1);
    }
}

fn run() -> Result<(), Box<dyn std::error::Error>> {
    let path = std::env::args()
        .nth(1)
        .ok_or("usage: run_place <place.astx> [frames]")?;
    let frames: u32 = std::env::args()
        .nth(2)
        .and_then(|value| value.parse().ok())
        .unwrap_or(120);
    let place_id: i64 = asterune_env::PLACE_ID.parse().unwrap_or(0);
    let place_version: i32 = asterune_env::PLACE_VERSION.parse().unwrap_or(1);
    let place_name = asterune_env::PLACE_NAME
        .string()
        .unwrap_or_else(|| "Converted Place".to_owned());
    let bytes = std::fs::read(&path)?;
    let arena = load_astx(&bytes).map_err(|error| error.to_string())?;
    println!("loaded {} instances", arena.iter().count());

    let context = RuntimeContext::from_env();
    let world = WorldRef::new(World::from_instance_arena(context, arena)?);
    println!(
        "world: gravity {:.1}, clock {:.2}, ambient {:?}",
        world.borrow().gravity,
        world.borrow().lighting.clock_time,
        world.borrow().lighting.ambient
    );
    scripting::install_asterune_packages(&mut world.borrow_mut());
    let host = ScriptHost::new(world.clone(), &place_name)?;
    host.allow_local_scripts();

    let viewport = asterune_env::VIEWPORT
        .string()
        .and_then(|value| {
            let (width, height) = value.split_once(['x', 'X'])?;
            Some((width.trim().parse().ok()?, height.trim().parse().ok()?))
        })
        .unwrap_or((1280, 720));
    host.set_gui_viewport(viewport);

    if place_id != 0 {
        let world = host.world_ref();
        let mut world = world.borrow_mut();
        world.places_mut().set_place_id(place_id);
        world.set_game_identity(GameIdentity {
            game_id: place_id,
            place_version,
            ..Default::default()
        });
        world.set_server_id("00000000-0000-0000-0000-000000000000");
        println!("running as place {place_id}, version {place_version}");
    }

    let join_at: u32 = std::env::args()
        .nth(3)
        .and_then(|value| value.parse().ok())
        .unwrap_or(30);
    let act_source = asterune_env::ACT_LUA.string().filter(|s| !s.is_empty());
    let clicks: Vec<(u32, String)> = asterune_env::CLICK
        .string()
        .filter(|value| !value.is_empty())
        .map(|value| {
            value
                .split(';')
                .filter_map(|entry| {
                    let (frame, name) = entry.split_once('=')?;
                    Some((frame.trim().parse().ok()?, name.trim().to_owned()))
                })
                .collect()
        })
        .unwrap_or_default();
    let act_frame: u32 = asterune_env::ACT_FRAME.parse().unwrap_or(join_at + 120);
    let mut stores = Providers::in_memory();
    let mut errors: BTreeMap<String, usize> = BTreeMap::new();
    let mut prints = 0usize;
    for frame in 0..frames {
        if frame == join_at {
            world
                .borrow_mut()
                .add_player_standing(1, "TestPlayer", glam::Vec3::new(0.0, 5.0, 0.0));
            host.fire_player_added(1);
            println!("player joined at frame {frame}");
        }
        for (_, full_name) in clicks.iter().filter(|(at, _)| *at == frame) {
            let found = {
                let world = world.borrow();
                world
                    .instances()
                    .iter()
                    .find(|node| {
                        world.instances().full_name(node.id).as_deref() == Some(full_name.as_str())
                    })
                    .map(|node| node.id)
            };
            match found {
                Some(id) => {
                    println!("clicking {full_name} at frame {frame}");
                    host.fire_gui_signal(id, "Pressed");
                    host.fire_gui_signal(id, "Activated");
                    host.fire_gui_signal(id, "Released");
                }
                None => println!("no instance named {full_name} to click"),
            }
        }
        if frame == act_frame
            && let Some(source) = &act_source
        {
            println!("acting at frame {frame}");
            if let Err(error) = host.run(source, "act") {
                println!("act failed: {error}");
            }
        }
        host.step_with_world(1.0 / 60.0);
        host.deliver_local_remotes();
        host.settle_service_requests(&mut stores, Side::Authority);
        for log in host.drain_logs() {
            match log.level {
                ScriptLogLevel::Error => {
                    *errors.entry(normalize(&log.message)).or_default() += 1;
                }
                _ => prints += 1,
            }
        }
        if frame == 0 {
            println!("first frame stepped");
        }
    }
    {
        let world = world.borrow();
        let objects = world.objects().count();
        let bodies = world.player_bodies().len();
        let instances = world.instances().iter().count();
        println!(
            "\nworld after {frames} frames: {instances} instances, {objects} objects, {bodies} player bodies"
        );
    }
    if let Some(source) = asterune_env::RUN_LUA.string().filter(|s| !s.is_empty()) {
        match host.run(&source, "query") {
            Ok(()) => {}
            Err(error) => println!("query failed: {error}"),
        }
        for log in host.drain_logs() {
            println!("query: {}", log.message);
        }
    }
    println!("stepped {frames} frames; {prints} script prints/warnings");
    println!("distinct script errors: {}", errors.len());
    let mut ranked: Vec<_> = errors.into_iter().collect();
    ranked.sort_by_key(|(_, count)| std::cmp::Reverse(*count));
    for (message, count) in ranked.iter().take(40) {
        println!("{count:>6}  {message}");
    }
    Ok(())
}

fn normalize(message: &str) -> String {
    let mut out = String::with_capacity(message.len());
    let mut in_digits = false;
    for ch in message.chars().take(300) {
        if ch.is_ascii_digit() {
            if !in_digits {
                out.push('#');
                in_digits = true;
            }
        } else {
            in_digits = false;
            out.push(ch);
        }
    }
    out
}
