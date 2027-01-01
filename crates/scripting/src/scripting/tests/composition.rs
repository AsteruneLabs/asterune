use super::{host, run_checked, world_attribute};
use crate::WorldRef;
use crate::instance::{ClassId, InstanceComponent, InstanceId, ScriptComponent};
use crate::scripting::host::setup::{ScriptHost, ScriptLogLevel};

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

fn said(host: &ScriptHost) -> Vec<String> {
    host.drain_logs()
        .into_iter()
        .filter(|log| log.level != ScriptLogLevel::Output)
        .map(|log| log.message)
        .collect()
}

const HEALTH: &str = r#"return Component.define({
    Current = Component.number(100, { min = 0 }),
    Max = Component.number(100),
})"#;

const REGEN: &str = r#"return Component.define({
    Rate = Component.number(5),
}, { requires = { "Vitality" } })"#;

#[test]
fn requires_from_script() {
    let (world, host) = host();
    define(&world, "Vitality", HEALTH);
    define(&world, "Regen", REGEN);
    run_checked(
        &host,
        r#"
        local Vitality = require(game.Shared.Vitality)
        local Regen = require(game.Shared.Regen)
        local zombie = Instance.new("Object")
        zombie.Parent = world
        local regen = zombie:AddComponent(Regen, { Rate = 2 })
        assert(regen.Rate == 2)
        local health = zombie:GetComponent(Vitality)
        assert(health and health.Current == 100, "Vitality came with Regen, with its defaults")
        local ok, err = pcall(function() zombie:RemoveComponent(Vitality) end)
        assert(not ok and string.find(tostring(err),
            "Vitality cannot be removed from Object: Regen requires it", 1, true), tostring(err))
        assert(zombie:RemoveComponent(Regen) == true)
        assert(zombie:RemoveComponent(Vitality) == true)

        local fields = Regen:GetFields()
        assert(#fields == 1 and fields[1].Name == "Rate")
        "#,
        "Requires",
    );
}

#[test]
fn unsatisfiable_requires_is_definition_error() {
    let (world, host) = host();
    define(
        &world,
        "A",
        r#"return Component.define({ X = Component.number(0) }, { requires = { "B" } })"#,
    );
    define(
        &world,
        "B",
        r#"return Component.define({ X = Component.number(0) }, { requires = { "C" } })"#,
    );
    define(
        &world,
        "C",
        r#"return Component.define({ X = Component.number(0) }, { requires = { "A" } })"#,
    );
    define(
        &world,
        "D",
        r#"return Component.define({ X = Component.number(0) }, { requires = { "Nothing" } })"#,
    );
    define(
        &world,
        "E",
        r#"return Component.define({ X = Component.number(0) }, { requires = { "D" } })"#,
    );
    host.run("", "Start").unwrap();
    let said = said(&host);
    for expected in [
        "Shared.A: its `requires` goes round in a cycle: A → B → C → A. A component \
         cannot require itself, even through others. Take one of them out of the chain",
        "Shared.B: its `requires` goes round in a cycle: A → B → C → A. A component \
         cannot require itself, even through others. Take one of them out of the chain",
        "Shared.C: its `requires` goes round in a cycle: A → B → C → A. A component \
         cannot require itself, even through others. Take one of them out of the chain",
        "Shared.D: it requires Nothing, and no ComponentDefinition in this place is \
         named Nothing. Define Nothing, or take it out of `requires`",
        "Shared.E: it requires D, whose definition defines nothing (see its own \
         error). Fix D first",
    ] {
        assert!(said.contains(&expected.to_owned()), "{expected}\n{said:#?}");
    }
}

#[test]
fn added_requires_fills_missing_components() {
    let (world, host) = host();
    define(&world, "Vitality", HEALTH);
    let regen = define(
        &world,
        "Regen",
        r#"return Component.define({ Rate = Component.number(5) })"#,
    );
    run_checked(
        &host,
        r#"
        for i = 1, 3 do
            local zombie = Instance.new("Object")
            zombie.Name = "Zombie" .. i
            zombie.Parent = world
            zombie:AddComponent("Regen")
        end
        "#,
        "Before",
    );
    let _ = said(&host);
    if let Some(node) = world.borrow_mut().node_mut(regen)
        && let InstanceComponent::Script(script) = &mut node.component
    {
        REGEN.clone_into(&mut script.source);
    }
    run_checked(
        &host,
        r#"
        local Vitality = require(game.Shared.Vitality)
        for i = 1, 3 do
            assert(world["Zombie" .. i]:HasComponent(Vitality))
        end
        "#,
        "After",
    );
}

const TRACKING: &str = r#"return Component.define({
    Target = Component.ref("Object", { onDestroy = "clear", doc = "What the turret aims at" }),
    Owner = Component.ref(),
})"#;

