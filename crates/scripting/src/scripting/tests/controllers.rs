use super::SeenObjects;
use glam::Vec3;

use crate::WorldRef;
use crate::scripting::ScriptHost;
use crate::scripting::tests::{floored_host, host, run_checked};
use crate::world::RigError;

fn step(world: &WorldRef, host: &ScriptHost, frames: usize) {
    for _ in 0..frames {
        world.borrow_mut().step(1.0 / 60.0);
        host.step(1.0 / 60.0);
    }
}

#[test]
fn stopping_controller_restores_parts_to_physics() {
    let (world, host) = host();
    run_checked(
        &host,
        r#"
        local body = Object.block({ Parent = world })
        body.Name = "Controlled"
        body.Position = Vector3.new(0, 20, 0)
        _G.controller = body:AddComponent(Movement)
    "#,
        "controller-body",
    );
    step(&world, &host, 1);
    let id = world
        .borrow()
        .seen()
        .find(|part| part.name == "Controlled")
        .unwrap()
        .id;
    assert_eq!(
        world
            .borrow()
            .seen_id(id)
            .unwrap()
            .object
            .body
            .as_ref()
            .map(|body| (body.mode, body.target)),
        Some((
            crate::instance::object::BodyMode::Kinematic,
            crate::instance::object::KinematicTarget::Rig
        ))
    );
    run_checked(&host, "_G.controller.Enabled = false", "disable-controller");
    step(&world, &host, 1);
    assert_eq!(
        world
            .borrow()
            .seen_id(id)
            .unwrap()
            .object
            .body
            .as_ref()
            .map(|body| (body.mode, body.target)),
        Some((
            crate::instance::object::BodyMode::Dynamic,
            crate::instance::object::KinematicTarget::World
        ))
    );
    run_checked(
        &host,
        "_G.controller.Object.Position = Vector3.new(0, 40, 0); _G.controller.Enabled = true",
        "enable-controller",
    );
    step(&world, &host, 1);
    assert!(
        world.borrow().world_pose(id).unwrap().position.y > 39.0,
        "a restarted controller starts from its part's current pose"
    );
    run_checked(
        &host,
        "_G.controller.Object:RemoveComponent(Movement)",
        "destroy-controller",
    );
    step(&world, &host, 1);
    assert_eq!(
        world
            .borrow()
            .seen_id(id)
            .unwrap()
            .object
            .body
            .as_ref()
            .map(|body| (body.mode, body.target)),
        Some((
            crate::instance::object::BodyMode::Dynamic,
            crate::instance::object::KinematicTarget::World
        ))
    );
}

#[test]
fn controller_walks_model_with_no_character() {
    let (world, host) = floored_host();
    run_checked(
        &host,
        r#"
        local beetle = Instance.new("Object")
        beetle.Name = "Beetle"
        local body = Object.block()
        body.Name = "Body"
        body:GetComponent(Geometry).Size = Vector3.new(1.12, 0.56, 1.68)
        body.Position = Vector3.new(0, 1.68, 0)
        body.Parent = beetle
        local horn = Object.block()
        horn.Name = "Horn"
        horn:GetComponent(Geometry).Size = Vector3.new(0.28, 0.28, 0.56)
        horn.Position = Vector3.new(0, 2.1, -0.84)
        horn.Parent = beetle
        beetle:AddComponent(Animator, { SkeletonRoot = body })
        local controller = beetle:AddComponent(Movement)
        controller.HitboxSize = Vector3.new(1.12, 0.56, 1.68)
        controller.HipHeight = 0.28
        beetle:GetComponent(WalkMode).WalkSpeed = 2.8
        beetle.Parent = world
        assert(controller.Root == body, "the root is the rig's SkeletonRoot")
        assert(controller.Kind == "Movement" and controller.Object == beetle)
        _G.beetle, _G.controller, _G.body, _G.horn = beetle, controller, body, horn
        _G.states = {}
        controller.ModeChanged:Connect(function(mode, previous)
            table.insert(_G.states, mode)
        end)
        "#,
        "beetle",
    );
    step(&world, &host, 90);
    run_checked(
        &host,
        r#"
        local c = _G.controller
        assert(c.Grounded, "it fell onto the floor and stands")
        -- Body box from 0.28 to 0.84 m up: the body's middle at 0.56.
        assert(math.abs(_G.body.Position.Y - 0.56) < 0.028, "hip height holds the body up: " .. tostring(_G.body.Position))
        local offset = _G.body.Transform:ToObjectSpace(_G.horn.Transform).Position
        assert((offset - Vector3.new(0, 0.42, -0.84)).Magnitude < 0.01, "the horn rides along: " .. tostring(offset))
        c:Move(Vector3.new(0, 0, 1))
        _G.start = _G.body.Position
        "#,
        "beetle-walks",
    );
    step(&world, &host, 60);
    run_checked(
        &host,
        r#"
        local c = _G.controller
        local travelled = (_G.body.Position - _G.start).Z
        assert(travelled > 2.24 and travelled < 3.08, "a second at WalkSpeed 2.8: " .. travelled)
        assert(math.abs(c.Velocity.Z - 2.8) < 0.14, "and it says so: " .. tostring(c.Velocity))
        assert(_G.body.Transform.LookVector.Z > 0.9, "facing the way it walks")
        local offset = _G.body.Transform:ToObjectSpace(_G.horn.Transform).Position
        assert((offset - Vector3.new(0, 0.42, -0.84)).Magnitude < 0.01, "still carried: " .. tostring(offset))
        assert(table.find(_G.states, "Walk") ~= nil, "ModeChanged reported landing: " .. table.concat(_G.states, ","))
        assert(c.Mode == "Walk" and _G.beetle:GetComponent(WalkMode).Grounded)
        c:Move(Vector3.zero)
        c.Jump = true
        "#,
        "beetle-jumps",
    );
    step(&world, &host, 8);
    run_checked(
        &host,
        r#"
        assert(_G.body.Position.Y > 0.84, "a jump lifts it: " .. tostring(_G.body.Position))
        assert(not _G.controller.Grounded)
        _G.controller.Jump = false
        _G.controller:Teleport(Transform.new(14, 2.8, 14))
        "#,
        "beetle-teleport",
    );
    step(&world, &host, 2);
    let world = world.borrow();
    let body = world.seen().find(|part| part.name == "Body").unwrap();
    assert!(
        body.position.distance(Vec3::new(14.0, 2.8, 14.0)) < 0.28,
        "Teleport puts the root where it was told: {}",
        body.position
    );
}

