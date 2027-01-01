use super::{assert_no_script_errors, host, run_checked};
use crate::WorldRef;
use crate::instance::{ClassId, InstanceComponent, InstanceId, ScriptComponent};
use crate::schedule::{Frame, Role, run_frame};
use crate::scripting::HeadlessHost;
use crate::scripting::host::setup::{ScriptHost, ScriptLogLevel};
use crate::world::SimulationAuthority;

fn run_frames(host: &ScriptHost, frames: usize) {
    for _ in 0..frames {
        let dt = 1.0 / 60.0;
        let mut frame =
            Frame::new(dt, Role::Solo).with_world_step(dt, SimulationAuthority::Standalone);
        run_frame(&mut HeadlessHost(host), &mut frame);
    }
}

fn define(world: &WorldRef, name: &str, source: &str) -> InstanceId {
    let mut world = world.borrow_mut();
    let storage = world.data_model.get_service(ClassId::Shared).unwrap();
    let id = world.instances_mut().allocate(
        ClassId::ComponentDefinition,
        name,
        InstanceComponent::Script(ScriptComponent {
            source: source.to_owned(),
            disabled: false,
            ..Default::default()
        }),
    );
    world.instances_mut().set_parent(id, Some(storage)).unwrap();
    id
}

fn errors(host: &ScriptHost) -> Vec<String> {
    host.drain_logs()
        .into_iter()
        .filter(|log| log.level != ScriptLogLevel::Output)
        .map(|log| log.message)
        .collect()
}

#[test]
fn entity_spawn_update_and_despawn() {
    let (world, host) = host();
    run_checked(
        &host,
        r#"
        local e = Entities.spawn({
            [Entity.Transform] = { Position = Vector3.new(1, 2, 3) },
            [Entity.Velocity] = { Linear = Vector3.new(0, 0, -4) },
        }, { owner = world })
        assert(typeof(e) == "userdata")
        assert(Entities.alive(e))
        assert(Entities.has(e, Entity.Transform) and not Entities.has(e, Entity.Renderable))
        local t = Entities.get(e, Entity.Transform)
        assert(t.Position == Vector3.new(1, 2, 3), tostring(t.Position))
        assert(t.Scale == 1, "unnamed fields keep their defaults")
        assert(Entities.get(e, Entity.Renderable) == nil)
        assert(Entities.set(e, Entity.Velocity, { Linear = Vector3.new(5, 0, 0) }))
        assert(Entities.get(e, Entity.Velocity).Linear == Vector3.new(5, 0, 0))
        assert(Entities.add(e, Entity.Renderable, { Color = Color.new(1, 0, 0) }))
        assert(Entities.get(e, Entity.Renderable).Color == Color.new(1, 0, 0))
        assert(Entities.remove(e, Entity.Renderable) and not Entities.has(e, Entity.Renderable))
        assert(Entities.get(e, Entity.Transform).Position == Vector3.new(1, 2, 3), "kept")
        assert(Entities.count(world) == 1 and Entities.count() == 1)
        _G.e = e

        local ok, err = pcall(Entities.set, e, Entity.Velocity, { speed = 3 })
        assert(not ok and string.find(tostring(err), "has no field \"speed\"", 1, true), tostring(err))
        ok, err = pcall(Entities.set, e, Entity.Velocity, { Linear = "fast" })
        assert(not ok and string.find(tostring(err), "Linear takes a Vector3", 1, true), tostring(err))
        ok, err = pcall(Entities.spawn, { [Entity.Transform] = {} })
        assert(ok or string.find(tostring(err), "owner", 1, true), tostring(err))
        "#,
        "one",
    );
    run_frames(&host, 6);
    run_checked(
        &host,
        r#"
        local e = _G.e
        -- The built-in motion system moved it at 5 m/s for 6 frames.
        local x = Entities.get(e, Entity.Transform).Position.X
        assert(math.abs(x - (1 + 5 * 6 / 60)) < 1e-3, x)
        assert(Entities.despawn(e))
        assert(not Entities.alive(e) and Entities.get(e, Entity.Transform) == nil)
        assert(not Entities.despawn(e), "a stale handle is dead")
        "#,
        "two",
    );
    assert_eq!(world.borrow().entities().len(), 0);
}