#[test]
fn reference_field_from_script() {
    let (world, host) = host();
    define(&world, "Tracking", TRACKING);
    run_checked(
        &host,
        r#"
        local Tracking = require(game.Shared.Tracking)
        local turret = Instance.new("Object")
        turret.Name = "Turret"
        turret.Parent = world
        local zombie = Instance.new("Object")
        zombie.Name = "Zombie"
        zombie.Parent = world
        local tracking = turret:AddComponent(Tracking, { Target = zombie })
        assert(tracking.Target == zombie, "a reference reads as the Instance")
        assert(tracking.Owner == nil)
        tracking.Owner = world
        assert(tracking.Owner == world)
        local copy = tracking:Get()
        assert(copy.Target == zombie and copy.Owner == world)

        local holders = zombie:GetReferencing(Tracking)
        assert(#holders == 1 and holders[1] == turret)
        assert(#zombie:GetReferencing(Tracking, "Target") == 1)
        assert(#zombie:GetReferencing(Tracking, "Owner") == 0)

        local fields = Tracking:GetFields()
        assert(fields[1].Name == "Target" and fields[1].Type == "ref")
        assert(fields[1].Class == "Object" and fields[1].OnDestroy == "clear")
        assert(fields[1].Doc == "What the turret aims at")

        local function pin(f, expected)
            local ok, err = pcall(f)
            assert(not ok, "did not fail: " .. expected)
            assert(string.find(tostring(err), expected, 1, true), "expected: " .. expected .. "\ngot: " .. tostring(err))
        end
        pin(function() tracking.Target = Instance.new("Folder") end,
            "Tracking.Target may point only at an Object, and Folder is a Folder")
        pin(function() tracking.Target = 5 end,
            "Tracking.Target expects an Instance or nil, got a number")
        pin(function() zombie:GetReferencing(Tracking, "Nope") end,
            "Tracking has no field Nope")

        local changed = {}
        Tracking.Changed:Connect(function(instance, field)
            table.insert(changed, instance.Name .. "." .. field)
        end)
        zombie:Destroy()
        assert(tracking.Target == nil, "clear: the reference is nil at once")
        task.wait()
        assert(table.find(changed, "Turret.Target"), "and Changed says so")

        pin(function() tracking.Target = zombie end, "it has been destroyed")
        "#,
        "Refs",
    );
}

#[test]
fn on_destroy_policies_from_script() {
    let (world, host) = host();
    define(
        &world,
        "Homing",
        r#"return Component.define({
            Target = Component.ref({ onDestroy = "destroy" }),
        })"#,
    );
    define(
        &world,
        "Lock",
        r#"return Component.define({
            On = Component.ref({ onDestroy = "remove" }),
        })"#,
    );
    run_checked(
        &host,
        r#"
        local function make(name)
            local part = Object.block()
            part.Name = name
            part:RemoveComponent(RigidBody)
            part.Parent = world
            return part
        end
        local ship = make("Ship")
        local missile = make("Missile")
        local radar = make("Radar")
        missile:AddComponent("Homing", { Target = ship })
        radar:AddComponent("Lock", { On = missile })
        ship:Destroy()
        assert(missile.Parent == nil, "destroy: the missile went with its target")
        assert(not radar:HasComponent("Lock"), "remove: the radar's lock went with the missile")
        assert(radar.Parent == world)
        "#,
        "Policies",
    );
}

