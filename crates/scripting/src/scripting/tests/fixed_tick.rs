use super::SeenObjects;
use crate::schedule::{Frame, Role, run_frame};
use crate::scripting::HeadlessHost;
use crate::scripting::ScriptHost;
use crate::scripting::tests::{host, run_checked};
use crate::world::SimulationAuthority;

fn run_frames(host: &ScriptHost, dt: f32, frames: usize) {
    for _ in 0..frames {
        let mut frame =
            Frame::new(dt, Role::Solo).with_world_step(dt, SimulationAuthority::Standalone);
        run_frame(&mut HeadlessHost(host), &mut frame);
    }
}

#[cfg(feature = "physics")]
const PUSHER: &str = r#"
    local Time = game:GetService("Time")
    Time.FixedTickRate = 60
    assert(Time.FixedTickRate == 60 and math.abs(Time.FixedDeltaTime - 1 / 60) < 1e-6)
    local cart = Object.block()
    cart.Name = "Cart"
    cart:GetComponent(Geometry).Size = Vector3.new(2, 2, 2)
    cart.Position = Vector3.new(0, 50, 0)
    cart.Parent = world
    _G.ticks, _G.dts = {}, {}
    Time.PhysicsStep:Connect(function(dt, tick)
        -- A constant push every tick: the same at any frame rate.
        cart:GetComponent(RigidBody):ApplyImpulse(Vector3.new(cart:GetComponent(RigidBody).Mass * 10 * dt, 0, 0))
        table.insert(_G.ticks, tick)
        _G.dts[dt] = true
    end)
    _G.cart = cart
"#;

#[cfg(feature = "physics")]
fn cart_after(frame_dt: f32, frames: usize) -> (glam::Vec3, Vec<f64>) {
    let (world, host) = host();
    world.borrow_mut().gravity = 0.0;
    run_checked(&host, PUSHER, "pusher");
    run_frames(&host, frame_dt, frames);
    let position = world
        .borrow()
        .seen()
        .find(|part| part.name == "Cart")
        .unwrap()
        .position;
    let ticks: Vec<f64> = host.lua.load("return _G.ticks").eval::<Vec<f64>>().unwrap();
    (position, ticks)
}

#[cfg(feature = "physics")]
#[test]
fn fixed_tick_rate_is_frame_rate_independent() {
    let (slow, slow_ticks) = cart_after(1.0 / 20.0, 20);
    let (fast, fast_ticks) = cart_after(1.0 / 144.0, 144);
    assert_eq!(slow_ticks.len(), 60, "one second is sixty ticks at 20 fps");
    assert!(
        (fast_ticks.len() as i64 - 60).abs() <= 1,
        "and at 144 fps: {}",
        fast_ticks.len()
    );
    assert!(
        slow_ticks.windows(2).all(|pair| pair[1] == pair[0] + 1.0),
        "ticks are numbered one after another"
    );
    assert!(
        (slow.x - fast.x).abs() < 0.05,
        "the same pushes, the same place: {} vs {}",
        slow.x,
        fast.x
    );
    assert!(slow.x > 4.0, "the cart was pushed: {}", slow.x);
}

#[cfg(feature = "physics")]
#[test]
fn bodies_drawn_evenly_between_long_ticks() {
    const FRAME: f32 = 1.0 / 144.0;
    let (world, host) = host();
    world.borrow_mut().gravity = 0.0;
    run_checked(
        &host,
        r#"
        local Time = game:GetService("Time")
        Time.FixedTickRate = 60
        Time.PhysicsStep:Connect(function() end)
        local cart = Object.block()
        cart.Name = "Cart"
        cart.Position = Vector3.new(0, 50, 0)
        cart.Parent = world
        local body = cart:GetComponent(RigidBody)
        body:ApplyImpulse(Vector3.new(body.Mass * 6, 0, 0))
        "#,
        "coasting",
    );
    run_frames(&host, FRAME, 20);
    let cart = world.borrow().seen().find(|part| part.name == "Cart");
    let cart = cart.unwrap().id;
    let drawn = || world.borrow().render_pose(cart).unwrap().0.x;
    let mut last = drawn();
    for _ in 0..30 {
        run_frames(&host, FRAME, 1);
        let moved = drawn() - last;
        let expected = 6.0 * FRAME;
        assert!(
            (moved - expected).abs() < expected * 0.02,
            "moved {moved} in a frame, not {expected}"
        );
        last += moved;
    }
}

#[test]
fn after_tick_runs_per_tick_with_frame_alpha() {
    let (_world, host) = host();
    run_checked(
        &host,
        r#"
        local Time = game:GetService("Time")
        Time.FixedTickRate = 30
        _G.runs = 0
        _G.alphas = {}
        Time.Update:Connect(function()
            table.insert(_G.alphas, Time:GetFixedAlpha())
        end)
        Time.AfterPhysicsStep:Connect(function() _G.runs += 1 end)
        "#,
        "fixed-system",
    );
    run_frames(&host, 1.0 / 90.0, 90);
    run_checked(
        &host,
        r#"
        assert(_G.runs >= 29 and _G.runs <= 31, "thirty ticks a second: " .. _G.runs)
        local seen = {}
        for _, alpha in _G.alphas do
            assert(alpha >= 0 and alpha <= 1)
            seen[math.floor(alpha * 3 + 0.5)] = true
        end
        assert(seen[1] and seen[2], "frames fall a third and two thirds into a tick")
        assert(game:GetService("Time"):GetFixedTick() >= 29)
        "#,
        "fixed-check",
    );
}