#[test]
fn batch_spawn_bulk_set_and_despawn_where() {
    let (world, host) = host();
    run_checked(
        &host,
        r#"
        local n = Entities.spawn(1000, {
            [Entity.Transform] = function(i) return { Position = Vector3.new(i, 0, 0) } end,
            [Entity.Lifetime] = function(i) return { Remaining = i } end,
            [Entity.Renderable] = { Color = Color.new(0, 1, 0) },
        }, { owner = world })
        assert(n == 1000)
        local q = Entities.query(Entity.Transform, Entity.Lifetime)
        assert(q:count() == 1000)
        assert(Entities.query(Entity.Transform):without(Entity.Renderable):count() == 0)
        assert(q:set(Entity.Lifetime, { Remaining = 50 }) == 1000)
        local ok, err = pcall(function()
            return Entities.query(Entity.Transform):despawnWhere(Entity.Transform, "Position", ">", 0)
        end)
        assert(not ok and string.find(tostring(err), "compares number, boolean and enum fields", 1, true), tostring(err))
        "#,
        "batch",
    );
    run_checked(
        &host,
        r#"
        local q = Entities.query(Entity.Lifetime)
        local i = 0
        q:eachChunk(function(dt, chunk)
            local remaining = chunk[Entity.Lifetime].Remaining
            for r = 1, chunk.count do
                i += 1
                remaining[r] = i
            end
        end)
        assert(i == 1000, i)
        "#,
        "number",
    );
    run_checked(
        &host,
        r#"
        assert(Entities.query(Entity.Lifetime):despawnWhere(Entity.Lifetime, "Remaining", "~=", 50) == 0)
        "#,
        "unwritten",
    );
    run_checked(
        &host,
        r#"
        local q = Entities.query(Entity.Lifetime):writes(Entity.Lifetime)
        q:eachChunk(function(dt, chunk)
            local remaining = chunk[Entity.Lifetime].Remaining
            for r = 1, chunk.count do remaining[r] = (r % 2 == 0) and 1000 or 0 end
        end)
        local gone = Entities.query(Entity.Lifetime):despawnWhere(Entity.Lifetime, "Remaining", "<=", 0)
        assert(gone > 0 and Entities.count() == 1000 - gone, gone)
        "#,
        "written",
    );
    assert!(world.borrow().entities().len() < 1000);
}