#[test]
fn within_and_up_queries() {
    let (world, host) = host();
    define(&world, "Vitality", HEALTH);
    define(
        &world,
        "Weapon",
        r#"return Component.define({ Damage = Component.number(10) })"#,
    );
    run_checked(
        &host,
        r#"
        local Vitality = require(game.Shared.Vitality)
        local Weapon = require(game.Shared.Weapon)
        local arena = Instance.new("Folder")
        arena.Name = "Arena"
        arena.Parent = world
        local function soldier(name, parent, current)
            local model = Instance.new("Object")
            model.Name = name
            model.Parent = parent
            model:AddComponent(Vitality, { Current = current })
            local sword = Instance.new("Folder")
            sword.Name = name .. "Sword"
            sword.Parent = model
            sword:AddComponent(Weapon, { Damage = current / 10 })
            return model, sword
        end
        local a, swordA = soldier("A", arena, 50)
        local b, swordB = soldier("B", world, 80)

        local held = Query.new(Weapon):up(Vitality)
        local seen = {}
        for sword, weapon, holder in held do
            table.insert(seen, sword.Name .. "<" .. holder.Instance.Name .. ":" .. holder.Current)
            assert(weapon.Damage == holder.Current / 10)
        end
        table.sort(seen)
        assert(table.concat(seen, ",") == "ASword<A:50,BSword<B:80", table.concat(seen, ","))

        local inArena = Query.new(Weapon):within(arena)
        assert(inArena:count() == 1 and inArena:first() == swordA)
        b.Parent = arena
        assert(inArena:count() == 2, "within follows the tree")
        assert(tostring(Query.new(Weapon):up(Vitality)) == "Query(Weapon):up(Vitality)")

        local ok, err = pcall(function() Query.new(Weapon):within("Arena") end)
        assert(not ok and string.find(tostring(err), "within expects the Instance", 1, true), tostring(err))
        "#,
        "Hierarchy",
    );
}

#[test]
fn part_clone_copies_everything() {
    let (world, host) = host();
    define(&world, "Vitality", HEALTH);
    run_checked(
        &host,
        r#"
        local p = Object.block()
        p:RemoveComponent(RigidBody)
        p.Parent = world
        p:SetAttribute("A", 1)
        p:AddTag("T")
        local child = Instance.new("Folder")
        child.Parent = p
        p:AddComponent("Vitality", { Current = 7 })
        local c = p:Clone()
        assert(c:GetAttribute("A") == 1 and c:HasTag("T"), "attributes and tags")
        assert(#c:GetChildren() == 1, "children")
        assert(c:GetComponent("Vitality").Current == 7, "components")
        assert(c.Parent == nil, "unparented")
        local seen = { [c] = true }
        c.Parent = world
        local found = false
        for _, x in world:GetChildren() do if seen[x] then found = true end end
        assert(found, "the clone is the Instance GetChildren yields")
        local inQuery = false
        for x in Query.new("Vitality") do if seen[x] then inQuery = true end end
        assert(inQuery, "and the one a query yields")
        p.Archivable = false
        assert(p:Clone() == nil, "a part that is not Archivable clones to nil")
        "#,
        "Clone",
    );
}

#[test]
fn component_tween_ignores_replacement() {
    let (_world, host) = host();
    run_checked(
        &host,
        r#"
        local block = Object.block()
        block:RemoveComponent(RigidBody)
        block.Name = "Tweened"
        block.Parent = world
        local look = block:GetComponent(Renderable)
        game:GetService("Tweens"):Create(look, TweenInfo.new(1), { Transparency = 1 }):Play()
        "#,
        "setup",
    );
    host.step(0.2);
    run_checked(
        &host,
        r#"
        local block = world.Tweened
        local stale = block:GetComponent(Renderable)
        block:RemoveComponent(Renderable)
        block:AddComponent(Renderable, { Transparency = 0 })
        local ok = pcall(function()
            game:GetService("Tweens"):Create(stale, TweenInfo.new(1), { Transparency = 1 })
        end)
        assert(not ok, "a removed component's handle starts no tween")
        "#,
        "replace",
    );
    host.step(0.5);
    run_checked(
        &host,
        r#"
        local now = world.Tweened:GetComponent(Renderable).Transparency
        assert(now == 0, "the replacement was tweened to " .. now)
        "#,
        "check",
    );
}

#[test]
fn collider_friction_emits_change_signal() {
    let (world, host) = host();
    run_checked(
        &host,
        r#"
        local block = Object.block()
        block.Parent = world
        local collider = block:GetComponent(Collider)
        collider:GetPropertyChangedSignal("Friction"):Connect(function()
            world:SetAttribute("HeardFriction", true)
        end)
        collider.Friction = 0.1
        "#,
        "friction",
    );
    host.step(0.1);
    assert_eq!(
        world_attribute(&world.borrow(), "HeardFriction"),
        Some(crate::reflection::Variant::Bool(true)),
        "Friction's signal fired"
    );
}
