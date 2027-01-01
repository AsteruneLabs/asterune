use crate::WorldRef;
use crate::instance::{ClassId, InstanceComponent};
use crate::place;
use crate::scripting::ScriptHost;
use crate::scripting::tests::{assert_no_script_errors, floored_host, host, run_checked};

fn step(world: &WorldRef, host: &ScriptHost, frames: usize) {
    for _ in 0..frames {
        world.borrow_mut().step(1.0 / 60.0);
        host.step(1.0 / 60.0);
    }
}

#[test]
fn async_path_request_supports_cancellation() {
    let (_world, host) = floored_host();
    run_checked(
        &host,
        r#"
        local Pathfinding = game:GetService("Navigation")
        local path = Pathfinding:CreatePath({ AgentRadius = 1 })
        local request = path:Compute(Vector3.new(-10, 0, 0), Vector3.new(10, 0, 0))
        assert(request.Status == Enum.PathRequestStatus.Pending, "it does not block the script")
        assert(path.Status == Enum.PathStatus.NoPath, "nothing found yet")
        _G.completed = nil
        request.Completed:Connect(function(status)
            _G.completed = status
            path:GetWaypoints()
        end)
        task.spawn(function() _G.cancelled_wait = request:Wait() end)

        local cancelled = path:Compute(Vector3.new(-10, 0, 0), Vector3.new(30, 0, 0))
        assert(request.Status == Enum.PathRequestStatus.Cancelled, "a new search replaces the last")
        cancelled:Cancel()
        assert(cancelled.Status == Enum.PathRequestStatus.Cancelled)

        _G.waited = nil
        task.spawn(function()
            path:ComputeAsync(Vector3.new(-10, 0, 0), Vector3.new(10, 0, 0))
            _G.waited = path.Status
        end)
        local other = Pathfinding:CreatePath()
        _G.request = other:Compute(Vector3.new(0, 0, -10), Vector3.new(0, 0, 10))
        task.spawn(function() _G.result = _G.request:Wait() end)
        "#,
        "request",
    );
    host.finish_navigation();
    assert_eq!(host.navigation_requests_running(), 0);
    run_checked(
        &host,
        r#"
        assert(_G.waited == Enum.PathStatus.Success, tostring(_G.waited))
        assert(_G.completed == Enum.PathStatus.NoPath, "replacing a request completes its cancellation")
        assert(_G.cancelled_wait == Enum.PathStatus.NoPath, "a replaced request wakes its waiters")
        assert(_G.request.Status == Enum.PathRequestStatus.Done)
        assert(_G.request.Result == Enum.PathStatus.Success)
        assert(_G.result == Enum.PathStatus.Success)
        local Pathfinding = game:GetService("Navigation")
        assert(not pcall(function() Pathfinding:CreatePath({ AgentRadius = -1 }) end))
        assert(not pcall(function() Pathfinding:CreatePath({ Costs = { Mud = -2 } }) end))
        "#,
        "after",
    );
}