#[test]
fn movement_mode_controls_response_to_input() {
    let (world, host) = floored_host();
    run_checked(
        &host,
        r#"
        local body = Object.block({ Parent = world })
        body.Name = "Walker"
        body.Position = Vector3.new(0, 3, 0)
        local movement = body:AddComponent(Movement)
        _G.body, _G.movement, _G.modes = body, movement, {}
        movement.ModeChanged:Connect(function(mode) table.insert(_G.modes, mode) end)
        -- Intent is one table, whoever drives it.
        movement.Intent = { Move = Vector3.new(0, 0, 3), Jump = false }
        local intent = movement.Intent
        assert(intent.Move == Vector3.new(0, 0, 1) and intent.Jump == false and intent.Relative == false,
            "Move is at most unit length: " .. tostring(intent.Move))
        assert(not pcall(function() movement.Intent = { Mvoe = Vector3.zero } end), "an unknown field is refused")
        movement.Intent = { Move = Vector3.zero }
        body:RemoveComponent(WalkMode)
        "#,
        "walker",
    );
    step(&world, &host, 60);
    run_checked(
        &host,
        r#"
        assert(_G.movement.Grounded, "it landed")
        _G.start = _G.body.Position
        _G.movement.Intent = { Move = Vector3.new(0, 0, 1) }
        "#,
        "no-walk-mode",
    );
    step(&world, &host, 30);
    run_checked(
        &host,
        r#"
        local moved = (_G.body.Position - _G.start) * Vector3.new(1, 0, 1)
        assert(moved.Magnitude < 0.05, "without a WalkMode it does not walk: " .. tostring(moved))
        _G.body:AddComponent(WalkMode)
        "#,
        "walk-mode-back",
    );
    step(&world, &host, 30);
    run_checked(
        &host,
        r#"
        assert((_G.body.Position - _G.start).Z > 2, "a WalkMode walks it: " .. tostring(_G.body.Position))
        assert(_G.movement.Mode == "Walk" and _G.body:GetComponent(WalkMode).Grounded)
        _G.body:RemoveComponent(FallMode)
        _G.movement.Intent = { Move = Vector3.zero, Jump = true }
        _G.ground = _G.body.Position.Y
        "#,
        "no-fall-mode",
    );
    step(&world, &host, 15);
    run_checked(
        &host,
        r#"
        assert(_G.body.Position.Y - _G.ground < 0.05, "without a FallMode it does not jump")
        local fly = _G.body:AddComponent(FlyMode)
        fly.Active = true
        "#,
        "fly-mode",
    );
    step(&world, &host, 30);
    run_checked(
        &host,
        r#"
        assert(_G.body.Position.Y - _G.ground > 3, "flying, Jump rises: " .. tostring(_G.body.Position))
        assert(_G.movement.Mode == "Fly" and _G.body:GetComponent(FlyMode).Flying)
        assert(table.find(_G.modes, "Fly"), "ModeChanged said so: " .. table.concat(_G.modes, ","))
        _G.movement.Intent = { Move = Vector3.zero }
        "#,
        "flying",
    );
    step(&world, &host, 30);
    run_checked(&host, "_G.hover = _G.body.Position.Y", "coasted");
    step(&world, &host, 30);
    run_checked(
        &host,
        r#"
        assert(math.abs(_G.body.Position.Y - _G.hover) < 0.5, "it hovers with no intent: " .. tostring(_G.body.Position.Y - _G.hover))
        _G.body:GetComponent(FlyMode).Active = false
        "#,
        "hovering",
    );
    step(&world, &host, 90);
    run_checked(
        &host,
        r#"
        assert(_G.movement.Grounded and _G.movement.Mode == "Walk", "it falls back down and walks: " .. _G.movement.Mode)
        assert(_G.body:GetComponent(FallMode) == nil and _G.body:GetComponent(FlyMode).Flying == false)
        _G.body:RemoveComponent(Movement)
        assert(_G.body:GetComponent(WalkMode) == nil and _G.body:GetComponent(FlyMode) == nil, "its modes go with it")
        "#,
        "landed",
    );
}

