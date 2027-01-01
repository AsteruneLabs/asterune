use std::sync::Arc;

use super::*;
use crate::scene::SceneTemplate;
use crate::scene::live::MemoryScenes;

const ROOM: &str = r#"{
	"class": "Folder",
	"children": [
		{ "class": "Object", "name": "Floor",
		  "components": { "@Geometry": { "Size": [8, 1, 8] } } },
		{ "class": "Object", "name": "Door",
		  "properties": { "LocalTransform": { "position": [3, 0, 0] } },
		  "components": { "@Geometry": { "Size": [2, 1, 2] } } },
		{ "class": "Script", "name": "Mark",
		  "properties": { "Source": "world:SetAttribute('RoomScripts', (world:GetAttribute('RoomScripts') or 0) + 1)" } }
	]
}"#;

const CRATE: &str = r#"{
	"class": "Object",
	"children": [ { "class": "Object", "name": "Lid" } ]
}"#;

fn scenes_host() -> (WorldRef, ScriptHost) {
    let blobs = crate::blobs::MemoryBlobs::default();
    let source = MemoryScenes::new()
        .with(SceneTemplate::from_json("rooms/Kitchen", ROOM, &blobs).unwrap())
        .with(SceneTemplate::from_json("rooms/Hall", ROOM, &blobs).unwrap())
        .with(SceneTemplate::from_json("props/Crate", CRATE, &blobs).unwrap());
    let mut world = World::new();
    world.set_scene_source(Arc::new(source));
    let world = WorldRef::new(world);
    let host = ScriptHost::new(world.clone(), "Scenes").unwrap();
    (world, host)
}

fn step(host: &ScriptHost, frames: usize) {
    for _ in 0..frames {
        host.step(1.0 / 60.0);
    }
}

fn settle(world: &WorldRef, host: &ScriptHost, frames: usize) {
    use crate::scene::live::SceneState;
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(10);
    for iteration in 0.. {
        let busy = world
            .borrow()
            .loaded_scenes()
            .iter()
            .any(|scene| matches!(scene.state, SceneState::Loading | SceneState::Unloading));
        if !busy {
            break;
        }
        assert!(
            std::time::Instant::now() < deadline,
            "scenes did not settle within 10s: {:?}",
            world
                .borrow()
                .loaded_scenes()
                .iter()
                .map(|s| (&s.key, s.state))
                .collect::<Vec<_>>()
        );
        host.step(1.0 / 60.0);
        if iteration >= 4 {
            std::thread::sleep(std::time::Duration::from_millis(1));
        }
    }
    step(host, frames);
}

