#[cfg(feature = "physics")]
use super::SeenObjects;
use glam::Vec3;

#[cfg(feature = "physics")]
use crate::WorldRef;
use crate::scripting::tests::{host, run_checked};

#[cfg(feature = "physics")]
fn part_named(world: &WorldRef, name: &str) -> u64 {
    world
        .borrow()
        .seen()
        .find(|part| part.name == name)
        .unwrap_or_else(|| panic!("no part named {name}"))
        .id
}

#[cfg(feature = "physics")]
#[test]
fn impulse_response_scales_with_assembly_mass() {
    let (world, host) = host();
    world.borrow_mut().gravity = 0.0;
    run_checked(
        &host,
        r#"
        local function block(name, x)
            local part = Object.block()
            part.Name = name
            part:GetComponent(Geometry).Size = Vector3.new(0.56, 0.56, 0.56)
            part.Position = Vector3.new(x, 50, 0)
            part.Parent = world
            return part
        end
        _G.pushed = block("Pushed", 0)
        _G.spun = block("Spun", 20)
        _G.twisted = block("Twisted", 40)
        _G.anchored = block("Anchored", 60)
        _G.anchored:RemoveComponent(RigidBody)
        "#,
        "impulse-setup",
    );
    world.borrow_mut().step(1.0 / 240.0);
    run_checked(
        &host,
        r#"
        local mass = _G.pushed:GetComponent(RigidBody).Mass
        _G.pushed:GetComponent(RigidBody):ApplyImpulse(Vector3.new(10 * mass, 0, 0))
        -- Off-centre: the same push also turns the block.
        _G.spun:GetComponent(RigidBody):ApplyImpulseAtPosition(Vector3.new(0, 0, 4 * mass), _G.spun.Position + Vector3.new(1, 0, 0))
        _G.twisted:GetComponent(RigidBody):ApplyAngularImpulse(Vector3.new(0, 0.84, 0))
        assert(_G.anchored:GetComponent(RigidBody) == nil, "an anchored Object has no body to push")
        assert(not pcall(function() _G.pushed:GetComponent(RigidBody):ApplyImpulse(Vector3.new(0 / 0, 0, 0)) end),
            "a NaN impulse is refused")
        "#,
        "impulses",
    );
    world.borrow_mut().step(1.0 / 240.0);
    let world_ref = world.clone();
    let world = world.borrow();
    let pushed = world.seen_id(part_named(&world_ref, "Pushed")).unwrap();
    assert!(
        (pushed.linear_velocity.x - 10.0).abs() < 0.2,
        "J = m Δv: {:?}",
        pushed.linear_velocity
    );
    let spun = world.seen_id(part_named(&world_ref, "Spun")).unwrap();
    assert!(
        spun.linear_velocity.z > 3.5,
        "the push moves the block: {:?}",
        spun.linear_velocity
    );
    assert!(
        spun.angular_velocity.y.abs() > 0.5,
        "and an off-centre push turns it: {:?}",
        spun.angular_velocity
    );
    let twisted = world.seen_id(part_named(&world_ref, "Twisted")).unwrap();
    assert!(
        twisted.angular_velocity.y > 0.1,
        "{:?}",
        twisted.angular_velocity
    );
    assert!(
        twisted.linear_velocity.length() < 1e-3,
        "an angular impulse does not push"
    );
    let anchored = world.seen_id(part_named(&world_ref, "Anchored")).unwrap();
    assert_eq!(
        anchored.linear_velocity,
        Vec3::ZERO,
        "an anchored part ignores it"
    );
    drop(world);
    run_checked(
        &host,
        r#"
        local at = _G.spun.Position + Vector3.new(0, 0, 0)
        local centre = _G.spun:GetComponent(RigidBody):GetVelocityAtPosition(at)
        assert((centre - _G.spun:GetComponent(RigidBody).LinearVelocity).Magnitude < 0.05, "at the centre it is the part's")
        local rim = _G.twisted:GetComponent(RigidBody):GetVelocityAtPosition(_G.twisted.Position + Vector3.new(1, 0, 0))
        assert(rim.Magnitude > 0.1, "a spinning part's rim moves")
        "#,
        "velocity-at",
    );
}

