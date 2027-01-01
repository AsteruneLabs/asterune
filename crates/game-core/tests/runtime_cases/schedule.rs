use crate::schedule::*;
use crate::scripting::{HeadlessHost, ScriptHost, ScriptLogLevel};
use crate::{World, WorldRef};

use crate::SimulationAuthority;

const WATCHER: &str = r#"
    local Time = game:GetService("Time")
    local ball = Object.block()
    ball.Name = "Ball"
    if not ball:HasComponent(RigidBody) then ball:AddComponent(RigidBody) end
    ball:GetComponent(Geometry).Size = Vector3.new(2, 2, 2)
    ball.Position = Vector3.new(4000, 400, 0)
    ball.Parent = world
    _G.frames = {}
    _G.phases = {}
    local current
    Time.BeforeAnimation:Connect(function()
        table.insert(_G.phases, "BeforeAnimation")
    end)
    Time.BeforeSimulation:Connect(function()
        table.insert(_G.phases, "BeforeSimulation")
        current = { pre = ball.Position.Y }
    end)
    Time.Update:Connect(function()
        table.insert(_G.phases, "Update")
        if current then
            current.post = ball.Position.Y
            table.insert(_G.frames, current)
        end
    end)
    pcall(function()
        Time.Render:Connect(function()
            table.insert(_G.phases, "Render")
        end)
    end)
"#;

const WATCHER_CHECK: &str = r#"
    local frames = _G.frames
    assert(#frames >= 6, "only " .. #frames .. " frames were watched")
    for index = 3, #frames do
        local frame = frames[index]
        assert(frame.post < frame.pre,
            "frame " .. index .. ": Update saw " .. frame.post
            .. " and BeforeSimulation " .. frame.pre .. " — physics did not run between them")
        local before = frames[index - 1]
        assert(frame.pre == before.post,
            "frame " .. index .. ": the ball moved between Update and the next BeforeSimulation")
    end
"#;

fn watcher(role: Role) -> (WorldRef, ScriptHost) {
    let world = WorldRef::new(World::new());
    let scripts = ScriptHost::new(world.clone(), "frame schedule").unwrap();
    if role != Role::Server {
        scripts.allow_local_scripts();
    }
    scripts.run(WATCHER, "watcher").unwrap();
    assert_clean(&scripts);
    (world, scripts)
}

fn assert_clean(scripts: &ScriptHost) {
    let errors: Vec<String> = scripts
        .drain_logs()
        .into_iter()
        .filter(|log| log.level == ScriptLogLevel::Error)
        .map(|log| log.message)
        .collect();
    assert!(errors.is_empty(), "{errors:#?}");
}

fn assert_phases(scripts: &ScriptHost, expected: &str) {
    scripts
        .run(
            &format!(
                r#"
                local order = table.concat(_G.phases, ",")
                _G.phases = {{}}
                assert(order == "{expected}", "the phases fired as " .. order)
                "#
            ),
            "phases",
        )
        .unwrap();
    assert_clean(scripts);
}

#[cfg(feature = "physics")]
#[test]
fn solo_frame_moves_physics_between_script_phases() {
    let (_world, scripts) = watcher(Role::Solo);
    for frame_index in 0..10 {
        let mut frame = Frame::new(1.0 / 60.0, Role::Solo)
            .with_world_step(1.0 / 60.0, SimulationAuthority::Standalone);
        run_frame(&mut HeadlessHost(&scripts), &mut frame);
        if frame_index == 0 {
            assert_phases(&scripts, "BeforeAnimation,BeforeSimulation,Update,Render");
        }
    }
    scripts.run(WATCHER_CHECK, "check").unwrap();
    assert_clean(&scripts);
}

#[cfg(feature = "physics")]
#[test]
fn server_frame_runs_physics_and_skips_render() {
    let (_world, scripts) = watcher(Role::Server);
    for frame_index in 0..10 {
        let mut frame = Frame::new(1.0 / 60.0, Role::Server)
            .with_world_step(1.0 / 60.0, SimulationAuthority::Server);
        run_frame(&mut HeadlessHost(&scripts), &mut frame);
        if frame_index == 0 {
            assert_phases(&scripts, "BeforeAnimation,BeforeSimulation,Update");
        }
    }
    scripts.run(WATCHER_CHECK, "check").unwrap();
    assert_clean(&scripts);
}

struct ClientWithWorldStep<'a>(&'a ScriptHost);

impl FrameHost for ClientWithWorldStep<'_> {
    fn scripts(&self) -> Option<&dyn ScriptRuntime> {
        Some(self.0)
    }

    fn world(&self) -> &WorldRef {
        self.0.world_ref()
    }

    fn run(&mut self, system: HostSystem, frame: &mut Frame) {
        if system == HostSystem::WorldSubsteps {
            frame.step_world(frame.dt(), SimulationAuthority::Client(1));
        }
    }
}

#[test]
fn client_frame_uses_host_step_and_fires_render() {
    let (world, scripts) = watcher(Role::Client);
    let dt = world.borrow().fixed_delta_time();
    let tick = world.borrow().fixed_tick();
    let mut frame = Frame::new(dt, Role::Client);
    run_frame(&mut ClientWithWorldStep(&scripts), &mut frame);
    assert_eq!(world.borrow().fixed_tick(), tick + 1);
    assert_phases(&scripts, "BeforeAnimation,BeforeSimulation,Update,Render");
}

#[test]
fn frames_without_simulation_still_run_script_phases() {
    let (world, scripts) = watcher(Role::Solo);
    let dt = world.borrow().fixed_delta_time();
    let tick = world.borrow().fixed_tick();
    for mut frame in [
        Frame::new(dt, Role::Solo),
        Frame::scripts_only(dt, Role::Solo).with_world_step(dt, SimulationAuthority::Standalone),
    ] {
        run_frame(&mut HeadlessHost(&scripts), &mut frame);
        assert_eq!(world.borrow().fixed_tick(), tick);
        assert_phases(&scripts, "BeforeAnimation,BeforeSimulation,Update,Render");
    }
}

#[test]
fn halted_server_frame_skips_script_phases_and_simulation() {
    struct Halting<'a>(&'a ScriptHost);
    impl FrameHost for Halting<'_> {
        fn scripts(&self) -> Option<&dyn crate::schedule::ScriptRuntime> {
            Some(self.0)
        }
        fn world(&self) -> &WorldRef {
            self.0.world_ref()
        }
        fn run(&mut self, system: HostSystem, frame: &mut Frame) {
            if system == HostSystem::ServerCommands {
                frame.halt();
            }
        }
    }
    let (world, scripts) = watcher(Role::Server);
    let dt = world.borrow().fixed_delta_time();
    let tick = world.borrow().fixed_tick();
    let mut frame = Frame::new(dt, Role::Server).with_world_step(dt, SimulationAuthority::Server);
    run_frame(&mut Halting(&scripts), &mut frame);
    assert_phases(&scripts, "");
    assert_eq!(world.borrow().fixed_tick(), tick);
}

#[test]
fn unrun_systems_zero_time() {
    let (_world, scripts) = watcher(Role::Server);
    let mut frame = Frame::new(1.0 / 60.0, Role::Server)
        .with_world_step(1.0 / 60.0, SimulationAuthority::Server);
    run_frame(&mut HeadlessHost(&scripts), &mut frame);
    assert_eq!(frame.timings().stage(Stage::Render), 0.0);
    assert_eq!(
        frame
            .timings()
            .get(EngineSystem::Host(HostSystem::WorldSubsteps)),
        0.0
    );
    assert_eq!(scripts.frame_timings(), *frame.timings());
}