#[test]
fn additive_scene_loads_runs_and_unloads() {
    let (world, host) = scenes_host();
    run_checked(
        &host,
        r#"
        local Scenes = game:GetService("Scenes")
        local heard = {}
        Scenes.Loading:Connect(function(handle) table.insert(heard, "loading " .. handle.Key) end)
        Scenes.Loaded:Connect(function(handle) table.insert(heard, "loaded " .. handle.Key) end)
        Scenes.Unloading:Connect(function(handle) table.insert(heard, "unloading " .. handle.Key) end)
        _G.heard = heard
        local handle = Scenes:Load("rooms/Kitchen")
        assert(handle.Key == "rooms/Kitchen" and handle.State == "Loading", handle.State)
        assert(handle.Progress == 0 and handle.Root == nil)
        handle.Loaded:Connect(function() _G.own = true end)
        _G.kitchen = handle
        "#,
        "load",
    );
    settle(&world, &host, 2);
    run_checked(
        &host,
        r#"
        local Scenes = game:GetService("Scenes")
        local handle = _G.kitchen
        assert(handle.IsLoaded and handle.Progress == 1, handle.State)
        assert(_G.own, "the handle's own Loaded fired")
        assert(handle.Root and handle.Root.Parent == world and handle.Root:FindFirstChild("Door"))
        assert(Scenes:SceneOf(handle.Root.Floor) == handle, "the floor is the kitchen's")
        assert(#Scenes:GetLoaded() == 1)
        assert(table.concat(_G.heard, ",") == "loading rooms/Kitchen,loaded rooms/Kitchen", table.concat(_G.heard, ","))
        handle.Unloading:Connect(function() handle.Root.Door.Parent = world end)
        assert(Scenes:Unload(handle))
        "#,
        "loaded",
    );
    step(&host, 2);
    run_checked(
        &host,
        r#"
        local Scenes = game:GetService("Scenes")
        assert(_G.kitchen.State == "Unloaded", _G.kitchen.State)
        assert(#Scenes:GetLoaded() == 0)
        assert(world:FindFirstChild("Door"), "what Unloading carried out stays")
        assert(not world:FindFirstChild("Kitchen"), "the rest went")
        assert(_G.heard[3] == "unloading rooms/Kitchen")
        "#,
        "unloaded",
    );
    assert_eq!(
        world_attribute(&world.borrow(), "RoomScripts"),
        Some(crate::reflection::Variant::Int(1))
    );
}

#[test]
fn main_scene_change_unloads_others_and_repositions_players() {
    let (world, host) = scenes_host();
    let body = {
        let mut world = world.borrow_mut();
        world.add_player(7, "Ada");
        let body = world
            .add_body("Ada", glam::Vec3::new(50.0, 3.0, 50.0), false)
            .unwrap();
        world.control(7, Some(body)).unwrap();
        body
    };
    run_checked(
        &host,
        r#"
        local Scenes = game:GetService("Scenes")
        _G.hall = Scenes:Change("rooms/Hall")
        "#,
        "change",
    );
    settle(&world, &host, 3);
    run_checked(
        &host,
        r#"
        local Scenes = game:GetService("Scenes")
        assert(_G.hall.IsMain and Scenes.Main == _G.hall)
        assert(Scenes.Current.Key == "rooms/Hall", Scenes.Current.Key)
        _G.side = Scenes:Load("props/Crate")
        "#,
        "changed",
    );
    settle(&world, &host, 3);
    run_checked(
        &host,
        r#"
        local Scenes = game:GetService("Scenes")
        assert(_G.side.IsLoaded)
        _G.kitchen = Scenes:Change("rooms/Kitchen", { Entry = "Door" })
        "#,
        "again",
    );
    settle(&world, &host, 4);
    run_checked(
        &host,
        r#"
        local Scenes = game:GetService("Scenes")
        assert(_G.kitchen.IsMain)
        assert(_G.hall.State == "Unloaded" and _G.side.State == "Unloaded", _G.side.State)
        assert(#Scenes:GetLoaded() == 1)
        "#,
        "replaced",
    );
    host.step_with_world(1.0 / 60.0);
    let world = world.borrow();
    let position = world
        .controller_motion(body)
        .expect("Ada's body is walked")
        .position;
    assert!(
        (position.x - 3.0).abs() < 0.05 && position.z.abs() < 0.05,
        "Ada arrived at the Door: {position}"
    );
}

#[test]
fn scene_instancing_supports_placement_and_pooling() {
    let (_world, host) = scenes_host();
    run_checked(
        &host,
        r#"
        local Scenes = game:GetService("Scenes")
        local crate_ = Scenes:Find("props/Crate") or error("no Scene")
        assert(crate_.Key == "props/Crate" and crate_.Name == "Crate")
        local one = crate_:Instantiate({ Parent = world, Pose = Transform.new(4, 2, 0) })
        assert(one.Parent == world and one:FindFirstChild("Lid"))
        assert(math.abs(one.Position.X - 4) < 0.001, tostring(one.Position))
        local loose = Scenes:Instantiate("props/Crate")
        assert(loose.Parent == nil, "no Parent: out of the World")

        -- An unlisted scene still has its key.
        assert(Scenes:Pool(crate_, 3) == 3)
        local pooled = crate_:Instantiate({ Parent = world })
        assert(Scenes:Pool(crate_, 0) == 2, "one was taken")
        pooled:Destroy()
        assert(pooled.Parent == nil and Scenes:Pool(crate_, 0) == 3, "Destroy gave it back")
        assert(not pcall(function() Scenes:Load("rooms/Nowhere") end), "an unknown scene is refused")
        "#,
        "instances",
    );
}

#[test]
fn scene_audience_matches_selected_players() {
    let (world, host) = scenes_host();
    world
        .borrow_mut()
        .add_player_with_body(7, "Ada", glam::Vec3::ZERO);
    host.fire_player_added(7);
    run_checked(
        &host,
        r#"
        local Scenes = game:GetService("Scenes")
        local ada = game:GetService("Players"):GetPlayers()[1]
        _G.private = Scenes:Load("rooms/Hall", { For = { ada } })
        "#,
        "private",
    );
    settle(&world, &host, 2);
    let world = world.borrow();
    let root = world
        .loaded_scenes()
        .first()
        .and_then(|scene| scene.root)
        .expect("the hall loaded");
    let floor = world
        .instances()
        .find_first_child(root, "Floor", false)
        .unwrap();
    assert_eq!(
        world
            .replication_audience(floor)
            .map(|players| players.iter().copied().collect::<Vec<_>>()),
        Some(vec![7]),
        "only Ada is sent it"
    );
}

#[test]
fn snapshot_restores_edits() {
    let (world, host) = scenes_host();
    run_checked(
        &host,
        r#"_G.kitchen = game:GetService("Scenes"):Load("rooms/Kitchen")"#,
        "load",
    );
    settle(&world, &host, 2);
    run_checked(
        &host,
        r#"
        local Scenes = game:GetService("Scenes")
        local room = _G.kitchen.Root
        room.Floor.Position = Vector3.new(0, 5, 0)
        room.Floor:SetAttribute("Scuffed", true)
        local loot = Object.block({ Parent = world })
        loot.Name = "Loot"
        _G.save = Scenes:Snapshot()
        assert(#_G.save.scenes == 1 and _G.save.scenes[1].key == "rooms/Kitchen")
        assert(#_G.save.spawned == 1, #_G.save.spawned)
        -- Only the changes are kept: the door is not in the record.
        assert(not string.find(_G.save.scenes[1].record, "Door"), _G.save.scenes[1].record)
        _G.kitchen:Unload()
        loot:Destroy()
        "#,
        "save",
    );
    settle(&world, &host, 1);
    run_checked(
        &host,
        r#"
        local Scenes = game:GetService("Scenes")
        assert(#Scenes:GetLoaded() == 0 and not world:FindFirstChild("Loot"))
        local restored = Scenes:Restore(_G.save)
        assert(#restored == 1 and restored[1].IsLoaded)
        local room = restored[1].Root
        assert(room.Door, "the source's content came back with it")
        assert(math.abs(room.Floor.Position.Y - 5) < 0.001, tostring(room.Floor.Position))
        assert(room.Floor:GetAttribute("Scuffed") == true)
        assert(world:FindFirstChild("Loot"), "what was spawned is back")
        "#,
        "restore",
    );
}

#[test]
fn nested_snapshot_deduplicates_and_rejects_invalid_data() {
    let (world, host) = scenes_host();
    run_checked(
        &host,
        r#"_G.kitchen = game:GetService("Scenes"):Load("rooms/Kitchen")"#,
        "load",
    );
    settle(&world, &host, 2);
    run_checked(
        &host,
        r#"_G.crate = game:GetService("Scenes"):Load("props/Crate", { Parent = _G.kitchen.Root })"#,
        "nested",
    );
    settle(&world, &host, 2);
    run_checked(
        &host,
        r#"
        local Scenes = game:GetService("Scenes")
        _G.save = Scenes:Snapshot()
        local restored = Scenes:Restore(_G.save)
        assert(#restored == 2, #restored)
        local kitchen = world:FindFirstChild("Kitchen")
        assert(kitchen, "the kitchen is back")
        local crates = 0
        for _, child in world:GetDescendants() do
            if child.Name == "Crate" then
                crates += 1
            end
        end
        assert(crates == 1, "one crate, inside the kitchen: " .. crates)
        assert(kitchen:FindFirstChild("Crate"), "the crate is inside the kitchen")
        local inner
        for _, scene in Scenes:GetLoaded() do
            if scene.Key == "props/Crate" then
                inner = scene
            end
        end
        assert(inner and inner.Root.Parent == kitchen, "its handle names the crate in the kitchen")

        local broken = table.clone(_G.save)
        broken.scenes = { table.clone(_G.save.scenes[1]) }
        broken.scenes[1].record = "{ not json"
        assert(not pcall(function() Scenes:Restore(broken) end))
        assert(world:FindFirstChild("Kitchen"), "a snapshot that does not read leaves the level")
        "#,
        "restore",
    );
}

#[test]
fn snapshot_includes_world_only_meshes() {
    let (world, host) = scenes_host();
    run_checked(
        &host,
        r#"
        local part = Object.block()
        part.Name = "Ridge"
        part:RemoveComponent(RigidBody)
        part:GetComponent(Geometry):MakeEditable()
        local mesh = Mesh.new()
        local near, far = {}, {}
        for step = 0, 10 do
            near[step] = mesh:AddVertex(Vector3.new(step, 0, 0))
            far[step] = mesh:AddVertex(Vector3.new(step, 0, 4))
        end
        for step = 0, 9 do
            mesh:AddFace({ near[step], near[step + 1], far[step + 1], far[step] })
        end
        part:GetComponent(Geometry):SetMesh(mesh)
        part.Parent = world
        "#,
        "spawn",
    );
    let text = serde_json::to_string(&world.borrow_mut().snapshot_scenes(None).unwrap()).unwrap();
    let snapshot: crate::world::SceneSnapshot = serde_json::from_str(&text).unwrap();
    assert!(!snapshot.blobs.is_empty(), "the mesh's bytes are in it");

    let (fresh, _) = scenes_host();
    fresh
        .borrow_mut()
        .restore_scenes(&snapshot)
        .expect("it restores in a World that never saw the mesh");
    let fresh = fresh.borrow();
    let ridge = fresh
        .instances()
        .find_first_child(fresh.world_root_id(), "Ridge", false)
        .expect("the Ridge");
    let faces = fresh.seen_id(ridge).and_then(|part| {
        part.geometry
            .as_ref()
            .map(|geometry| geometry.mesh().face_count())
    });
    assert_eq!(faces, Some(10));
}

#[test]
fn package_scene_scripts_inherit_permissions() {
    const TRAP: &str = r#"{
        "class": "Folder",
        "children": [
            { "class": "Script", "name": "Grab",
              "properties": { "Source": "world:SetAttribute('PackageStorage', (pcall(function() return game:GetService('Storage') end)))" } }
        ]
    }"#;
    let blobs = crate::blobs::MemoryBlobs::default();
    let source = MemoryScenes::new()
        .with(SceneTemplate::from_json("@me/grapple:Trap", TRAP, &blobs).unwrap());
    let mut world = World::new();
    world.set_scene_source(Arc::new(source));
    crate::game::mount_packages(
        &mut world,
        &[crate::game::BundlePackage {
            name: "@me/grapple".into(),
            version: "1.0.0".into(),
            permissions: vec!["http".into()],
            settings: serde_json::json!({}),
            astx: crate::serialize::save_astx(World::new().instances()).unwrap(),
            features: Vec::new(),
            native: Vec::new(),
            off: Vec::new(),
        }],
    );
    let world = WorldRef::new(world);
    let host = ScriptHost::new(world.clone(), "Scenes").unwrap();
    run_checked(
        &host,
        r#"_G.trap = game:GetService("Scenes"):Load("@me/grapple:Trap")"#,
        "load",
    );
    settle(&world, &host, 3);
    run_checked(
        &host,
        r#"
        local mine = Instance.new("Script")
        mine.Name = "Mine"
        mine.Source = "world:SetAttribute('GameStorage', (pcall(function() return game:GetService('Storage') end)))"
        mine.Parent = _G.trap.Root
        "#,
        "add",
    );
    step(&host, 3);
    let world = world.borrow();
    let root = world.world_root_id();
    let said = |name: &str| world.instances().attribute(root, name).cloned();
    assert_eq!(
        said("PackageStorage"),
        Some(crate::reflection::Variant::Bool(false)),
        "the package did not declare storage"
    );
    assert_eq!(
        said("GameStorage"),
        Some(crate::reflection::Variant::Bool(true)),
        "the game's own script may"
    );
}

#[test]
fn unloaded_scene_script_stops() {
    const TICKER: &str = r#"{
        "class": "Folder",
        "children": [
            { "class": "Object", "name": "Floor",
              "components": { "@Geometry": { "Size": [8, 1, 8] } } },
            { "class": "Script", "name": "Tick",
              "properties": { "Source": "local floor = script.Parent.Floor\ngame:GetService('Time').Update:Connect(function() local _ = floor.Position; world:SetAttribute('Ticks', (world:GetAttribute('Ticks') or 0) + 1) end)\ntask.spawn(function() while true do task.wait() local _ = floor.Position; world:SetAttribute('Waits', (world:GetAttribute('Waits') or 0) + 1) end end)" } }
        ]
    }"#;
    let blobs = crate::blobs::MemoryBlobs::default();
    let source =
        MemoryScenes::new().with(SceneTemplate::from_json("rooms/Ticker", TICKER, &blobs).unwrap());
    let mut world = World::new();
    world.set_scene_source(Arc::new(source));
    let world = WorldRef::new(world);
    let host = ScriptHost::new(world.clone(), "Scenes").unwrap();
    run_checked(
        &host,
        r#"_G.ticker = game:GetService("Scenes"):Load("rooms/Ticker")"#,
        "load",
    );
    settle(&world, &host, 3);
    let count = |name: &str| match world_attribute(&world.borrow(), name) {
        Some(crate::reflection::Variant::Int(n)) => n,
        Some(crate::reflection::Variant::Float(n)) => n as i64,
        other => panic!("{name}: {other:?}"),
    };
    assert!(count("Ticks") > 0 && count("Waits") > 0, "the script ran");
    run_checked(&host, "_G.ticker:Unload()", "unload");
    settle(&world, &host, 0);
    let (ticks, waits) = (count("Ticks"), count("Waits"));
    step(&host, 5);
    assert_no_script_errors(&host, "after the unload");
    assert_eq!((count("Ticks"), count("Waits")), (ticks, waits));
}

#[test]
fn restarted_script_drops_old_handlers() {
    let (world, host) = super::host();
    run_checked(
        &host,
        r#"
        local s = Instance.new("Script")
        s.Source = "game:GetService('Time').Update:Connect(function() world:SetAttribute('Old', (world:GetAttribute('Old') or 0) + 1) end)"
        s.Parent = world
        _G.s = s
        "#,
        "make",
    );
    step(&host, 2);
    run_checked(
        &host,
        "_G.s.Source = \"world:SetAttribute('New', true)\"",
        "edit",
    );
    step(&host, 2);
    let old = world_attribute(&world.borrow(), "Old");
    step(&host, 3);
    assert_eq!(
        world_attribute(&world.borrow(), "New"),
        Some(crate::reflection::Variant::Bool(true))
    );
    assert_eq!(world_attribute(&world.borrow(), "Old"), old);
}

#[test]
fn destroyed_script_drops_wrapped_handlers() {
    let (world, host) = super::host();
    run_checked(
        &host,
        r#"
        local s = Instance.new("Script")
        s.Source = [[
            game:GetService('Time').Update:Connect(coroutine.wrap(function()
                while true do
                    world:SetAttribute('Ticks', (world:GetAttribute('Ticks') or 0) + 1)
                    coroutine.yield()
                end
            end))
        ]]
        s.Parent = world
        _G.s = s
        "#,
        "make",
    );
    step(&host, 2);
    let running = world_attribute(&world.borrow(), "Ticks");
    assert!(
        running.is_some(),
        "the wrapped handler runs while its Script does"
    );
    run_checked(&host, "_G.s:Destroy()", "destroy");
    step(&host, 1);
    let stopped = world_attribute(&world.borrow(), "Ticks");
    step(&host, 3);
    assert_eq!(world_attribute(&world.borrow(), "Ticks"), stopped);
}
