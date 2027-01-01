use std::collections::BTreeMap;

use asterune_core_scripts::GAME_UI;
use asterune_core_scripts::native::character_spawn;
use asterune_game_core::WorldRef;
use asterune_game_core::bundled;
use asterune_game_core::datamodel::RuntimeContext;
use asterune_game_core::instance::InstanceOrigin;
use asterune_game_core::providers::{Providers, Side};
use asterune_game_core::scripting::{ScriptHost, ScriptLogLevel};
use asterune_game_core::serialize::load_astx;
use asterune_game_core::world::World;
use asterune_game_core::{game, scripting};

fn main() {
    if let Err(error) = run() {
        eprintln!("run-game: {error}");
        std::process::exit(1);
    }
}

struct Session {
    world: WorldRef,
    host: ScriptHost,
}

fn start_place(
    bundle: &game::GameBundle,
    place_id: i64,
    context: RuntimeContext,
    from: Option<String>,
    arrival_data: Option<String>,
    arrival_spawn: Option<String>,
) -> Result<Session, Box<dyn std::error::Error>> {
    let place = bundle
        .scene(place_id)
        .ok_or_else(|| format!("the bundle has no place {place_id}"))?;
    let arena = load_astx(&place.bytes()?).map_err(|error| error.to_string())?;
    let world = WorldRef::new(World::from_instance_arena(context, arena)?);
    scripting::install_asterune_packages(&mut world.borrow_mut());
    bundled::install(
        &mut world.borrow_mut(),
        &GAME_UI,
        InstanceOrigin::EngineDefault,
        |_| false,
    );
    let host = ScriptHost::new(world.clone(), &place.entry.title)?;
    host.allow_local_scripts();
    host.set_gui_viewport((1280, 720));
    game::begin_session(&mut host.world_ref().borrow_mut(), bundle, &place.entry.key);
    host.world_ref()
        .borrow_mut()
        .places_mut()
        .set_arrival(from, arrival_data, arrival_spawn);
    println!(
        "\n=== place {} ({}) ===",
        place.entry.key, place.entry.title
    );
    if std::env::var_os("RUN_GAME_PACKAGES").is_some() {
        for package in &bundle.packages {
            println!("package {} astx {} bytes", package.name, package.astx.len());
        }
        let world = host.world_ref().borrow();
        for node in world.instances().iter() {
            let name = world.instances().full_name(node.id).unwrap_or_default();
            if name.contains("Packages") {
                println!("  {name}");
            }
        }
    }
    Ok(Session { world, host })
}

