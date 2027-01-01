use std::collections::BTreeMap;

use crate::WorldRef;
use crate::instance::{ClassId, InstanceArena, InstanceId};
use crate::scripting::ScriptLogLevel;
use crate::scripting::host::setup::ScriptHost;
use crate::world::World;
use crate::world::instance_replica::InstancePublisher;
use crate::world::replica::{ReplicaMirror, ReplicaPublisher};
use crate::{game, place, serialize};

const API: &str = include_str!("../../../../game-core/astra-api.json");
const RECORDED: &str = include_str!("behaviour.txt");
const RECORDED_REPLICATION: &str = include_str!("replication.txt");

fn probed(value_type: &str) -> bool {
    matches!(
        value_type,
        "number"
            | "boolean"
            | "string"
            | "Content"
            | "Color"
            | "Vector3"
            | "Vector2"
            | "UDim2"
            | "UDim"
            | "Transform"
    ) || value_type.starts_with("Enum.")
}

fn targets() -> Vec<(String, Vec<(String, String)>)> {
    let api: serde_json::Value = serde_json::from_str(API).expect("astra-api.json");
    let mut targets = Vec::new();
    let components = api["dataTypes"]
        .as_array()
        .expect("dataTypes")
        .iter()
        .filter(|data| {
            crate::instance::object::ComponentKind::ALL
                .iter()
                .any(|kind| data["name"] == kind.name())
        });
    for class in api["classes"]
        .as_array()
        .expect("classes")
        .iter()
        .chain(components)
    {
        let component = class.get("constructors").is_some();
        if !component && (class["creatable"] != true || class["service"] == true) {
            continue;
        }
        let properties: Vec<(String, String)> = class["members"]
            .as_array()
            .into_iter()
            .flatten()
            .filter(|member| {
                member["kind"] == "property"
                    && member["readOnly"] == false
                    && member["serialized"] == true
                    && member["deprecated"] == false
                    && member["security"] == "None"
                    && member["scriptable"] == true
                    && member["name"] != "Name"
                    && member["name"] != "Archivable"
                    && probed(member["valueType"].as_str().unwrap_or(""))
            })
            .map(|member| {
                (
                    member["name"].as_str().unwrap_or_default().to_owned(),
                    member["valueType"].as_str().unwrap_or_default().to_owned(),
                )
            })
            .collect();
        if !properties.is_empty() {
            targets.push((
                class["name"].as_str().unwrap_or_default().to_owned(),
                properties,
            ));
        }
    }
    targets
}

fn astra_targets(targets: &[(String, Vec<(String, String)>)]) -> String {
    let mut out = String::from("{\n");
    for (class, properties) in targets {
        let kind = crate::instance::object::ComponentKind::ALL
            .into_iter()
            .find(|kind| kind.name() == class);
        let component = match kind {
            Some(kind) if kind.info().lives_on(crate::instance::object::Host::Object) => {
                format!(" kind = {class}, host = \"Object\",")
            }
            Some(kind)
                if kind
                    .info()
                    .lives_on(crate::instance::object::Host::Environment) =>
            {
                format!(" kind = {class}, host = \"Lighting\",")
            }
            Some(_) => format!(" kind = {class}, host = \"Frame\","),
            None => String::new(),
        };
        out.push_str(&format!(
            "  {{ class = {class:?},{component} properties = {{"
        ));
        for (name, value_type) in properties {
            out.push_str(&format!(" {{ {name:?}, {value_type:?} }},"));
        }
        out.push_str(" } },\n");
    }
    out.push('}');
    out
}

const SHOW: &str = r#"
local function show(value)
    local kind = typeof(value)
    if kind == "number" then
        return string.format("%.3f", value)
    elseif kind == "Vector3" then
        return string.format("%.3f,%.3f,%.3f", value.X, value.Y, value.Z)
    elseif kind == "Vector2" then
        return string.format("%.3f,%.3f", value.X, value.Y)
    elseif kind == "Color" then
        return string.format("%.2f,%.2f,%.2f", value.R, value.G, value.B)
    elseif kind == "Transform" then
        local x, y, z = value.X, value.Y, value.Z
        local look = value.LookVector
        return string.format("%.3f,%.3f,%.3f/%.2f,%.2f,%.2f", x, y, z, look.X, look.Y, look.Z)
    end
    return tostring(value)
end
"#;