#[test]
fn astra_chunk_writes_require_declared_access() {
    let (world, host) = host();
    run_checked(
        &host,
        r#"
        Entities.spawn(5000, {
            [Entity.Transform] = function(i) return { Position = Vector3.new(i % 100, 10, i // 100) } end,
            [Entity.Velocity] = {},
        }, { owner = world })
        _G.calls, _G.rows = 0, 0
        Entities.system("Fall", { owner = world })
            :query(Entity.Transform, Entity.Velocity)
            :writes(Entity.Velocity)
            :eachChunk(function(dt, chunk)
                _G.calls += 1
                _G.rows += chunk.count
                local pos, vel = chunk[Entity.Transform].Position, chunk[Entity.Velocity].Linear
                for i = 1, chunk.count do
                    vel[i] = Vector3.new(0, -pos[i].Y, 0)
                end
            end)
        "#,
        "system",
    );
    run_frames(&host, 3);
    assert_no_script_errors(&host, "frames");
    run_checked(
        &host,
        r#"
        assert(_G.rows == 5000 * 3, _G.rows)
        assert(_G.calls < _G.rows / 100, "per chunk, not per entity: " .. _G.calls)
        local below = Entities.query(Entity.Transform):despawnWhere(Entity.Transform, "Scale", "<", 0)
        assert(below == 0)
        "#,
        "after",
    );
    let world = world.borrow();
    let entities = world.entities();
    let rows = entities.schedule_rows();
    let fall = rows
        .iter()
        .find(|r| r.name == "Fall")
        .expect("listed in the schedule");
    assert_eq!(fall.reads, ["Transform", "Velocity"]);
    assert_eq!(fall.writes, ["Velocity"]);
    assert_eq!(fall.rows, 5000);
}

#[test]
fn system_reports_wrong_values_and_defers_despawns() {
    let (world, host) = host();
    run_checked(
        &host,
        r#"
        Entities.spawn(300, { [Entity.Lifetime] = { Remaining = 100 } }, { owner = world })
        Entities.system("Thin", { owner = world }):query(Entity.Lifetime):eachChunk(function(dt, chunk)
            for i = 1, chunk.count, 3 do chunk:despawn(i) end
            -- A spawn waits until the system ends.
            Entities.spawn({ [Entity.Renderable] = true }, { owner = world })
        end)
        Entities.system("Wrong", { owner = world }):query(Entity.Lifetime):writes(Entity.Lifetime)
            :eachChunk(function(dt, chunk)
                chunk[Entity.Lifetime].Remaining[1] = "soon"
            end)
        "#,
        "systems",
    );
    run_frames(&host, 1);
    let logs = errors(&host);
    assert!(
        logs.iter()
            .any(|l| l.contains("Wrong") && l.contains("Lifetime.Remaining[1] is a string")),
        "{logs:?}"
    );
    assert_eq!(logs.len(), 1, "{logs:?}");
    let world = world.borrow();
    let entities = world.entities();
    let mut tints = entities
        .world()
        .read_query(&[entities.ids().renderable], &[]);
    assert_eq!(tints.count(entities.world()), 1, "one spawn per chunk run");
    assert_eq!(entities.len(), 300 - 100 + 1);
}

#[test]
fn place_defined_entity_components() {
    let (world, host) = host();
    define(
        &world,
        "Boid",
        r#"return Component.define({
            speed = Component.number(6),
            flock = Component.integer(),
            mood = Component.enum({ "Calm", "Scared" }),
        }, { world = "Entities" })"#,
    );
    let label = define(
        &world,
        "Label",
        r#"return Component.define({ text = Component.string() }, { world = "Entities" })"#,
    );
    define(
        &world,
        "Vitality",
        r#"return Component.define({ hp = Component.number(10) })"#,
    );
    run_frames(&host, 1);
    let _ = errors(&host);
    run_checked(
        &host,
        r#"
        local Boid = require(game.Shared.Boid)
        local e = Entities.spawn({ [Entity.Transform] = {}, [Boid] = { flock = 3 } }, { owner = world })
        local b = Entities.get(e, Boid)
        assert(b.speed == 6 and b.flock == 3 and b.mood == "Calm", b.mood)
        Entities.set(e, Boid, { mood = "Scared" })
        assert(Entities.get(e, Boid).mood == "Scared")
        local ok, err = pcall(Entities.set, e, Boid, { mood = "Angry" })
        assert(not ok and string.find(tostring(err), "Calm, Scared", 1, true), tostring(err))
        assert(Entities.query(Boid):count() == 1)

        local Vitality = require(game.Shared.Vitality)
        ok, err = pcall(Entities.spawn, { [Vitality] = {} }, { owner = world })
        assert(not ok and string.find(tostring(err), "is a component of instances", 1, true), tostring(err))
        local zombie = Instance.new("Object")
        zombie.Parent = world
        assert(zombie:AddComponent(Vitality).hp == 10, "instance components still work")
        ok, err = pcall(function() return zombie:AddComponent(Boid) end)
        assert(not ok, "an entity component is not an instance's")
        "#,
        "defined",
    );
    let status = {
        let world = world.borrow();
        world.instances().definition_status(label).cloned()
    };
    assert!(
        format!("{status:?}").contains("plain fixed-size"),
        "{status:?}"
    );
}

#[test]
fn events_reach_scripts_after_phase() {
    let (_world, host) = host();
    run_checked(
        &host,
        r#"
        Entities.spawn(10, { [Entity.Lifetime] = { Remaining = 5 } }, { owner = world })
        local hits = Entities.events("Hits")
        assert(Entities.events("Hits").Name == "Hits")
        _G.heard = 0
        hits.Event:Connect(function(event)
            _G.heard += event.count
            -- Full instance access here.
            local p = Object.block()
            p.Parent = world
        end)
        Entities.system("Report", { owner = world }):query(Entity.Lifetime):eachChunk(function(dt, chunk)
            hits:send({ count = chunk.count })
        end)
        "#,
        "events",
    );
    run_frames(&host, 2);
    run_checked(&host, "assert(_G.heard == 20, _G.heard)", "heard");
}