#[cfg(feature = "physics")]
#[test]
fn contacts_report_position_and_normal() {
    let (world, host) = host();
    run_checked(
        &host,
        r#"
        local floor = Object.block()
        floor.Name = "Floor"
        floor:RemoveComponent(RigidBody)
        floor:GetComponent(Geometry).Size = Vector3.new(20, 2, 20)
        floor.Position = Vector3.new(0, 5, 0)
        floor.Parent = world
        local crate_ = Object.block()
        crate_.Name = "Crate"
        crate_:GetComponent(Geometry).Size = Vector3.new(2, 2, 2)
        crate_.Position = Vector3.new(0, 7.5, 0)
        crate_.Parent = world
        _G.contact = nil
        crate_.Touched:Connect(function(hit, contact)
            if hit == floor then _G.contact = contact end
        end)
        _G.floor, _G.crate = floor, crate_
        "#,
        "contact-setup",
    );
    for _ in 0..240 {
        world.borrow_mut().step(1.0 / 240.0);
    }
    host.dispatch_touches();
    run_checked(
        &host,
        r#"
        local contact = _G.contact
        assert(contact ~= nil, "Touched carries the contact")
        assert(contact.Other == _G.floor and contact.Collider == _G.crate)
        assert(contact.Normal.Y < -0.9, "from the crate into the floor: " .. tostring(contact.Normal))
        assert(math.abs(contact.Position.Y - 6) < 0.6, "at the floor's top: " .. tostring(contact.Position))
        local resting = _G.crate:GetContacts()
        assert(#resting == 1 and resting[1].Other == _G.floor, "the crate rests on the floor")
        assert(resting[1].Impulse > 0, "and the floor holds it up")
        local fromFloor = _G.floor:GetContacts()
        assert(#fromFloor == 1 and fromFloor[1].Normal.Y > 0.9, "the floor sees it from below")
        "#,
        "contact-check",
    );
}

#[cfg(feature = "physics")]
#[test]
fn collider_override_preserves_trigger_events() {
    let (world, host) = host();
    run_checked(
        &host,
        r#"
        -- A small post that collides as a wide platform.
        local post = Object.block()
        post.Name = "Post"
        post:RemoveComponent(RigidBody)
        post:GetComponent(Geometry).Size = Vector3.new(0.28, 0.28, 0.28)
        post.Position = Vector3.new(0, 0, 0)
        post:RemoveComponent(Collider)
        post.Parent = world
        local deck = Instance.new("Object")
        deck.Name = "Deck"
        deck.Parent = post
        local shape = deck:AddComponent(Collider, { Shape = Enum.ColliderShape.Box, Size = Vector3.new(5.6, 0.28, 5.6) })
        assert(shape.Enabled and not shape.Sensor and shape.Size == Vector3.new(5.6, 0.28, 5.6))

        local crate_ = Object.block()
        crate_.Name = "Crate"
        crate_:GetComponent(Geometry).Size = Vector3.new(0.56, 0.56, 0.56)
        crate_.Position = Vector3.new(1.96, 1.68, 0)
        crate_.Parent = world

        -- A gate that only notices what passes through it.
        local gate = Object.block()
        gate.Name = "Gate"
        gate:RemoveComponent(RigidBody)
        gate:GetComponent(Renderable).Transparency = 1
        gate:GetComponent(Geometry).Size = Vector3.new(0.28, 0.28, 0.28)
        gate.Position = Vector3.new(11.2, 0, 0)
        gate:RemoveComponent(Collider)
        gate.Parent = world
        local sensor = Instance.new("Object")
        sensor.Name = "Sensor"
        sensor.Parent = gate
        sensor:AddComponent(Collider, { Shape = Enum.ColliderShape.Box, Size = Vector3.new(2.8, 0.56, 2.8), Sensor = true })
        -- The sensor Object hears what passes through its collider.
        _G.passed = 0
        sensor.Touched:Connect(function(hit) if hit.Name == "Ball" then _G.passed += 1 end end)
        local ball = Object.block()
        ball.Name = "Ball"
        ball:GetComponent(Geometry).Shape = Enum.Shape.Ball
        ball:GetComponent(Geometry).Size = Vector3.new(0.56, 0.56, 0.56)
        ball.Position = Vector3.new(11.2, 2.24, 0)
        ball.Parent = world
        "#,
        "colliders",
    );
    for _ in 0..90 {
        world.borrow_mut().step(1.0 / 60.0);
        host.dispatch_touches();
    }
    let crate_ = part_named(&world, "Crate");
    let crate_ = world.borrow().seen_id(crate_).unwrap().clone();
    assert!(
        (crate_.position.y - 0.42).abs() < 0.056,
        "the crate rests on the collider, not the post: {:?}",
        crate_.position
    );
    let ball = part_named(&world, "Ball");
    let ball = world.borrow().seen_id(ball).unwrap().clone();
    assert!(
        ball.position.y < -1.4,
        "a trigger does not stop anything: {:?}",
        ball.position
    );
    run_checked(
        &host,
        "assert(_G.passed >= 1, 'but it notices: ' .. _G.passed)",
        "trigger-touched",
    );
}

#[cfg(feature = "physics")]
#[test]
fn collision_fidelity_box_collides_as_bounding_box() {
    let (world, host) = host();
    run_checked(
        &host,
        r#"
        local ramp = Object.block()
        ramp:GetComponent(Geometry).Shape = Enum.Shape.Wedge
        ramp.Name = "Ramp"
        ramp:RemoveComponent(RigidBody)
        ramp:GetComponent(Geometry).Size = Vector3.new(10, 10, 10)
        ramp.Position = Vector3.new(0, 0, 0)
        ramp:GetComponent(Collider).Fidelity = Enum.CollisionFidelity.Box
        ramp.Parent = world
        assert(ramp:GetComponent(Collider).Fidelity == Enum.CollisionFidelity.Box)
        local block = Object.block()
        block.Name = "Block"
        block:GetComponent(Geometry).Size = Vector3.new(1, 1, 1)
        block.Position = Vector3.new(0, 8, -4) -- over the wedge's low edge
        block.Parent = world
        -- The same wedge colliding as itself, for comparison.
        local plain = ramp:Clone()
        plain:GetComponent(Collider).Fidelity = Enum.CollisionFidelity.Exact
        plain.Position = Vector3.new(40, 0, 0)
        plain.Parent = world
        local control = block:Clone()
        control.Name = "Control"
        control.Position = Vector3.new(40, 8, -4)
        control.Parent = world
        "#,
        "fidelity",
    );
    for _ in 0..90 {
        world.borrow_mut().step(1.0 / 60.0);
    }
    let block = part_named(&world, "Block");
    let block = world.borrow().seen_id(block).unwrap().clone();
    assert!(
        (block.position.y - 5.5).abs() < 0.3,
        "the block sits on the box's top, not down the slope: {:?}",
        block.position
    );
    let control = part_named(&world, "Control");
    let control = world.borrow().seen_id(control).unwrap().clone();
    assert!(
        control.position.y < 4.5,
        "on the wedge itself the block is lower: {:?}",
        control.position
    );
}

#[test]
fn detached_copy_skips_simulation_and_queries() {
    let (world, host) = host();
    run_checked(
        &host,
        r#"
        local model = Instance.new("Object")
        local a = Object.block()
        a.Name = "A"
        a:GetComponent(Geometry).Size = Vector3.new(1.12, 0.28, 1.12)
        a.Position = Vector3.new(0, 5.6, 0)
        a.Parent = model
        local b = a:Clone()
        b.Name = "B"
        b.Position = Vector3.new(0, 5.88, 0)
        b.Parent = model
        local weld = Instance.new("Weld")
        weld.Object0 = a
        weld.Object1 = b
        weld.Parent = a
        model:AddComponent(Animator, { SkeletonRoot = a })
        model.Parent = world
        _G.spare = model:Clone()
        model:PivotTo(Transform.new(28, 5.6, 0))
        "#,
        "copy-setup",
    );
    for _ in 0..60 {
        world.borrow_mut().step(1.0 / 240.0);
    }
    run_checked(
        &host,
        r#"
        local spare = _G.spare
        assert(spare.Parent == nil)
        assert(math.abs(spare.B.Position.Y - 5.88) < 1e-4, "the copy stays put: " .. tostring(spare.B.Position))
        local hit = world:Raycast(Vector3.new(0, 11.2, 0), Vector3.new(0, -16.8, 0))
        assert(hit == nil, "a ray passes through the copy: " .. (hit and hit.Instance:GetFullName() or ""))
        spare.Parent = world
        "#,
        "copy-outside",
    );
    for _ in 0..60 {
        world.borrow_mut().step(1.0 / 240.0);
    }
    run_checked(
        &host,
        r#"
        local spare = _G.spare
        assert(spare.B.Position.Y < 20.5, "once in the world it falls: " .. tostring(spare.B.Position))
        local hit = world:Raycast(Vector3.new(0, 11.2, 0), Vector3.new(0, -16.8, 0))
        assert(hit and hit.Instance.Parent == spare, "and rays hit it")
        "#,
        "copy-inside",
    );
}

#[cfg(feature = "physics")]
#[test]
fn moving_parts_are_drawn_and_read_between_steps() {
    let (world, host) = host();
    host.allow_local_scripts();
    run_checked(
        &host,
        r#"
        local part = Object.block()
        part.Name = "Faller"
        part.Position = Vector3.new(0, 100, 0)
        part.Parent = world
        _G.part = part
        game:GetService("Time").Render:Connect(function()
            _G.drawnY = part.Position.Y
            _G.alpha = game:GetService("Time"):GetFixedAlpha()
        end)
        "#,
        "faller",
    );
    let tick = 1.0 / 240.0;
    for _ in 0..30 {
        world.borrow_mut().step(tick);
    }
    let id = part_named(&world, "Faller");
    let before = world.borrow().world_pose(id).unwrap().position;
    world.borrow_mut().step(tick);
    let after = world.borrow().world_pose(id).unwrap().position;
    assert!(after.y < before.y - 1e-3, "it falls: {before} -> {after}");

    world.borrow_mut().set_fixed_lag(tick * 0.25);
    let (drawn, _) = world.borrow().render_pose(id).expect("it moved");
    let expected = before.lerp(after, 0.25);
    assert!((drawn - expected).length() < 1e-4, "{drawn} vs {expected}");
    assert!((world.borrow().fixed_alpha() - 0.25).abs() < 1e-3);

    host.render_step(1.0 / 60.0);
    run_checked(
        &host,
        &format!(
            r#"
            assert(math.abs(_G.drawnY - {drawn_y}) < 1e-3, "Render reads the drawn pose: " .. _G.drawnY)
            assert(math.abs(_G.alpha - 0.25) < 1e-3, "GetFixedAlpha: " .. _G.alpha)
            assert(math.abs(_G.part.Position.Y - {after_y}) < 1e-3, "elsewhere the physics pose")
            "#,
            drawn_y = drawn.y,
            after_y = after.y
        ),
        "drawn",
    );
}

#[cfg(feature = "physics")]
#[test]
fn headless_frame_with_world_steps_physics() {
    let (world, host) = host();
    run_checked(
        &host,
        r#"
        local part = Object.block()
        part.Name = "Dropped"
        part.Position = Vector3.new(0, 14, 0)
        part.Parent = world
        "#,
        "dropped",
    );
    let id = part_named(&world, "Dropped");
    host.step(1.0 / 60.0);
    assert_eq!(
        world.borrow().world_pose(id).unwrap().position.y,
        14.0,
        "scripts only"
    );
    for _ in 0..30 {
        host.step_with_world(1.0 / 60.0);
    }
    assert!(
        world.borrow().world_pose(id).unwrap().position.y < 13.5,
        "the world steps too"
    );
}

#[test]
fn astra_sets_object_far_look() {
    let (world, host) = host();
    run_checked(
        &host,
        r#"
        local rock = Object.block()
        rock.Name = "Rock"
        rock.Parent = world
        local far = rock:AddComponent(FarLook)
        assert(far.FromLevel == 1, "from the first simplified level unless told")
        far.FromLevel = 2
        far.ColorMap = "asset://Images/Bakes/Rock/Rock_Color.png"
        "#,
        "far",
    );
    let world = world.borrow();
    let rock = world
        .instances()
        .find_first_child(world.world_root_id(), "Rock", false)
        .unwrap();
    let far = world
        .object(rock)
        .unwrap()
        .far_look()
        .expect("a far look")
        .clone();
    assert_eq!(far.from_level, 2);
    assert_eq!(
        far.color_map.as_deref(),
        Some("asset://Images/Bakes/Rock/Rock_Color.png")
    );
    assert_eq!(
        far.maps(),
        [(
            "ColorMap".to_owned(),
            "asset://Images/Bakes/Rock/Rock_Color.png".to_owned()
        )]
    );
}

#[test]
fn client_receives_server_fracture_event() {
    let (world, host) = host();
    run_checked(
        &host,
        r#"
        local wall = Instance.new("Object")
        wall.Name = "Wall"
        wall:AddComponent(Destructible)
        wall.Parent = world
        _G.heard = {}
        wall:GetComponent(Destructible).Broken:Connect(function(pieces, position)
            table.insert(_G.heard, { pieces, position })
        end)
        "#,
        "listen",
    );
    let wall = world
        .borrow()
        .instances()
        .find_first_child(world.borrow().world_root_id(), "Wall", false)
        .unwrap();
    world.borrow_mut().hear_break(crate::world::BreakEvent {
        object: wall,
        pieces: 4,
        position: Vec3::new(1.0, 2.0, 3.0),
    });
    host.step(1.0 / 60.0);
    run_checked(
        &host,
        r#"
        assert(#_G.heard == 1, "heard once: " .. #_G.heard)
        assert(_G.heard[1][1] == 4 and _G.heard[1][2] == Vector3.new(1, 2, 3))
        "#,
        "heard",
    );
}

#[test]
fn astra_damage_triggers_fracture_event() {
    let (_world, host) = host();
    run_checked(
        &host,
        r#"
        local wall = Instance.new("Object")
        wall.Name = "Wall"
        wall.Position = Vector3.new(0, 0.5, 0)
        local settings = wall:AddComponent(Destructible)
        settings.Strength = 50
        settings.Collapse = false
        wall.Parent = world
        for x = -1, 1 do
            local piece = Object.block()
            piece:GetComponent(Geometry).Size = Vector3.new(1, 1, 1)
            piece:RemoveComponent(RigidBody)
            piece.Position = Vector3.new(x, 0.5, 0)
            piece.Parent = wall
        end
        assert(#wall:GetPieces() == 3, "three pieces")
        _G.heard = {}
        wall:GetComponent(Destructible).Broken:Connect(function(pieces, position)
            table.insert(_G.heard, { pieces, position })
        end)
        local broke = wall:ApplyDamage(Vector3.new(-1, 0.5, 0), 60, 0.5)
        assert(broke == 1, "the left piece: " .. broke)
        assert(#wall:GetPieces() == 2, "two left")
        assert(not pcall(function() wall:ApplyDamage(Vector3.new(0 / 0, 0, 0), 10) end), "NaN refused")
        local plain = Object.block()
        assert(not pcall(function() plain:Shatter() end), "no Destructible, refused")
        "#,
        "damage",
    );
    host.step(1.0 / 60.0);
    run_checked(
        &host,
        r#"
        assert(#_G.heard == 1 and _G.heard[1][1] == 1, "Broken heard once, one piece")
        assert(_G.heard[1][2] == Vector3.new(-1, 0.5, 0), tostring(_G.heard[1][2]))
        local wall = world:FindFirstChild("Wall")
        assert(wall:Shatter() == 2, "the rest")
        assert(#wall:GetPieces() == 0)
        "#,
        "shatter",
    );
    host.step(1.0 / 60.0);
    run_checked(
        &host,
        r#"assert(#_G.heard == 2 and _G.heard[2][1] == 2, "Shatter is heard")"#,
        "heard",
    );
}