fn run() -> Result<(), Box<dyn std::error::Error>> {
    let path = std::env::args()
        .nth(1)
        .ok_or("usage: run_game <game.astg> [frames] [join-frame]")?;
    let frames: u32 = std::env::args()
        .nth(2)
        .and_then(|value| value.parse().ok())
        .unwrap_or(600);
    let join_at: u32 = std::env::args()
        .nth(3)
        .and_then(|value| value.parse().ok())
        .unwrap_or(30);
    let context = RuntimeContext::from_env();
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

    let bundle = game::load_bundle(&std::fs::read(&path)?).map_err(|error| error.to_string())?;
    println!(
        "{}: {} places, starting at {}",
        bundle.manifest.name,
        bundle.scenes.len(),
        bundle.manifest.start
    );
    let start = match asterune_env::START_PLACE.string() {
        Some(key) => {
            bundle
                .by_key(&key)
                .ok_or_else(|| format!("no place '{key}' in the bundle"))?
                .entry
                .id
        }
        None => bundle.start().entry.id,
    };

    scripting::set_script_stdio_echo(false);
    let mut session = start_place(&bundle, start, context, None, None, None)?;
    let mut stores = Providers::in_memory();
    let mut errors: BTreeMap<String, (String, usize)> = BTreeMap::new();
    let mut prints = 0usize;
    let mut place_changes = 0usize;
    let mut local_frame = 0u32;
    let world_step = std::env::var_os("RUN_GAME_WORLD").is_some();

    for _ in 0..frames {
        if local_frame == join_at {
            session.world.borrow_mut().add_player(1, "TestPlayer");
            if let Err(error) = session
                .host
                .run(character_spawn::ASTRA_TWIN, "Server.CharacterSpawn")
            {
                println!("runtime error: character/Spawn: {error}");
            }
            session.host.fire_player_added(1);
            println!("player joined at local frame {local_frame}");
        }
        for (_, full_name) in clicks.iter().filter(|(at, _)| *at == local_frame) {
            let found = {
                let world = session.world.borrow();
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
                    println!("clicking {full_name} at local frame {local_frame}");
                    session.host.fire_gui_signal(id, "Pressed");
                    session.host.fire_gui_signal(id, "Activated");
                    session.host.fire_gui_signal(id, "Released");
                }
                None => println!("no instance named {full_name} to click"),
            }
        }
        if local_frame == act_frame
            && let Some(source) = &act_source
            && let Err(error) = session.host.run(source, "act")
        {
            println!("act failed: {error}");
        }
        if world_step {
            session.host.step_with_world(1.0 / 60.0);
        } else {
            session.host.step(1.0 / 60.0);
        }
        session.host.deliver_local_remotes();
        session
            .host
            .settle_service_requests(&mut stores, Side::Authority);
        for log in session.host.drain_logs() {
            match log.level {
                ScriptLogLevel::Error => {
                    let (_, count) =
                        errors
                            .entry(without_numbers(&log.message))
                            .or_insert_with(|| {
                                println!("[{local_frame}] error: {}", log.message);
                                (log.message, 0)
                            });
                    *count += 1;
                }
                ScriptLogLevel::Warning => {
                    prints += 1;
                    println!("[{local_frame}] warning: {}", log.message);
                }
                ScriptLogLevel::Output => {
                    prints += 1;
                    println!("[{local_frame}] {}", log.message);
                }
            }
        }
        local_frame += 1;

        let request = session
            .host
            .world_ref()
            .borrow_mut()
            .places_mut()
            .take_requests()
            .into_iter()
            .next();
        if let Some(request) = request {
            place_changes += 1;
            let from = session
                .host
                .world_ref()
                .borrow()
                .places()
                .current_key()
                .to_owned();
            println!(
                "leaving for '{}' at local frame {local_frame}{}{}{}",
                request.place_key,
                request
                    .spawn
                    .as_deref()
                    .map(|spawn| format!(" (spawn '{spawn}')"))
                    .unwrap_or_default(),
                request
                    .session
                    .as_deref()
                    .map(|code| format!(" (session {code})"))
                    .unwrap_or_default(),
                request
                    .data_json
                    .as_deref()
                    .map(|json| format!(" with {json}"))
                    .unwrap_or_default()
            );
            session = start_place(
                &bundle,
                request.place_id,
                context,
                Some(from),
                request.data_json,
                request.spawn,
            )?;
            session
                .host
                .world_ref()
                .borrow_mut()
                .places_mut()
                .set_session(request.session);
            local_frame = 0;
        }
    }

    {
        let world = session.world.borrow();
        println!(
            "\nfinal place: {} instances, {} objects",
            world.instances().iter().count(),
            world.objects().count()
        );
    }
    println!(
        "stepped {frames} frames across {} places",
        place_changes + 1
    );
    {
        let world = session.world.borrow();
        let controlled = world
            .controlled_by(1)
            .and_then(|id| world.node(id).map(|node| node.name.clone()));
        println!("player 1 controls {controlled:?}");
        if let Ok(attribute) = std::env::var("RUN_GAME_ATTRIBUTE") {
            for node in world.instances().iter() {
                if world.instances().attribute(node.id, &attribute).is_some() {
                    let at = world
                        .movement_in(node.id)
                        .and_then(|movement| world.controller_root(movement))
                        .and_then(|root| world.world_pose(root))
                        .map(|pose| pose.position);
                    let movement = world.movement_in(node.id);
                    let motor = movement
                        .and_then(|m| world.controller_motion(m))
                        .map(|m| (m.position, m.velocity, m.move_direction));
                    let owner = movement
                        .and_then(|m| world.controller_root(m))
                        .and_then(|root| world.object(root))
                        .and_then(|object| object.body.as_deref().map(|body| body.network_owner));
                    let mode = movement.map(|m| world.movement_mode(m));
                    println!(
                        "{attribute}: {} #{} at {at:?} motor {motor:?} owner {owner:?} mode {mode:?}",
                        node.name, node.id
                    );
                }
            }
        }
    }
    println!(
        "{prints} script prints/warnings; distinct script errors: {}",
        errors.len()
    );
    let mut ranked: Vec<_> = errors.into_values().collect();
    ranked.sort_by_key(|(_, count)| std::cmp::Reverse(*count));
    for (message, count) in ranked.iter().take(40) {
        println!("{count:>6}  {message}");
    }
    Ok(())
}

fn without_numbers(message: &str) -> String {
    let mut out = String::with_capacity(message.len());
    let mut in_digits = false;
    for ch in message.chars() {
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