#[test]
fn bake_model_and_spawn_copies() {
    let (world, host) = host();
    run_checked(
        &host,
        r#"
        local rock = Instance.new("Object")
        local a = Object.block()
        a:GetComponent(Geometry).Size = Vector3.new(2, 1, 2)
        a.Position = Vector3.new(0, 0.5, 0)
        a.Parent = rock
        local b = Object.block()
        b:GetComponent(Geometry).Shape = Enum.Shape.Ball
        b:GetComponent(Geometry).Size = Vector3.new(1, 1, 1)
        b.Position = Vector3.new(0, 1.5, 0)
        b.Parent = rock
        rock.Parent = world
        local recipe = Entities.bake(rock)
        assert(typeof(recipe) == "EntityRecipe")
        assert(recipe.Size == Vector3.new(2, 2, 2), tostring(recipe.Size))
        assert(Entities.bake(rock).Mesh == recipe.Mesh, "the same mesh handle")
        local n = Entities.spawn(50, { recipe, [Entity.Transform] = function(i)
            return { Position = Vector3.new(i * 3, 0, 0) }
        end }, { owner = world })
        assert(Entities.query(Entity.Mesh, Entity.Collider, Entity.Transform):count() == 50)
        local cube = Entities.mesh(Enum.Shape.Block, Vector3.new(1, 1, 1), Color.new(1, 0, 0))
        assert(type(cube) == "number" and cube ~= recipe.Mesh)
        "#,
        "bake",
    );
    let world = world.borrow();
    assert_eq!(world.entities().meshes().len(), 2);
}

#[test]
fn owner_removal_unregisters_system() {
    let (world, host) = host();
    run_checked(
        &host,
        r#"
        local holder = Instance.new("Folder")
        holder.Parent = world
        _G.holder = holder
        Entities.spawn(10, { [Entity.Lifetime] = { Remaining = 99 } }, { owner = holder })
        _G.runs = 0
        Entities.system("Count", { owner = holder }):query(Entity.Lifetime):eachChunk(function()
            _G.runs += 1
        end)
        "#,
        "owner",
    );
    run_frames(&host, 2);
    run_checked(
        &host,
        "assert(_G.runs == 2, _G.runs); assert(Entities.count(_G.holder) == 10); _G.holder:Destroy()",
        "destroy",
    );
    run_frames(&host, 2);
    run_checked(&host, "assert(_G.runs == 2, _G.runs)", "gone");
    assert_eq!(world.borrow().entities().len(), 0);
}