const WRITE: &str = r#"
function _G.changed(value, kind, name)
    if kind == "boolean" then
        return not value
    elseif kind == "number" then
        return (value or 0) + 1.5
    elseif kind == "string" or kind == "Content" then
        return "probe" .. name
    elseif kind == "Color" then
        return Color.new(0.2, 0.4, 0.6)
    elseif kind == "Vector3" then
        return value + Vector3.new(1, 2, 3)
    elseif kind == "Vector2" then
        return value + Vector2.new(1, 2)
    elseif kind == "UDim2" then
        return UDim2.new(0.1, 2, 0.3, 4)
    elseif kind == "UDim" then
        return UDim.new(0.25, 3)
    elseif kind == "Transform" then
        return value * Transform.new(1, 2, 3) * Transform.Angles(0, 0.5, 0)
    elseif string.sub(kind, 1, 5) == "Enum." then
        local items = Enum[string.sub(kind, 6)]:GetEnumItems()
        for _, item in items do
            if item ~= value then
                return item
            end
        end
    end
    return value
end

_G.probes = {}
"#;

const CREATE: &str = r#"
local parents = { world, (world.Environment or Instance.new("Environment", world)), game:GetService("Shared") }
local screen = Instance.new("ScreenGui")
screen.Name = "ProbeScreen"
screen.Parent = game:GetService("Shared")
for _, target in TARGETS do
    if target.kind then
        local holder
        if target.host == "Lighting" then
            local lighting = (world.Environment or Instance.new("Environment", world)) :: Environment
            -- Lighting's own: the sky, the air, the clouds, the post effects.
            local ok, handle = pcall(function()
                return lighting:GetComponent(target.kind) or lighting:AddComponent(target.kind)
            end)
            if ok and handle then
                table.insert(_G.probes, { target = target, instance = handle })
            end
            continue
        elseif target.host == "Object" then
            holder = Object.block()
            holder:RemoveComponent(RigidBody)
            holder.Parent = world
        else
            holder = Instance.new("Frame")
            holder.Parent = screen
        end
        holder.Name = "Probe_" .. target.class
        local ok, handle = pcall(function()
            return holder:GetComponent(target.kind) or holder:AddComponent(target.kind)
        end)
        if ok and handle then
            table.insert(_G.probes, { target = target, instance = handle })
        end
        continue
    end
    local ok, instance = pcall(Instance.new, target.class)
    if not ok then
        continue
    end
    instance.Name = "Probe_" .. target.class
    local holder = Object.block()
    holder.Name = "Holder_" .. target.class
    holder:RemoveComponent(RigidBody)
    holder.Parent = world
    local placed = pcall(function() instance.Parent = holder end)
    for _, parent in parents do
        if placed then
            break
        end
        placed = pcall(function() instance.Parent = parent end)
    end
    if not placed then
        continue
    end
    table.insert(_G.probes, { target = target, instance = instance })
end
"#;

const CHANGE: &str = r#"
for _, probe in _G.probes do
    local target, instance = probe.target, probe.instance
    local changedNames = {}
    for _, property in target.properties do
        local name, kind = property[1], property[2]
        local readable, before = pcall(function() return instance[name] end)
        if readable then
            local wrote = pcall(function() instance[name] = _G.changed(before, kind, name) end)
            local _, after = pcall(function() return instance[name] end)
            if wrote and show(after) ~= show(before) then
                table.insert(changedNames, name)
            end
        end
    end
    -- Read once everything is written: some properties move others
    -- (Position and Transform, Grip and GripRight).
    local values = {}
    for _, name in changedNames do
        local _, value = pcall(function() return instance[name] end)
        values[name] = show(value)
    end
    print("PROBE " .. target.class .. " " .. json.encode(values))
end
"#;

const READ: &str = r#"
for _, target in TARGETS do
    local instance = if target.host == "Lighting"
        then (world.Environment or Instance.new("Environment", world))
        else game:FindFirstChild("Probe_" .. target.class, true)
    if instance and target.kind then
        instance = instance:GetComponent(target.kind)
    end
    if not instance then
        continue
    end
    local values = {}
    for _, property in target.properties do
        local name = property[1]
        local readable, value = pcall(function() return instance[name] end)
        values[name] = if readable then show(value) else "unreadable"
    end
    print("PROBE " .. target.class .. " " .. json.encode(values))
end
"#;

type Probe = BTreeMap<String, BTreeMap<String, String>>;