#[test]
fn path_reports_actions_to_reach_upper_floor() {
    let (_world, host) = floored_host();
    run_checked(
        &host,
        r#"
        local function block(position, size, name)
            local part = Object.block()
            part:RemoveComponent(RigidBody)
            part.Position = position
            part:GetComponent(Geometry).Size = size
            part.Name = name or "Block"
            part.Parent = world
            return part
        end
        -- A ledge 4 up, a 10-high wall with a truss up it to a roof.
        block(Vector3.new(7.5, 0.5, 0), Vector3.new(5.0, 1.0, 5.0))
        block(Vector3.new(-7.5, 1.25, 0), Vector3.new(5.0, 2.5, 5.0))
        -- The truss preset is Climbable: what climbing paths look for.
        local truss = Object.truss()
        assert(truss:HasComponent(Climbable))
        truss:RemoveComponent(RigidBody)
        truss:GetComponent(Geometry).Size = Vector3.new(0.5, 2.5, 0.5)
        truss.Position = Vector3.new(-4.75, 1.25, 0)
        truss.Parent = world

        local Pathfinding = game:GetService("Navigation")
        _G.jumper = Pathfinding:CreatePath()
        _G.walker = Pathfinding:CreatePath({ AgentCanJump = false })
        _G.climber = Pathfinding:CreatePath({ AgentCanClimb = true })
        task.spawn(function()
            _G.jumper:ComputeAsync(Vector3.new(0, 0, 0), Vector3.new(7.5, 1.0, 0))
            _G.walker:ComputeAsync(Vector3.new(0, 0, 0), Vector3.new(7.5, 1.0, 0))
            _G.climber:ComputeAsync(Vector3.new(0, 0, 0), Vector3.new(-7.5, 2.5, 0))
        end)
        "#,
        "levels",
    );
    host.finish_navigation();
    run_checked(
        &host,
        r#"
        local function has(path, action)
            for _, waypoint in path:GetWaypoints() do
                if waypoint.Action == action then return true end
            end
            return false
        end
        local function dump(path)
            local out = {}
            for _, w in path:GetWaypoints() do table.insert(out, tostring(w.Position) .. " " .. w.Action.Name) end
            return table.concat(out, " | ")
        end
        assert(_G.jumper.Status == Enum.PathStatus.Success, tostring(_G.jumper.Status) .. dump(_G.jumper))
        assert(has(_G.jumper, Enum.PathWaypointAction.Jump), "the ledge is jumped")
        local last = _G.jumper:GetWaypoints()
        assert(last[#last].Position == Vector3.new(7.5, 1.0, 0))
        assert(_G.walker.Status ~= Enum.PathStatus.Success, "a walker cannot get up")
        assert(_G.climber.Status == Enum.PathStatus.Success, tostring(_G.climber.Status))
        assert(has(_G.climber, Enum.PathWaypointAction.Climb), "the truss is climbed")
        "#,
        "levels-checked",
    );
}

#[test]
fn path_cost_modifiers_and_gap_links() {
    let (_world, host) = host();
    run_checked(
        &host,
        r#"
        local function block(position, size)
            local part = Object.block()
            part:RemoveComponent(RigidBody)
            part.Position = position
            part:GetComponent(Geometry).Size = size
            part.Parent = world
            return part
        end
        -- Two islands; the west one has a mud strip across the middle.
        block(Vector3.new(-40, -1, 0), Vector3.new(40, 2, 40))
        block(Vector3.new(40, -1, 0), Vector3.new(40, 2, 40))
        local mud = block(Vector3.new(-40, 0.5, 0), Vector3.new(4, 1, 40))
        mud:GetComponent(Collider).Sensor = true
        local area = mud:AddComponent(NavArea, { Label = "Mud" })
        assert(area.PassThrough == false and area.Label == "Mud")

        -- A one-way zipline from the west island's east edge to the east island.
        local from = Instance.new("Object", block(Vector3.new(-22, 0.5, 0), Vector3.new(1, 1, 1)))
        local to = Instance.new("Object", block(Vector3.new(22, 0.5, 0), Vector3.new(1, 1, 1)))
        from.LocalPosition = Vector3.new(0, -0.5, 0)
        to.LocalPosition = Vector3.new(0, -0.5, 0)
        local link = Instance.new("PathfindingLink")
        link.Attachment0 = from
        link.Attachment1 = to
        link.Label = "Zipline"
        link.IsBidirectional = false
        link.Parent = world
        assert(link.Attachment0 == from and link.IsBidirectional == false)

        local Pathfinding = game:GetService("Navigation")
        _G.across = Pathfinding:CreatePath()
        _G.back = Pathfinding:CreatePath()
        _G.dry = Pathfinding:CreatePath({ Costs = { Mud = math.huge } })
        _G.muddy = Pathfinding:CreatePath()
        task.spawn(function()
            _G.across:ComputeAsync(Vector3.new(-30, 0, 0), Vector3.new(40, 0, 0))
            _G.back:ComputeAsync(Vector3.new(40, 0, 0), Vector3.new(-30, 0, 0))
            _G.muddy:ComputeAsync(Vector3.new(-50, 0, 0), Vector3.new(-30, 0, 0))
            _G.dry:ComputeAsync(Vector3.new(-50, 0, 0), Vector3.new(-30, 0, 0))
        end)
        "#,
        "areas",
    );
    host.finish_navigation();
    run_checked(
        &host,
        r#"
        local function find(path, test)
            for _, waypoint in path:GetWaypoints() do
                if test(waypoint) then return waypoint end
            end
        end
        assert(_G.across.Status == Enum.PathStatus.Success, tostring(_G.across.Status))
        local zip = find(_G.across, function(w) return w.Action == Enum.PathWaypointAction.Custom end)
        assert(zip and zip.Label == "Zipline", "the link's waypoint carries its label")
        assert(_G.back.Status ~= Enum.PathStatus.Success, "the zipline runs one way")
        assert(_G.muddy.Status == Enum.PathStatus.Success)
        assert(find(_G.muddy, function(w) return w.Label == "Mud" end), "the mud is labelled")
        assert(_G.dry.Status ~= Enum.PathStatus.Success, "math.huge keeps the agent out")
        "#,
        "areas-checked",
    );
}

#[test]
fn blocked_path_notifies_and_replans() {
    let (world, host) = floored_host();
    run_checked(
        &host,
        r#"
        local Pathfinding = game:GetService("Navigation")
        _G.path = Pathfinding:CreatePath({ AgentRadius = 1 })
        _G.events = {}
        _G.path.Blocked:Connect(function(index) table.insert(_G.events, "blocked " .. index) end)
        _G.path.Unblocked:Connect(function(index) table.insert(_G.events, "unblocked " .. index) end)
        task.spawn(function()
            _G.path:ComputeAsync(Vector3.new(-20, 0, 0), Vector3.new(20, 0, 0))
        end)
        "#,
        "watch",
    );
    host.finish_navigation();
    step(&world, &host, 15);
    run_checked(
        &host,
        r#"
        assert(_G.path.Status == Enum.PathStatus.Success)
        assert(#_G.path:GetWaypoints() == 2)
        assert(#_G.events == 0, table.concat(_G.events, ","))
        assert(_G.path:CheckOcclusionAsync(1) == -1)
        local wall = Object.block()
        wall.Name = "Wall"
        wall:RemoveComponent(RigidBody)
        wall:GetComponent(Geometry).Size = Vector3.new(2, 10, 20)
        wall.Position = Vector3.new(0, 5, 0)
        wall.Parent = world
        assert(_G.path:CheckOcclusionAsync(1) == 2)
        "#,
        "wall",
    );
    step(&world, &host, 15);
    run_checked(
        &host,
        r#"
        assert(_G.events[1] == "blocked 2", table.concat(_G.events, ","))
        world.Wall:GetComponent(Collider).Sensor = true
        "#,
        "blocked",
    );
    step(&world, &host, 15);
    run_checked(
        &host,
        r#"
        assert(_G.events[2] == "unblocked 2", table.concat(_G.events, ","))
        world.Wall:GetComponent(Collider).Sensor = false
        _G.replanned = nil
        _G.path.AutoReplan = true
        _G.path.Replanned:Connect(function(status, replaced) _G.replanned = { status, replaced } end)
        "#,
        "unblocked",
    );
    step(&world, &host, 15);
    host.finish_navigation();
    assert_no_script_errors(&host, "replan");
    run_checked(
        &host,
        r#"
        assert(_G.replanned, table.concat(_G.events, ","))
        assert(_G.replanned[1] == Enum.PathStatus.Success and _G.replanned[2] == true)
        local points = _G.path:GetWaypoints()
        assert(#points > 2, "the new way goes around")
        local around = false
        for _, point in points do
            if math.abs(point.Position.Z) > 10 then around = true end
        end
        assert(around)
        assert(_G.path:CheckOcclusionAsync(1) == -1)
        local route = Instance.new("Object", world)
        route:AddComponent(Curve)
        route:SetCurvePoints(_G.path:GetCurvePoints())
        local first, last = points[1].Position, points[#points].Position
        for _, point in points do
            local _, on = route:GetNearestOnCurve(point.Position)
            assert((on - point.Position).Magnitude < 0.05, "the curve runs through every waypoint")
        end
        assert(route:GetCurveLength() > (last - first).Magnitude + 1, "and goes around, as the path does")
        "#,
        "replanned",
    );
}

#[test]
fn pathfinding_instances_save_and_load() {
    let (world, host) = host();
    run_checked(
        &host,
        r#"
        local part = Object.block({ Parent = world })
        part.Name = "Lava pit"
        part:AddComponent(NavArea, { Label = "Lava", PassThrough = true })
        local a = Instance.new("Object", part)
        local b = Instance.new("Object", part)
        local link = Instance.new("PathfindingLink", world)
        link.Attachment0 = a
        link.Attachment1 = b
        link.Label = "Door"
        link.IsBidirectional = false
        "#,
        "save",
    );
    let saved = place::save_place(world.borrow().instances()).unwrap();
    let loaded = place::load_place(&saved).unwrap();
    let pathfinding: Vec<_> = loaded
        .iter()
        .filter_map(|node| match &node.component {
            InstanceComponent::Pathfinding(settings) => Some((node.class, settings.clone())),
            _ => None,
        })
        .collect();
    assert_eq!(pathfinding.len(), 1);
    let area = loaded
        .iter()
        .find_map(|node| match &node.component {
            InstanceComponent::Object(object) if node.name == "Lava pit" => object.nav_area(),
            _ => None,
        })
        .unwrap();
    assert_eq!(area.label, "Lava");
    assert!(area.pass_through);
    let link = pathfinding
        .iter()
        .find(|(class, _)| *class == ClassId::PathfindingLink)
        .unwrap();
    assert_eq!(link.1.label, "Door");
    assert!(!link.1.bidirectional);
    assert!(link.1.attachment0.is_some() && link.1.attachment1.is_some());
}

#[test]
fn watched_paths_recheck_modifiers_and_progress() {
    let (world, host) = floored_host();
    run_checked(
        &host,
        r#"
        _G.path = game:GetService("Navigation"):CreatePath({ AgentRadius = 1 })
        _G.blocked, _G.unblocked = 0, 0
        _G.path.Blocked:Connect(function() _G.blocked += 1 end)
        _G.path.Unblocked:Connect(function() _G.unblocked += 1 end)
        task.spawn(function() _G.path:ComputeAsync(Vector3.new(-20, 0, 0), Vector3.new(20, 0, 0)) end)
    "#,
        "watched-path",
    );
    host.finish_navigation();
    run_checked(
        &host,
        r#"
        local wall = Object.block({ Parent = world })
        wall:RemoveComponent(RigidBody)
        wall:GetComponent(Geometry).Size = Vector3.new(2, 10, 20)
        wall.Position = Vector3.new(0, 5, 0)
        _G.modifier = wall:AddComponent(NavArea)
    "#,
        "path-wall",
    );
    step(&world, &host, 15);
    run_checked(
        &host,
        "assert(_G.blocked == 1); _G.modifier.PassThrough = true",
        "pass-through",
    );
    step(&world, &host, 15);
    run_checked(
        &host,
        "assert(_G.unblocked == 1); _G.modifier.PassThrough = false",
        "solid-again",
    );
    step(&world, &host, 15);
    run_checked(
        &host,
        "assert(_G.blocked == 2); _G.path.Progress = 2",
        "past-obstacle",
    );
    step(&world, &host, 15);
    run_checked(&host, "assert(_G.unblocked == 2)", "path-clear");
}