#[test]
fn parallel_system_splits_chunks_between_groups() {
    let (world, host) = host();
    run_checked(
        &host,
        r#"
        Entities.spawn(20000, {
            [Entity.Transform] = function(i) return { Position = Vector3.new(i % 200, 0, i // 200) } end,
            [Entity.Lifetime] = { Remaining = 1000 },
        }, { owner = world })
        for g = 1, 4 do
            local group = Instance.new("ExecutionGroup")
            group.Name = "Flock" .. g
            group.ExecutionMode = Enum.ExecutionMode.Parallel
            group.Parent = world
            local script = Instance.new("Script")
            script.Source = [==[
                Entities.system("Age", { parallel = true })
                    :query(Entity.Lifetime, Entity.Transform)
                    :writes(Entity.Lifetime)
                    :eachChunk(function(dt, chunk)
                        local remaining, pos = chunk[Entity.Lifetime].Remaining, chunk[Entity.Transform].Position
                        for i = 1, chunk.count do
                            remaining[i] = pos[i].X
                            if pos[i].X == 0 then chunk:despawn(i) end
                        end
                    end)
                local ok, err = pcall(Entities.system, "Late", { parallel = true, phase = "Render" })
                assert(not ok, "a parallel system takes no phase")
            ]==]
            script.Parent = group
        end
        local ok, err = pcall(Entities.system, "Loose", { parallel = true })
        assert(not ok and string.find(tostring(err), "ExecutionGroup", 1, true), tostring(err))
        "#,
        "groups",
    );
    run_frames(&host, 2);
    assert_no_script_errors(&host, "frames");
    run_checked(
        &host,
        r#"
        assert(Entities.count() == 20000 - 100, Entities.count())
        assert(Entities.query(Entity.Lifetime):despawnWhere(Entity.Lifetime, "Remaining", ">", 199) == 0)
        assert(Entities.query(Entity.Lifetime):despawnWhere(Entity.Lifetime, "Remaining", "<", 1) == 0)
        "#,
        "after",
    );
    let stats = host.parallel_barrier_stats();
    assert_eq!(stats.groups, 4, "{stats:?}");
    let world = world.borrow();
    let age: Vec<_> = world
        .entities()
        .schedule_rows()
        .into_iter()
        .filter(|r| r.name == "Age")
        .collect();
    assert_eq!(age.len(), 4);
    assert_eq!(age.iter().map(|r| r.rows).sum::<u64>(), 20000 - 100);
}

#[test]
fn docs_examples_run() {
    let doc = include_str!("../../../../../docs/guides/entities.md");
    let mut blocks = Vec::new();
    let mut rest = doc;
    while let Some(start) = rest.find("```luau\n") {
        let body = &rest[start + 8..];
        let end = body.find("```").expect("a closed block");
        blocks.push(&body[..end]);
        rest = &body[end + 3..];
    }
    assert!(blocks.len() >= 10, "{} blocks", blocks.len());
    let mut definitions = Vec::new();
    for block in &blocks {
        if let Some(first) = block.lines().next()
            && let Some(path) = first.strip_prefix("-- game.Shared.Components.")
            && first.ends_with("(a ComponentDefinition)")
        {
            let name = path.split_whitespace().next().unwrap().to_owned();
            definitions.push((name, block.to_string()));
        }
    }
    for (index, block) in blocks.iter().enumerate() {
        if definitions.iter().any(|(_, source)| source == block) {
            continue;
        }
        let (world, host) = host();
        {
            let mut world = world.borrow_mut();
            let shared = world.data_model.get_service(ClassId::Shared).unwrap();
            let folder = world.instances_mut().allocate(
                ClassId::Folder,
                "Components",
                InstanceComponent::None,
            );
            world
                .instances_mut()
                .set_parent(folder, Some(shared))
                .unwrap();
            for (name, source) in &definitions {
                let id = world.instances_mut().allocate(
                    ClassId::ComponentDefinition,
                    name,
                    InstanceComponent::Script(ScriptComponent {
                        source: source.clone(),
                        ..Default::default()
                    }),
                );
                world.instances_mut().set_parent(id, Some(folder)).unwrap();
            }
        }
        run_frames(&host, 1);
        run_checked(
            &host,
            r#"
            local forest = Instance.new("Foliage")
            forest.Name = "Forest"
            forest.Parent = world
            _G.strikePosition = Vector3.new(0, 0, 0)
            "#,
            "setup",
        );
        let source = block.replace("strikePosition", "_G.strikePosition");
        host.run(&source, &format!("docs block {index}"))
            .unwrap_or_else(|error| panic!("docs/entities.md block {index}:\n{block}\n{error}"));
        run_frames(&host, 3);
        let errors = errors(&host);
        assert!(
            errors.is_empty(),
            "docs/entities.md block {index}:\n{block}\n{errors:?}"
        );
    }
}

#[test]
fn projectiles_report_obstacle_hits() {
    let (world, host) = host();
    run_checked(
        &host,
        r#"
        local wall = Object.block()
        wall.Name = "Wall"
        wall:RemoveComponent(RigidBody)
        wall:GetComponent(Geometry).Size = Vector3.new(1, 20, 40)
        wall.Position = Vector3.new(30, 10, 0)
        wall.Parent = world
        -- The gun's own barrel is in the way of the first shot: it passes.
        local gun = Instance.new("Object")
        gun.Parent = world
        local barrel = Object.block()
        barrel:RemoveComponent(RigidBody)
        barrel:GetComponent(Geometry).Size = Vector3.new(4, 4, 40)
        barrel.Position = Vector3.new(2, 5, 0)
        barrel.Parent = gun
        _G.hits = {}
        Entities.events("ProjectileHit").Event:Connect(function(hit)
            table.insert(_G.hits, hit)
        end)
        -- 400 m/s: 6.7 m a frame, through a 1 m wall unless swept.
        Entities.spawn(20, {
            [Entity.Transform] = function(i) return { Position = Vector3.new(0, 5, i - 10) } end,
            [Entity.Velocity] = { Linear = Vector3.new(400, 0, 0) },
            [Entity.Projectile] = { Radius = 0.05, IgnoreOwner = true },
        }, { owner = gun })
        Entities.spawn({
            [Entity.Transform] = { Position = Vector3.new(-5, 5, 0) },
            [Entity.Velocity] = { Linear = Vector3.new(400, 0, 0) },
            [Entity.Projectile] = { Radius = 0.05, IgnoreOwner = false },
        }, { owner = gun })
        "#,
        "shots",
    );
    run_frames(&host, 10);
    run_checked(
        &host,
        r#"
        assert(#_G.hits == 21, #_G.hits)
        local wall, barrel = 0, 0
        for _, hit in _G.hits do
            assert(typeof(hit.Entity) == "userdata" and not Entities.alive(hit.Entity))
            if hit.Instance == world.Wall then
                wall += 1
                assert(math.abs(hit.Position.X - 29.5) < 1e-3, tostring(hit.Position))
                assert((hit.Normal - Vector3.new(-1, 0, 0)).Magnitude < 1e-3, tostring(hit.Normal))
            else
                barrel += 1
                assert(math.abs(hit.Position.X - 0) < 1e-3, tostring(hit.Position))
            end
        end
        assert(wall == 20 and barrel == 1, wall .. " " .. barrel)
        "#,
        "after",
    );
    assert_eq!(world.borrow().entities().len(), 0);
}

#[test]
fn script_override_replaces_engine_system() {
    let (world, host) = host();
    run_checked(
        &host,
        r#"
        local mover = Instance.new("Folder")
        mover.Name = "Mover"
        mover.Parent = world
        Entities.spawn(100, {
            [Entity.Transform] = function(i) return { Position = Vector3.new(i, 0, 0) } end,
            [Entity.Velocity] = { Linear = Vector3.new(0, 0, 6) },
        }, { owner = world })
        assert(not Entities.overridden("motion"))
        Entities.override("motion", { owner = mover })
        assert(Entities.overridden("motion"))
        Entities.system("HalfSpeed", { owner = mover })
            :query(Entity.Transform, Entity.Velocity)
            :writes(Entity.Transform)
            :eachChunk(function(dt, chunk)
                local position, velocity = chunk[Entity.Transform].Position, chunk[Entity.Velocity].Linear
                for i = 1, chunk.count do
                    position[i] += velocity[i] * dt * 0.5
                end
            end)
        "#,
        "override",
    );
    run_frames(&host, 60);
    {
        let world = world.borrow();
        let motion = world
            .entities()
            .schedule_rows()
            .into_iter()
            .find(|r| r.name == "motion")
            .expect("motion is listed");
        assert!(!motion.enabled);
        assert_eq!(motion.ms, 0.0);
    }
    run_checked(
        &host,
        r#"
        -- One second at 6 m/s, halved: 3 m, not 6 (nor 9).
        Entities.query(Entity.Transform):eachChunk(function(dt, chunk)
            local position = chunk[Entity.Transform].Position
            for i = 1, chunk.count do
                assert(math.abs(position[i].Z - 3) < 0.05, tostring(position[i]))
            end
        end)
        assert(Entities.restore("motion", { owner = world.Mover }))
        assert(not Entities.restore("motion", { owner = world.Mover }))
        assert(not Entities.overridden("motion"))
        "#,
        "halved",
    );
}

#[test]
fn override_ends_with_owner() {
    let (_world, host) = host();
    run_checked(
        &host,
        r#"
        local a, b = Instance.new("Folder"), Instance.new("Folder")
        a.Name, b.Name = "A", "B"
        a.Parent, b.Parent = world, world
        Entities.override("gravity", { owner = a })
        Entities.override("gravity", { owner = b })
        Entities.override("gravity", { owner = b })
        Entities.spawn({
            [Entity.Transform] = {},
            [Entity.Velocity] = {},
            [Entity.Gravity] = true,
        }, { owner = world })
        a:Destroy()
        "#,
        "held",
    );
    run_frames(&host, 2);
    run_checked(
        &host,
        r#"
        assert(Entities.overridden("gravity"))
        Entities.query(Entity.Velocity):eachChunk(function(dt, chunk)
            assert(chunk[Entity.Velocity].Linear[1] == vector.zero)
        end)
        world.B:Destroy()
        "#,
        "one left",
    );
    run_frames(&host, 2);
    run_checked(
        &host,
        r#"
        assert(not Entities.overridden("gravity"))
        Entities.query(Entity.Velocity):eachChunk(function(dt, chunk)
            assert(chunk[Entity.Velocity].Linear[1].Y < 0)
        end)
        "#,
        "falling",
    );
}

#[test]
fn overridden_projectiles_are_not_swept() {
    let (_world, host) = host();
    run_checked(
        &host,
        r#"
        local wall = Object.block()
        wall:RemoveComponent(RigidBody)
        wall:GetComponent(Geometry).Size = Vector3.new(1, 20, 20)
        wall.Position = Vector3.new(10, 0, 0)
        wall.Parent = world
        _G.hits = 0
        Entities.events("ProjectileHit").Event:Connect(function() _G.hits += 1 end)
        Entities.override("projectiles", { owner = world })
        Entities.spawn(10, {
            [Entity.Transform] = function(i) return { Position = Vector3.new(0, 0, i - 5) } end,
            [Entity.Velocity] = { Linear = Vector3.new(100, 0, 0) },
            [Entity.Projectile] = {},
        }, { owner = world })
        "#,
        "fire",
    );
    run_frames(&host, 30);
    run_checked(
        &host,
        r#"
        assert(_G.hits == 0, _G.hits)
        assert(Entities.query(Entity.Projectile):count() == 10)
        "#,
        "through",
    );
}

#[test]
fn only_engine_systems_are_overridden() {
    let (_world, host) = host();
    host.run(
        r#"Entities.override("flock", { owner = world })"#,
        "unknown",
    )
    .unwrap();
    let logged = errors(&host).join("\n");
    assert!(
        logged.contains("no engine system \"flock\"") && logged.contains("\"motion\""),
        "{logged}"
    );
    host.run(
        r#"Entities.override("motion", { owner = world, later = true })"#,
        "option",
    )
    .unwrap();
    let logged = errors(&host).join("\n");
    assert!(logged.contains("no option \"later\""), "{logged}");
    host.run(r#"assert(not Entities.overridden("motion"))"#, "untouched")
        .unwrap();
    assert!(errors(&host).is_empty());
}

#[test]
fn event_reads_return_entire_frame() {
    let (_world, host) = host();
    run_checked(
        &host,
        r#"
        local floor = Object.block()
        floor:RemoveComponent(RigidBody)
        floor:GetComponent(Geometry).Size = Vector3.new(100, 2, 100)
        floor.Position = Vector3.new(0, -1, 0)
        floor.Parent = world
        local hits = Entities.events("ProjectileHit")
        local pings = Entities.events("Ping")
        _G.read, _G.pings = 0, 0
        -- Not owned by world: they pass through their owner's descendants.
        local gun = Instance.new("Folder")
        gun.Parent = world
        Entities.spawn(50, {
            [Entity.Transform] = function(i) return { Position = Vector3.new(i - 25, 3, 0) } end,
            [Entity.Velocity] = { Linear = Vector3.new(0, -60, 0) },
            [Entity.Projectile] = true,
        }, { owner = gun })
        Entities.system("Ping", { owner = world }):query(Entity.Transform):eachChunk(function(dt, chunk)
            pings:send({ count = chunk.count })
        end)
        game:GetService("Time").Update:Connect(function()
            for _, hit in hits:read() do
                assert(hit.Instance == floor and math.abs(hit.Position.Y) < 1e-3)
                _G.read += 1
            end
            for _, ping in pings:read() do
                _G.pings += ping.count
            end
        end)
        "#,
        "read",
    );
    run_frames(&host, 6);
    run_checked(
        &host,
        "assert(_G.read == 50, _G.read); assert(_G.pings > 0, _G.pings)",
        "after",
    );
}

#[test]
fn nearby_walker_promotion_notifies_scripts() {
    let (world, host) = host();
    run_checked(
        &host,
        r#"
        local template = Instance.new("Object")
        template.Name = "Walker"
        local root = Object.block()
        root.Name = "RootPart"
        root:GetComponent(Geometry).Size = Vector3.new(0.5, 1.8, 0.5)
        root.Position = Vector3.new(0, 0.9, 0)
        root.Parent = template
        template:AddComponent(Movement)
        template:AddComponent(Animator, { SkeletonRoot = root })
        template.Parent = game:GetService("Shared")
        local floor = Object.block()
        floor:RemoveComponent(RigidBody)
        floor:GetComponent(Geometry).Size = Vector3.new(200, 2, 200)
        floor.Position = Vector3.new(0, -1, 0)
        floor.Parent = world

        local crowd = Instance.new("Folder")
        crowd.Parent = world
        local walker = Entities.template(template, { within = 8, limit = 5 })
        assert(walker == Entities.template(template, { within = 8, limit = 5 }), "the same handle")
        Entities.spawn(100, {
            [Entity.Transform] = function(i) return { Position = Vector3.new(i % 10 * 3 - 15, 0.9, i // 10 * 3 - 15) } end,
            [Entity.Velocity] = { Linear = Vector3.new(1, 0, 0) },
            [Entity.Promotable] = { Template = walker },
        }, { owner = crowd })
        _G.crowd = crowd
        _G.promoted, _G.demoted = {}, {}
        Entities.events("Promoted").Event:Connect(function(swap)
            assert(Entities.promoted(swap.Entity) == swap.Instance)
            assert(swap.Instance:GetComponent(Movement))
            table.insert(_G.promoted, swap)
        end)
        Entities.events("Demoted").Event:Connect(function(swap)
            table.insert(_G.demoted, swap)
        end)
        local ok = pcall(Entities.template, template, { within = 10, beyond = 5 })
        assert(not ok, "beyond is at least within")
        "#,
        "crowd",
    );
    world
        .borrow_mut()
        .add_player_with_body(1, "Player1", asterune_entities::glam::Vec3::ZERO);
    run_frames(&host, 5);
    run_checked(
        &host,
        r#"
        assert(#_G.promoted == 5, #_G.promoted)
        assert(Entities.count(_G.crowd) == 100, "still the crowd's")
        for _, swap in _G.promoted do
            local at = swap.Instance.Transform.Position
            assert(Vector3.new(at.X, 0, at.Z).Magnitude < 8, tostring(at))
        end
        "#,
        "near",
    );
    world
        .borrow_mut()
        .move_player_to(1, asterune_entities::glam::Vec3::new(90.0, 0.0, 90.0));
    run_frames(&host, 3);
    run_checked(
        &host,
        r#"
        assert(#_G.demoted == 5, #_G.demoted)
        for _, swap in _G.demoted do
            assert(Entities.promoted(swap.Entity) == nil)
            assert(Entities.has(swap.Entity, Entity.Velocity), "moving again")
        end
        "#,
        "away",
    );
    assert_no_script_errors(&host, "crowd");
}

#[test]
fn combined_field_limit_returns_error() {
    let (world, host) = host();
    let wide = |prefix: &str, count: usize| {
        let fields: Vec<String> = (0..count)
            .map(|i| format!("{prefix}{i} = Component.number()"))
            .collect();
        format!(
            "return Component.define({{ {} }}, {{ world = \"Entities\" }})",
            fields.join(", ")
        )
    };
    define(&world, "WideA", &wide("a", 30));
    define(&world, "WideB", &wide("b", 30));
    define(&world, "WideC", &wide("c", 30));
    define(&world, "TooWide", &wide("d", 33));
    run_frames(&host, 1);
    let said = errors(&host);
    assert!(
        said.iter()
            .any(|e| e.contains("TooWide") && e.contains("at most 32")),
        "{said:?}"
    );
    run_checked(
        &host,
        r#"
        local A = require(game.Shared.WideA)
        local B = require(game.Shared.WideB)
        local C = require(game.Shared.WideC)
        local ok, err = pcall(Entities.spawn, { [A] = true, [B] = true, [C] = true }, { owner = world })
        assert(not ok and string.find(tostring(err), "an entity holds at most 64", 1, true), tostring(err))
        local e = Entities.spawn({ [A] = true, [B] = true }, { owner = world })
        ok, err = pcall(Entities.add, e, C)
        assert(not ok and string.find(tostring(err), "can't take WideC", 1, true), tostring(err))
        assert(Entities.has(e, A) and Entities.has(e, B) and not Entities.has(e, C))
        "#,
        "wide",
    );
}