#[test]
fn layered_moves_apply_dash_launch_and_knockback() {
    let (world, host) = floored_host();
    run_checked(
        &host,
        r#"
        local body = Object.block({ Parent = world })
        body.Name = "Mover"
        body.Position = Vector3.new(0, 3, 0)
        local movement = body:AddComponent(Movement)
        _G.body, _G.movement, _G.ended = body, movement, {}
        movement.MoveEnded:Connect(function(id, name, cancelled)
            table.insert(_G.ended, { id = id, name = name, cancelled = cancelled })
        end)
        assert(not pcall(function() movement:AddMove({ Velocity = Vector3.zero, Duration = -1 }) end), "a negative duration")
        assert(not pcall(function() movement:AddMove({ Velocity = Vector3.zero, Mix = "Blend" }) end), "an unknown mix")
        assert(not pcall(function() movement:AddMove({ Velcity = Vector3.zero }) end), "an unknown option")
        "#,
        "mover",
    );
    step(&world, &host, 60);
    run_checked(
        &host,
        r#"
        assert(_G.movement.Grounded, "it landed")
        _G.start = _G.body.Position
        _G.dash = _G.movement:Dash(Vector3.new(20, 0, 0), 0.25)
        "#,
        "dash",
    );
    step(&world, &host, 15);
    run_checked(
        &host,
        r#"
        local moved = _G.body.Position - _G.start
        assert(moved.X > 4 and moved.X < 6, "a quarter second at 20 m/s: " .. tostring(moved))
        assert(math.abs(moved.Y) < 0.1, "level, without gravity: " .. tostring(moved))
        "#,
        "dashed",
    );
    step(&world, &host, 2);
    run_checked(
        &host,
        r#"
        assert(#_G.ended == 1 and _G.ended[1].id == _G.dash and _G.ended[1].name == "Dash" and not _G.ended[1].cancelled,
            "MoveEnded when it ran out")
        "#,
        "dash-ended",
    );
    step(&world, &host, 60);
    run_checked(
        &host,
        r#"
        assert(_G.movement.Grounded, "it stopped")
        _G.ground = _G.body.Position.Y
        _G.movement:Launch(Vector3.new(0, 12, 0))
        "#,
        "launch",
    );
    step(&world, &host, 10);
    run_checked(
        &host,
        r#"
        assert(_G.body.Position.Y - _G.ground > 1, "a launch lifts it: " .. (_G.body.Position.Y - _G.ground))
        assert(not _G.movement.Grounded)
        "#,
        "launched",
    );
    step(&world, &host, 180);
    run_checked(
        &host,
        r#"
        assert(_G.movement.Grounded, "it came down")
        _G.start = _G.body.Position
        _G.movement.Intent = { Move = Vector3.new(-1, 0, 0) }
        _G.movement:Knockback(Vector3.new(0, 4, 8), 0.5)
        "#,
        "knockback",
    );
    step(&world, &host, 20);
    run_checked(
        &host,
        r#"
        local moved = _G.body.Position - _G.start
        assert(moved.Z > 2, "knocked back: " .. tostring(moved))
        assert(math.abs(moved.X) < 0.1, "and not steering meanwhile: " .. tostring(moved))
        "#,
        "knocked",
    );
    step(&world, &host, 60);
    run_checked(
        &host,
        r#"
        assert(_G.body.Position.X - _G.start.X < -1, "it steers again after: " .. tostring(_G.body.Position - _G.start))
        _G.movement.Intent = { Move = Vector3.zero }
        _G.belt = _G.movement:AddMove({ Name = "Belt", Velocity = Vector3.new(0, 0, -3), Mix = "Add" })
        _G.start = _G.body.Position
        "#,
        "belt",
    );
    step(&world, &host, 60);
    run_checked(
        &host,
        r#"
        local moved = _G.body.Position - _G.start
        assert(moved.Z < -2.5 and moved.Z > -3.5, "an added move carries it at its speed: " .. tostring(moved))
        assert(math.abs(_G.movement.Velocity.Z) < 0.5, "without keeping that speed: " .. tostring(_G.movement.Velocity))
        assert(_G.movement:CancelMove(_G.belt) and not _G.movement:CancelMove(_G.belt))
        "#,
        "belted",
    );
    step(&world, &host, 1);
    run_checked(
        &host,
        r#"
        local last = _G.ended[#_G.ended]
        assert(last.name == "Belt" and last.cancelled, "a cancelled move says so")
        "#,
        "belt-cancelled",
    );
}

#[test]
fn movement_follows_platform_and_pushes_obstacles() {
    let (world, host) = floored_host();
    run_checked(
        &host,
        r#"
        local platform = Object.block({ Parent = world })
        platform.Name = "Platform"
        platform:RemoveComponent(RigidBody)
        platform:GetComponent(Geometry).Size = Vector3.new(8, 1, 8)
        platform.Position = Vector3.new(40, 4, 0)
        local body = Object.block({ Parent = world })
        body.Name = "Rider"
        body.Position = Vector3.new(40, 7, 0)
        _G.movement = body:AddComponent(Movement)
        _G.platform, _G.body = platform, body
        "#,
        "rider",
    );
    step(&world, &host, 60);
    run_checked(
        &host,
        r#"
        assert(_G.movement.Grounded and _G.body.Position.Y > 4.5, "it stands on the platform: " .. tostring(_G.body.Position))
        _G.start = _G.body.Position
        "#,
        "standing",
    );
    for _ in 0..60 {
        run_checked(
            &host,
            "_G.platform.Position += Vector3.new(0.05, 0, 0)",
            "platform-moves",
        );
        step(&world, &host, 1);
    }
    run_checked(
        &host,
        r#"
        local moved = _G.body.Position - _G.start
        assert(math.abs(moved.X - 3) < 0.3, "the platform carries it: " .. tostring(moved))
        local crate = Object.block({ Parent = world })
        crate.Name = "Crate"
        crate:GetComponent(Geometry).Size = Vector3.new(1, 1, 1)
        crate.Position = Vector3.new(0, 0.5, 3)
        local walker = Object.block({ Parent = world })
        walker.Name = "Walker"
        walker.Position = Vector3.new(0, 2, 0)
        _G.walker, _G.crate = walker:AddComponent(Movement), crate
        "#,
        "pusher",
    );
    step(&world, &host, 60);
    run_checked(
        &host,
        r#"
        _G.crateStart = _G.crate.Position
        _G.walker.Intent = { Move = Vector3.new(0, 0, 1) }
        "#,
        "push",
    );
    step(&world, &host, 90);
    run_checked(
        &host,
        r#"
        assert(_G.crate.Position.Z - _G.crateStart.Z > 0.5, "walking into a loose crate pushes it: " .. tostring(_G.crate.Position))
        _G.walker.Intent = { Move = Vector3.zero }
        local crate = Object.block({ Parent = world })
        crate.Name = "Heavy"
        crate:GetComponent(Geometry).Size = Vector3.new(1, 1, 1)
        crate.Position = Vector3.new(20, 0.5, 3)
        local walker = Object.block({ Parent = world })
        walker.Name = "Gentle"
        walker.Position = Vector3.new(20, 2, 0)
        local gentle = walker:AddComponent(Movement)
        gentle.PushStrength = 0
        assert(gentle.PushStrength == 0 and gentle.Mass == 0)
        gentle.Mass = 80 assert(gentle.Mass == 80)
        _G.gentle, _G.heavy = gentle, crate
        "#,
        "pushed",
    );
    step(&world, &host, 60);
    run_checked(
        &host,
        r#"
        _G.heavyStart = _G.heavy.Position
        _G.gentle.Intent = { Move = Vector3.new(0, 0, 1) }
        "#,
        "gentle-push",
    );
    step(&world, &host, 90);
    run_checked(
        &host,
        r#"
        assert(_G.heavy.Position.Z - _G.heavyStart.Z < 0.2, "PushStrength 0 does not push: " .. tostring(_G.heavy.Position - _G.heavyStart))
        "#,
        "not-pushed",
    );
}

#[test]
fn client_movement_mode_sees_local_player() {
    let (world, host) = host();
    host.allow_local_scripts();
    {
        let mut world = world.borrow_mut();
        world.add_player(7, "Ann");
        world.set_local_player_id(Some(7));
    }
    crate::scripting::tests::define_shared_component(
        &world,
        "Glide",
        "return Component.define({ FallSpeed = Component.number(2) }, { on = { 'Object' } })",
    );
    crate::scripting::tests::client_script(
        &world,
        r#"
        local function name()
            local player = game:GetService("Players").LocalPlayer
            return if player then player.Name else "nobody"
        end
        MovementModes.Define(require(game.Shared.Glide), {
            Active = function()
                _G.active = name()
                return true
            end,
            Step = function()
                _G.step = name()
            end,
        })
        "#,
    );
    run_checked(
        &host,
        r#"
        local body = Object.block({ Parent = world })
        body.Position = Vector3.new(0, 40, 0)
        body:AddComponent(Movement)
        body:AddComponent(require(game.Shared.Glide))
        "#,
        "glider",
    );
    for _ in 0..5 {
        host.step_with_world(1.0 / 60.0);
    }
    run_checked(
        &host,
        "assert(_G.active == 'Ann' and _G.step == 'Ann', `{_G.active} {_G.step}`)",
        "seen",
    );
}

#[test]
fn astra_custom_mode_overrides_movement() {
    let (world, host) = host();
    crate::scripting::tests::define_shared_component(
        &world,
        "Glide",
        "return Component.define({ FallSpeed = Component.number(2) }, { on = { 'Object' } })",
    );
    run_checked(
        &host,
        r#"
        local Glide = require(game.Shared.Glide)
        assert(not pcall(function() MovementModes.Define(Movement, { Active = print, Step = print }) end), "a built-in is not a mode")
        assert(not pcall(function() MovementModes.Define(Glide, { Active = print }) end), "Step is asked for")
        assert(not pcall(function() MovementModes.Define(Glide, { Active = print, Step = print, Prio = 1 }) end), "an unknown field")
        _G.calls = 0
        MovementModes.Define(Glide, {
            Priority = 5,
            Active = function(state, intent)
                return not state.Grounded and intent.Jump
            end,
            Step = function(state, intent, dt)
                _G.calls += 1
                assert(state.Mode ~= nil and state.Gravity > 9 and state.Object.Name == "Glider")
                local glide = state.Object:GetComponent(Glide)
                state.Velocity = Vector3.new(intent.Move.X * 6, -glide.FallSpeed, intent.Move.Z * 6)
            end,
        })
        local body = Object.block({ Parent = world })
        body.Name = "Glider"
        body.Position = Vector3.new(0, 40, 0)
        local movement = body:AddComponent(Movement)
        body:AddComponent(Glide)
        _G.body, _G.movement, _G.modes = body, movement, {}
        movement.ModeChanged:Connect(function(mode) table.insert(_G.modes, mode) end)
        movement.Intent = { Move = Vector3.new(1, 0, 0), Jump = true }
        "#,
        "glider",
    );
    for _ in 0..10 {
        host.step_with_world(1.0 / 60.0);
    }
    run_checked(&host, "_G.start = _G.body.Position", "gliding");
    for _ in 0..60 {
        host.step_with_world(1.0 / 60.0);
    }
    run_checked(
        &host,
        r#"
        local moved = _G.body.Position - _G.start
        assert(math.abs(moved.Y + 2) < 0.2, "it glides down at its FallSpeed: " .. tostring(moved))
        assert(math.abs(moved.X - 6) < 0.3, "steered as the mode says: " .. tostring(moved))
        assert(_G.movement.Mode == "Glide", "Mode is the mode's name: " .. _G.movement.Mode)
        assert(table.find(_G.modes, "Glide"), "ModeChanged said so: " .. table.concat(_G.modes, ","))
        assert(_G.calls >= 60 and _G.calls <= 75, "one Step a tick: " .. _G.calls)
        _G.movement.Intent = { Move = Vector3.zero, Jump = false }
        _G.start = _G.body.Position
        "#,
        "glided",
    );
    for _ in 0..30 {
        host.step_with_world(1.0 / 60.0);
    }
    run_checked(
        &host,
        r#"
        assert(_G.movement.Mode == "Fall", "released, it falls: " .. _G.movement.Mode)
        assert(_G.start.Y - _G.body.Position.Y > 2, "faster than gliding: " .. tostring(_G.body.Position - _G.start))
        "#,
        "released",
    );
}

#[test]
fn rust_custom_mode_overrides_movement() {
    struct Hover;
    impl crate::world::MovementModeLogic for Hover {
        fn active(&mut self, movement: &crate::world::ModeContext<'_>) -> bool {
            movement.position.y < 30.0
        }
        fn step(&mut self, movement: &crate::world::ModeContext<'_>, _dt: f32) -> Vec3 {
            Vec3::new(
                movement.intent.direction.x * 4.0,
                0.0,
                movement.intent.direction.z * 4.0,
            )
        }
    }
    let (world, host) = host();
    crate::scripting::tests::define_shared_component(
        &world,
        "Hover",
        "return Component.define({ Speed = Component.number(4) }, { on = { 'Object' } })",
    );
    let mut app = crate::native::App::new(crate::schedule::Role::Solo);
    app.define_movement_mode("Hover", 1, Hover);
    world.borrow_mut().install_native(app.finish().unwrap());
    run_checked(
        &host,
        r#"
        local Hover = require(game.Shared.Hover)
        local body = Object.block({ Parent = world })
        body.Name = "Hoverer"
        body.Position = Vector3.new(0, 10, 0)
        local movement = body:AddComponent(Movement)
        body:AddComponent(Hover)
        movement.Intent = { Move = Vector3.new(0, 0, 1) }
        _G.body, _G.movement = body, movement
        "#,
        "hoverer",
    );
    step(&world, &host, 60);
    run_checked(
        &host,
        r#"
        local at = _G.body.Position
        assert(math.abs(at.Y - 10) < 0.1, "it hovers where it was: " .. tostring(at))
        assert(math.abs(at.Z - 4) < 0.3, "moving as the mode says: " .. tostring(at))
        assert(_G.movement.Mode == "Hover", _G.movement.Mode)
        _G.body:RemoveComponent("Hover")
        "#,
        "hovering",
    );
    step(&world, &host, 30);
    run_checked(
        &host,
        r#"assert(_G.movement.Mode == "Fall" and _G.body.Position.Y < 9, "without the component it falls: " .. _G.movement.Mode)"#,
        "fallen",
    );
}

#[test]
fn move_to_accepts_point_or_object() {
    let (world, host) = floored_host();
    run_checked(
        &host,
        r#"
        local body = Object.block({ Parent = world })
        body.Name = "Walker"
        body.Position = Vector3.new(0, 3, 0)
        _G.body, _G.movement = body, body:AddComponent(Movement)
        "#,
        "walker",
    );
    step(&world, &host, 30);
    run_checked(
        &host,
        r#"
        _G.outcome = nil
        assert(not pcall(function() _G.movement:MoveTo("there") end), "a target is a Vector3 or an Object")
        assert(not pcall(function() _G.movement:MoveTo(Vector3.zero, { Tolarence = 1 }) end), "an unknown option")
        _G.goal = _G.movement:MoveTo(Vector3.new(6, 0, 0), { Pathfind = false })
        assert(_G.goal.Active and typeof(_G.goal) == "MovementGoal")
        _G.goal.Reached:Connect(function() _G.outcome = "reached" end)
        _G.goal.Failed:Connect(function(reason) _G.outcome = reason end)
        "#,
        "move-to-point",
    );
    step(&world, &host, 120);
    run_checked(
        &host,
        r#"
        assert(_G.outcome == "reached", "it got there: " .. tostring(_G.outcome))
        assert(math.abs(_G.body.Position.X - 6) < 0.8, tostring(_G.body.Position))
        assert(not _G.goal.Active and _G.movement.Intent.Move == Vector3.zero, "and stopped")
        local flag = Object.block({ Parent = world })
        flag.Name = "Flag"
        flag:RemoveComponent(RigidBody)
        flag.Position = Vector3.new(6, 0.5, 8)
        _G.flag, _G.outcome = flag, nil
        local goal = _G.movement:MoveTo(flag, { Pathfind = false, Tolerance = 1.5 })
        goal.Reached:Connect(function() _G.outcome = "reached" end)
        "#,
        "move-to-object",
    );
    step(&world, &host, 20);
    run_checked(
        &host,
        "_G.flag.Position = Vector3.new(-4, 0.5, 8)",
        "flag-moves",
    );
    step(&world, &host, 180);
    run_checked(
        &host,
        r#"
        assert(_G.outcome == "reached", "it followed the Object: " .. tostring(_G.outcome))
        assert((_G.body.Position * Vector3.new(1, 0, 1) - Vector3.new(-4, 0, 8)).Magnitude < 1.7, tostring(_G.body.Position))
        _G.reasons = {}
        local cancelled = _G.movement:MoveTo(Vector3.new(20, 0, 0), { Pathfind = false })
        cancelled.Failed:Connect(function(reason) table.insert(_G.reasons, reason) end)
        assert(cancelled:Cancel() and not cancelled:Cancel())
        local overridden = _G.movement:MoveTo(Vector3.new(20, 0, 0), { Pathfind = false })
        overridden.Failed:Connect(function(reason) table.insert(_G.reasons, reason) end)
        local replacing = _G.movement:MoveTo(Vector3.new(-20, 0, 0), { Pathfind = false })
        replacing.Failed:Connect(function(reason) table.insert(_G.reasons, reason) end)
        _G.movement.Intent = { Move = Vector3.zero }
        "#,
        "goal-ends",
    );
    step(&world, &host, 1);
    run_checked(
        &host,
        r#"
        assert(table.concat(_G.reasons, ",") == "Cancelled,Replaced,Intent", table.concat(_G.reasons, ","))
        "#,
        "goal-reasons",
    );
}

#[cfg(feature = "navigation")]
#[test]
fn move_to_routes_around_wall() {
    let (world, host) = floored_host();
    run_checked(
        &host,
        r#"
        local wall = Object.block()
        wall.Name = "Wall"
        wall:RemoveComponent(RigidBody)
        wall:GetComponent(Geometry).Size = Vector3.new(1, 6, 12)
        wall.Position = Vector3.new(5, 3, 0)
        wall.Parent = world
        local body = Object.block({ Parent = world })
        body.Name = "Walker"
        body.Position = Vector3.new(0, 2, 0)
        _G.body, _G.movement = body, body:AddComponent(Movement)
        "#,
        "wall",
    );
    step(&world, &host, 30);
    run_checked(
        &host,
        r#"
        _G.outcome, _G.widest = nil, 0
        local goal = _G.movement:MoveTo(Vector3.new(10, 0, 0))
        goal.Reached:Connect(function() _G.outcome = "reached" end)
        goal.Failed:Connect(function(reason) _G.outcome = reason end)
        "#,
        "move-around",
    );
    for _ in 0..480 {
        host.finish_navigation();
        step(&world, &host, 1);
        run_checked(
            &host,
            "_G.widest = math.max(_G.widest, math.abs(_G.body.Position.Z))",
            "track",
        );
    }
    run_checked(
        &host,
        r#"
        assert(_G.outcome == "reached", "it got around: " .. tostring(_G.outcome) .. " at " .. tostring(_G.body.Position))
        assert(_G.widest > 5.5, "by going round the wall's end: " .. _G.widest)
        assert(_G.body.Position.X > 9, tostring(_G.body.Position))
        "#,
        "went-around",
    );
}

#[test]
fn movement_debugger_traces_watched_movement() {
    let (world, host) = floored_host();
    run_checked(
        &host,
        r#"
        local body = Object.block({ Parent = world })
        body.Name = "Watched"
        body.Position = Vector3.new(0, 3, 0)
        _G.movement = body:AddComponent(Movement)
        "#,
        "watched",
    );
    let id = world
        .borrow()
        .seen()
        .find(|part| part.name == "Watched")
        .unwrap()
        .id;
    world.borrow_mut().watch_movement(Some(id));
    step(&world, &host, 60);
    run_checked(
        &host,
        "_G.movement.Intent = { Move = Vector3.new(1, 0, 0), Jump = true }",
        "jump",
    );
    step(&world, &host, 4);
    run_checked(
        &host,
        "_G.movement.Intent = { Move = Vector3.new(1, 0, 0) }",
        "walk",
    );
    step(&world, &host, 90);
    let world = world.borrow();
    let changes: Vec<(String, String, &str)> = world
        .movement_transitions()
        .map(|t| (t.from.clone(), t.to.clone(), t.reason))
        .collect();
    assert!(
        changes.contains(&("Fall".into(), "Walk".into(), "landed")),
        "{changes:?}"
    );
    assert!(
        changes.contains(&("Walk".into(), "Fall".into(), "jumped")),
        "{changes:?}"
    );
    let view = world.movement_debug_json();
    assert_eq!(view["mode"], "Walk");
    assert_eq!(view["intent"]["move"][0], 1.0);
    assert!(view["speed"].as_f64().unwrap() > 1.0, "{view}");
    let lines = world.movement_overlay();
    assert!(
        lines.len() >= 13,
        "its box, ground normal and velocity: {} lines",
        lines.len()
    );
}

#[test]
fn trigger_emits_script_enter_and_exit_events() {
    let (_world, host) = floored_host();
    let step = |frames: usize| {
        for _ in 0..frames {
            host.step_with_world(1.0 / 60.0);
        }
    };
    run_checked(
        &host,
        r#"
        local zone = Object.empty({ Name = "Zone", Parent = world })
        zone:AddComponent(Geometry).Size = Vector3.new(2, 4, 2)
        zone.Position = Vector3.new(6, 1, 0)
        _G.trigger = zone:AddComponent(Trigger)
        assert(_G.trigger.Enabled and not _G.trigger.Below)
        assert(not pcall(function() return zone:GetComponent(Trigger).Duration end))
        _G.heard = {}
        _G.trigger.Entered:Connect(function(object) table.insert(_G.heard, "+" .. object.Name) end)
        _G.trigger.Left:Connect(function(object) table.insert(_G.heard, if object == _G.walker then "-Walker" else "-?") end)
        local body = Object.block({ Name = "Walker", Parent = world })
        body.Position = Vector3.new(0, 3, 0)
        _G.walker = body
        _G.movement = body:AddComponent(Movement)
        "#,
        "zone",
    );
    step(30);
    run_checked(
        &host,
        r#"
        assert(#_G.heard == 0 and #_G.trigger:GetInside() == 0, "not yet")
        _G.trigger.Entered:Once(function() _G.movement.Intent = { Move = Vector3.zero } end)
        _G.movement.Intent = { Move = Vector3.new(1, 0, 0) }
        "#,
        "walk",
    );
    step(120);
    run_checked(
        &host,
        r#"
        assert(table.concat(_G.heard, " ") == "+Walker", table.concat(_G.heard, " "))
        local inside = _G.trigger:GetInside()
        assert(#inside == 1 and inside[1] == _G.walker)
        assert(_G.trigger:IsInside(_G.walker) and not _G.trigger:IsInside(_G.trigger.Object))
        _G.walker:Destroy()
        "#,
        "inside",
    );
    step(2);
    run_checked(
        &host,
        r#"
        assert(table.concat(_G.heard, " ") == "+Walker -Walker", table.concat(_G.heard, " "))
        assert(#_G.trigger:GetInside() == 0)
        "#,
        "destroyed",
    );
}

#[test]
fn movement_controls_default_body_object() {
    let (world, host) = floored_host();
    let body = world
        .borrow_mut()
        .add_body("Dummy", Vec3::new(0.0, 0.5, 0.0), true)
        .unwrap();
    {
        let world = world.borrow();
        let limbs: Vec<String> = world
            .instances()
            .children(body)
            .iter()
            .filter_map(|id| world.node(*id).map(|n| n.name.clone()))
            .collect();
        for limb in [
            "Head",
            "Torso",
            "Left Arm",
            "Right Arm",
            "Left Leg",
            "Right Leg",
            "RootPart",
        ] {
            assert!(limbs.iter().any(|name| name == limb), "{limb} in {limbs:?}");
        }
    }
    run_checked(
        &host,
        r#"
        local body = world:FindFirstChild("Dummy")
        local movement = body:GetComponent(Movement)
        assert(movement and body:GetComponent(WalkMode) and movement.Root == body.RootPart)
        _G.body, _G.movement = body, movement
        "#,
        "dummy",
    );
    step(&world, &host, 30);
    run_checked(
        &host,
        r#"
        assert(_G.movement.Grounded, "it stands")
        _G.start = _G.body.RootPart.Position
        _G.movement.Intent = { Move = Vector3.new(0, 0, 1) }
        "#,
        "walk",
    );
    step(&world, &host, 60);
    run_checked(
        &host,
        r#"
        local moved = _G.body.RootPart.Position - _G.start
        assert(moved.Z > 3, "it walks: " .. tostring(moved))
        assert((_G.body.Head.Position - _G.body.RootPart.Position).Magnitude < 1, "its limbs come along")
        "#,
        "walked",
    );
}

#[test]
fn rig_rejects_duplicate_joint_names_per_part() {
    let (world, host) = host();
    run_checked(
        &host,
        r#"
        local model = Instance.new("Object")
        local a = Object.block() a.Name = "A" a.Parent = model
        local b = Object.block() b.Name = "B" b.Parent = model
        for _ = 1, 2 do
            local joint = Instance.new("Motor6D")
            joint.Name = "Twin"
            joint.Object0 = a
            joint.Object1 = b
            joint.Parent = a
        end
        model.Name = "Twins"
        model.Parent = world
        local ok, err = pcall(function() return model:GetRigJoints() end)
        assert(not ok and string.find(tostring(err), "B/Twin", 1, true), tostring(err))
        "#,
        "twins",
    );
    let world = world.borrow();
    let model = world
        .instances()
        .iter()
        .find(|node| node.name == "Twins")
        .unwrap()
        .id;
    assert_eq!(
        world.rig_definition(model),
        Err(RigError::DuplicateJoint("B/Twin".into()))
    );
}

#[test]
fn tilted_controller_starts_at_root_position() {
    let (world, host) = host();
    run_checked(
        &host,
        r#"
        game:GetService("Settings").Physics.Gravity = 0
        local body = Object.block({ Parent = world })
        body.Name = "Sideways"
        body.Position = Vector3.new(100, 100, 100)
        local controller = body:AddComponent(Movement)
        controller.UpDirection = Vector3.new(1, 0, 0)
    "#,
        "sideways-root",
    );
    step(&world, &host, 1);
    let world = world.borrow();
    let body = world.seen().find(|part| part.name == "Sideways").unwrap();
    assert!(
        body.position.distance(Vec3::splat(100.0)) < 0.01,
        "{:?}",
        body.position
    );
}

#[test]
fn root_set_after_spawn_keeps_hip_height() {
    let (world, host) = floored_host();
    run_checked(
        &host,
        r#"
        local model = Instance.new("Object")
        model.Name = "Robot"
        local root = Object.block()
        root.Name = "RootPart"
        root:GetComponent(Geometry).Size = Vector3.new(0.5, 0.5, 0.5)
        root:RemoveComponent(RigidBody)
        root:AddComponent(RigidBody, { Mode = Enum.BodyMode.Kinematic, Target = Enum.KinematicTarget.Rig })
        root:GetComponent(Collider).Sensor = true
        root.Parent = model
        root.LocalTransform = Transform.new(0, 1, 0)
        local movement = model:AddComponent(Movement)
        movement.HitboxSize = Vector3.new(1, 1.8, 1)
        movement.HipHeight = 0.1
        model.Parent = world
        model:PivotTo(Transform.new(0, 0, 0))
        movement.Root = root
        _G.movement, _G.root = movement, root
        "#,
        "robot",
    );
    step(&world, &host, 60);
    run_checked(
        &host,
        r#"
        local y = _G.root.Position.Y
        assert(_G.movement.Grounded, "it stands: " .. y .. " " .. _G.movement.Mode)
        assert(math.abs(y - 1.0) < 0.05, "hip height holds it up: " .. y)
        "#,
        "stands",
    );
}

#[test]
fn moving_character_moves_body() {
    for edit in [
        "o.Position = Vector3.new(40, 3, 0)",
        "o.Transform = Transform.new(40, 3, 0)",
        "o.LocalPosition = Vector3.new(40, 3, 0)",
        "o:MoveTo(Vector3.new(40, 3, 0))",
        "o:PivotTo(Transform.new(40, 3, 0))",
        "game:GetService('Tweens'):Create(o, TweenInfo.new(0.05), { Position = Vector3.new(40, 3, 0) }):Play()",
    ] {
        let (world, host) = floored_host();
        let player = world
            .borrow_mut()
            .add_player_with_body(1, "alice", Vec3::ZERO);
        let player = player.unwrap();
        let body = world.borrow().controller_root(player).unwrap();
        assert_ne!(body, player);
        let frames = |count| {
            for _ in 0..count {
                world.borrow_mut().step_tweens(1.0 / 60.0);
                world.borrow_mut().step(1.0 / 60.0);
            }
        };
        frames(10);
        let source = format!("local o = world:FindFirstChild('alice', true)\n{edit}");
        run_checked(&host, &source, "move-character");
        frames(60);
        for id in [player, body] {
            let at = world.borrow().world_pose(id).unwrap().position;
            assert!((at.x - 40.0).abs() < 0.01 && at.y < 1.0, "{edit}: {at}");
        }
    }
}