fn probe_output(host: &ScriptHost) -> Probe {
    let logs = host.drain_logs();
    let mut probe = Probe::new();
    for log in &logs {
        let Some(line) = log.message.strip_prefix("PROBE ") else {
            continue;
        };
        let (class, values) = line.split_once(' ').expect("PROBE <class> <json>");
        let values = serde_json::from_str(values).unwrap_or_default();
        probe.insert(class.to_owned(), values);
    }
    if probe.is_empty() {
        let errors: Vec<&str> = logs
            .iter()
            .filter(|log| log.level == ScriptLogLevel::Error)
            .map(|log| log.message.as_str())
            .collect();
        panic!("the probe printed nothing: {errors:?}");
    }
    probe
}

fn read_back(arena: InstanceArena, targets: &str) -> Probe {
    let world = World::from_instance_arena(crate::datamodel::RuntimeContext::Server, arena)
        .expect("the saved place loads");
    let host = ScriptHost::new(WorldRef::new(world), "Behaviour").unwrap();
    host.run(
        &format!("local TARGETS = {targets}\n{SHOW}\n{READ}"),
        "read",
    )
    .unwrap();
    probe_output(&host)
}

#[test]
fn saved_properties_round_trip() {
    let targets = targets();
    let table = astra_targets(&targets);
    let world = WorldRef::new(World::new());
    let host = ScriptHost::new(world.clone(), "Behaviour").unwrap();
    host.run(
        &format!("local TARGETS = {table}\n{SHOW}\n{WRITE}\n{CREATE}"),
        "create",
    )
    .unwrap();
    host.run(&format!("{SHOW}\n{CHANGE}"), "change").unwrap();
    let written = probe_output(&host);
    let (json, astx) = {
        let world = world.borrow();
        let instances = world.instances();
        (
            place::save_place(instances).unwrap(),
            serialize::save_astx(instances).unwrap(),
        )
    };
    if let Some(path) = asterune_env::BEHAVIOUR_DUMP.string() {
        std::fs::write(path, &json).unwrap();
    }
    let formats = [
        ("json", place::load_place(&json).unwrap()),
        ("astx", serialize::load_astx(&astx).unwrap()),
    ];
    let mut lost = Vec::new();
    let mut probed = 0;
    for (format, arena) in formats {
        let loaded = read_back(arena, &table);
        for (class, values) in &written {
            for (property, value) in values {
                probed += 1;
                let came_back = loaded.get(class).and_then(|values| values.get(property));
                if came_back != Some(value) {
                    lost.push(format!(
                        "{format} {class}.{property}: wrote {value}, loaded {}",
                        came_back.map_or("nothing", String::as_str)
                    ));
                }
            }
        }
    }
    lost.sort();
    let report = lost.join("\n");
    if asterune_env::BLESS_BEHAVIOUR.flag() {
        std::fs::write(
            concat!(
                env!("CARGO_MANIFEST_DIR"),
                "/src/scripting/tests/behaviour.txt"
            ),
            format!("{report}\n"),
        )
        .unwrap();
        return;
    }
    assert!(
        probed > 1000,
        "only {probed} properties were changed by the probe"
    );
    assert_eq!(
        report.trim(),
        RECORDED.trim(),
        "saved properties that do not come back moved; read the difference, \
         then bless it with ASTERUNE_BLESS_BEHAVIOUR=1"
    );
}

struct Replication {
    player: asterune_game_protocol::PlayerId,
    replicas: ReplicaPublisher,
    mirror: ReplicaMirror,
    instances: InstancePublisher,
    scene_ids: Vec<u64>,
    joined: bool,
}

impl Replication {
    fn new(place: &(Vec<u8>, Vec<InstanceId>)) -> Self {
        let mut replicas = ReplicaPublisher::new();
        replicas.set_content(&place.1);
        let mut instances = InstancePublisher::new();
        instances.set_content(&place.0, &place.1);
        Self {
            player: 1,
            replicas,
            mirror: ReplicaMirror::new(),
            instances,
            scene_ids: Vec::new(),
            joined: false,
        }
    }

