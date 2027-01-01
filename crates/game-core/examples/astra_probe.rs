use asterune_game_core::WorldRef;
use asterune_game_core::datamodel::RuntimeContext;
use asterune_game_core::schedule::{Frame, Role, run_frame};
use asterune_game_core::scripting::HeadlessHost;
use asterune_game_core::scripting::{ScriptHost, ScriptLogLevel};
use asterune_game_core::serialize;
use asterune_game_core::world::{SimulationAuthority, World};

fn main() {
    let mut arguments = std::env::args().skip(1);
    let Some(path) = arguments.next() else {
        eprintln!("usage: astra_probe <script.astra> [frames]");
        std::process::exit(2);
    };
    let frames: u32 = arguments
        .next()
        .and_then(|value| value.parse().ok())
        .unwrap_or(0);
    let source = match std::fs::read_to_string(&path) {
        Ok(source) => source,
        Err(error) => {
            eprintln!("astra_probe: {path}: {error}");
            std::process::exit(2);
        }
    };
    let world = WorldRef::new(World::new());
    let host = match ScriptHost::new(world.clone(), "Probe") {
        Ok(host) => host,
        Err(error) => {
            eprintln!("astra_probe: {error}");
            std::process::exit(1);
        }
    };
    let solo = asterune_env::PROBE_SOLO.flag();
    if solo {
        host.allow_local_scripts();
    }
    host.set_gui_viewport((1280, 720));
    if asterune_env::PROBE_PLAYER.flag() {
        world
            .borrow_mut()
            .add_player_standing(1, "Prober", glam::Vec3::new(0.0, 5.0, 0.0));
        host.fire_player_added(1);
    }
    let mut errors = 0usize;
    if let Err(error) = host.run(&source, "probe") {
        println!("ERROR {error}");
        errors += 1;
    }
    errors += flush(&host);
    let dt = 1.0 / 60.0;
    let role = if solo { Role::Solo } else { Role::Server };
    for _ in 0..frames {
        let mut frame = Frame::new(dt, role).with_world_step(dt, SimulationAuthority::Standalone);
        run_frame(&mut HeadlessHost(&host), &mut frame);
        errors += flush(&host);
    }
    if let Some(after) = asterune_env::PROBE_RELOAD.os() {
        errors += reload(&world, &after);
    }
    if errors > 0 {
        eprintln!("astra_probe: {errors} error(s)");
        std::process::exit(1);
    }
}

fn flush(host: &ScriptHost) -> usize {
    let mut errors = 0;
    for log in host.drain_logs() {
        if log.level == ScriptLogLevel::Error {
            errors += 1;
            println!("ERROR {}", log.message);
        }
    }
    errors
}

fn reload(world: &WorldRef, after: &std::ffi::OsStr) -> usize {
    let source = match std::fs::read_to_string(after) {
        Ok(source) => source,
        Err(error) => {
            println!("ERROR reload script: {error}");
            return 1;
        }
    };
    let bytes = match serialize::save_astx(world.borrow().instances()) {
        Ok(bytes) => bytes,
        Err(error) => {
            println!("ERROR save: {error}");
            return 1;
        }
    };
    let arena = match serialize::load_astx(&bytes) {
        Ok(arena) => arena,
        Err(error) => {
            println!("ERROR load: {error}");
            return 1;
        }
    };
    let reloaded = match World::from_instance_arena(RuntimeContext::Server, arena) {
        Ok(world) => WorldRef::new(world),
        Err(error) => {
            println!("ERROR reload world: {error}");
            return 1;
        }
    };
    let host = match ScriptHost::new(reloaded, "Reloaded") {
        Ok(host) => host,
        Err(error) => {
            println!("ERROR reload host: {error}");
            return 1;
        }
    };
    let mut errors = 0;
    if let Err(error) = host.run(&source, "after") {
        println!("ERROR {error}");
        errors += 1;
    }
    errors + flush(&host)
}