    fn pass(&mut self, server: &WorldRef, client: &WorldRef) {
        let player = self.player;
        {
            let server = server.borrow();
            let mut client = client.borrow_mut();
            let scene = server.scene_snapshot();
            client.apply_scene_snapshot(&scene, &self.scene_ids);
            self.scene_ids = scene
                .lights
                .iter()
                .map(|light| light.id)
                .chain(scene.material_variants.iter().map(|variant| variant.id))
                .collect();
            if !self.joined {
                self.joined = true;
                let update = self.replicas.join(&server, player);
                self.mirror.apply(&mut client, player, update);
            }
        }
        let output = self.replicas.pass(&mut server.borrow_mut());
        self.mirror
            .apply(&mut client.borrow_mut(), player, output.for_player(player));
        let server = server.borrow();
        let mut client = client.borrow_mut();
        for (_, batches) in self.instances.pass(&server, &[player]) {
            for batch in batches {
                let problems =
                    client.apply_instance_updates(batch.updates, &batch.records, &batch.bytes);
                assert!(problems.is_empty(), "{problems:?}");
            }
        }
        for node in server.instances().iter() {
            if !matches!(node.class, ClassId::RemoteEvent | ClassId::RemoteFunction)
                || client
                    .instances()
                    .get_including_destroyed(node.id)
                    .is_some()
            {
                continue;
            }
            let instances = client.instances_mut();
            if instances
                .insert_with_id(
                    node.id,
                    node.class,
                    node.name.clone(),
                    node.component.clone(),
                )
                .is_ok()
                && let Some(parent) = node
                    .parent
                    .filter(|parent| instances.get(*parent).is_some())
            {
                let _ = instances.set_parent(node.id, Some(parent));
            }
        }
        for body in server.replicated_bodies() {
            client.apply_body_motion(body.id, body.world, body.linear, body.angular);
        }
    }
}

#[test]
fn written_properties_reach_clients() {
    use crate::datamodel::RuntimeContext;
    use crate::serialize::{instance_ids, load_astx_numbered, save_astx};

    let targets = targets();
    let table = astra_targets(&targets);
    let (bytes, ids) = {
        let world = World::new();
        let arena = world.instances();
        (save_astx(arena).unwrap(), instance_ids(arena))
    };
    let place = game::client_place_of(load_astx_numbered(&bytes, &ids).unwrap()).unwrap();
    let server = WorldRef::new(
        World::from_instance_arena(
            RuntimeContext::Server,
            load_astx_numbered(&bytes, &ids).unwrap(),
        )
        .unwrap(),
    );
    let host = ScriptHost::new(server.clone(), "Server").unwrap();
    host.run(
        &format!("local TARGETS = {table}\n{SHOW}\n{WRITE}\n{CREATE}"),
        "create",
    )
    .unwrap();

    let client = {
        let mut arena = load_astx_numbered(&place.0, &place.1).unwrap();
        arena.use_client_ids();
        let world = World::from_instance_arena(RuntimeContext::Client, arena).unwrap();
        WorldRef::new(world)
    };
    let client_host = ScriptHost::new(client.clone(), "Client").unwrap();
    let mut replication = Replication::new(&place);
    replication.pass(&server, &client);
    client_host.step(1.0 / 60.0);

    host.run(&format!("{SHOW}\n{CHANGE}"), "change").unwrap();
    let written = probe_output(&host);
    host.step_simulation(1.0 / 60.0);
    replication.pass(&server, &client);
    client_host.step(1.0 / 60.0);
    let _ = client_host.drain_logs();
    client_host
        .run(&format!("local TARGETS = {table}\n{SHOW}\n{READ}"), "read")
        .unwrap();
    let arrived = probe_output(&client_host);

    let mut lost = Vec::new();
    let mut probed = 0;
    for (class, values) in &written {
        for (property, value) in values {
            probed += 1;
            let came = arrived.get(class).and_then(|values| values.get(property));
            if came != Some(value) {
                lost.push(format!(
                    "{class}.{property}: wrote {value}, client has {}",
                    came.map_or("nothing", String::as_str)
                ));
            }
        }
    }
    lost.sort();
    let report = lost.join("\n");
    if asterune_env::BLESS_BEHAVIOUR.flag() {
        std::fs::write(
            concat!(
                env!("CARGO_MANIFEST_DIR"),
                "/src/scripting/tests/replication.txt"
            ),
            format!("{report}\n"),
        )
        .unwrap();
        return;
    }
    assert!(
        probed > 1000,
        "only {probed} properties were changed by the probe"
    );
    assert_eq!(
        report.trim(),
        RECORDED_REPLICATION.trim(),
        "properties that do not reach clients moved; read the difference, \
         then bless it with ASTERUNE_BLESS_BEHAVIOUR=1"
    );
}
