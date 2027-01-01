use super::{assert_no_script_errors, host, run_checked};
use crate::WorldRef;
use crate::instance::ecs::DefinitionStatus;
use crate::instance::{ClassId, InstanceComponent, InstanceId, ScriptComponent, ecs};
use crate::place;
use crate::scripting::host::setup::{ScriptHost, ScriptLogLevel};

const HEALTH: &str = r#"
return Component.define({
    Current = Component.number(100, { min = 0, doc = "Hit points left" }),
    Max     = Component.number(100, { min = 1 }),
    Regen   = Component.number(0,   { doc = "Hit points per second" }),
}, {
    on = {"Object"},
})
"#;

#[test]
fn handle_members_do_not_shadow_builtin_fields() {
    use crate::instance::object::ComponentKind;
    for kind in ComponentKind::ALL {
        for field in kind.info().fields {
            assert!(
                !["Kind", "Object"].contains(&field.name),
                "{kind:?}.{} reads as the handle's own",
                field.name
            );
        }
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
fn components_end_to_end_from_script() {
    let (world, host) = host();
    define(&world, "Vitality", HEALTH);
    run_checked(
        &host,
        r#"
        local Vitality = require(game.Shared.Vitality)
        assert(Vitality.Name == "Vitality")
        assert(typeof(Vitality) == "Component")
        assert(require(game.Shared.Vitality) == Vitality, "the same object every time")

        local zombie = Instance.new("Object")
        zombie.Name = "Zombie"
        zombie.Parent = world
        local health = zombie:AddComponent(Vitality)
        assert(health.Current == 100 and health.Max == 100 and health.Regen == 0)

        health.Current -= 250
        assert(health.Current == 0, "writes are clamped to min")
        assert(zombie:GetComponent("Vitality") == health, "by name, and handles compare equal")
        assert(zombie:HasComponent(Vitality) and zombie:HasComponent("Vitality"))
        assert(zombie:GetComponent("Nothing") == nil)
        assert(not zombie:HasComponent("Nothing"))

        local again = zombie:AddComponent(Vitality, { Current = 40 })
        assert(again == health and health.Current == 40, "AddComponent is idempotent and writes init")

        health:Set({ Current = 10, Regen = 2 })
        local copy = health:Get()
        assert(copy.Current == 10 and copy.Regen == 2 and copy.Max == 100)
        assert(health.Instance == zombie)
        assert(tostring(health) == "Vitality of Zombie")

        local list = zombie:GetComponents()
        assert(#list == 1 and list[1] == Vitality)
        local fields = Vitality:GetFields()
        assert(#fields == 3 and fields[1].Name == "Current" and fields[1].Type == "number")
        assert(fields[1].Min == 0 and fields[1].Doc == "Hit points left" and fields[1].Default == 100)
        assert(#Vitality:GetInstances() == 1 and Vitality:GetInstances()[1] == zombie)

        assert(zombie:RemoveComponent(Vitality) == true)
        assert(zombie:RemoveComponent(Vitality) == false)
        assert(zombie:GetComponent(Vitality) == nil)
        local ok, err = pcall(function() return health.Current end)
        assert(not ok and string.find(tostring(err), "Vitality was removed from Zombie", 1, true), tostring(err))
        "#,
        "Afternoon",
    );
}

#[test]
fn component_field_types_read_and_write() {
    let (world, host) = host();
    define(
        &world,
        "Everything",
        r#"
        return Component.define({
            Speed = Component.number(1.5, { min = 0, max = 10, step = 0.5 }),
            Ammo = Component.integer(6, { min = 0, max = 12 }),
            Alive = Component.boolean(true),
            Title = Component.string("Grunt", { maxLength = 8 }),
            Mood = Component.enum({ "Idle", "Chase", "Flee" }, "Idle"),
            Floor = Component.enum(Enum.Material, Enum.Material.Grass),
            Aim = Component.vector2(Vector2.new(1, 2)),
            Home = Component.vector3(Vector3.new(1, 2, 3)),
            Tint = Component.color(Color.fromRGB(255, 0, 0)),
            Badge = Component.udim2(UDim2.new(0.5, 4, 1, -2)),
            Spawn = Component.transform(Transform.new(4, 5, 6)),
        })
        "#,
    );
    run_checked(
        &host,
        r#"
        local Everything = require(game.Shared.Everything)
        local part = Object.block()
        local row = part:AddComponent(Everything)
        assert(row.Speed == 1.5 and row.Ammo == 6 and row.Alive == true and row.Title == "Grunt")
        assert(row.Mood == "Idle" and row.Floor == Enum.Material.Grass)
        assert(row.Aim == Vector2.new(1, 2) and row.Home == Vector3.new(1, 2, 3))
        assert(row.Tint.R == 1 and row.Tint.G == 0 and row.Tint.B == 0)
        assert(row.Badge == UDim2.new(0.5, 4, 1, -2))
        assert(row.Spawn.Position == Vector3.new(4, 5, 6))

        row.Speed = 99
        assert(row.Speed == 10, "clamped to max")
        row.Ammo = -3
        assert(row.Ammo == 0, "integers clamp too")
        row.Mood = "Chase"
        row.Floor = Enum.Material.Slate
        row.Home = Vector3.new(7, 8, 9)
        assert(row.Mood == "Chase" and row.Floor == Enum.Material.Slate and row.Home.X == 7)

        local function refused(field, value, text)
            local ok, err = pcall(function() row[field] = value end)
            assert(not ok, field .. " accepted a bad value")
            assert(string.find(tostring(err), text, 1, true), tostring(err))
        end
        refused("Speed", "fast", "Everything.Speed expects a number, got a string")
        refused("Ammo", 1.5, "Everything.Ammo is an integer field, and 1.5 is not a whole number")
        refused("Title", "far too long", "Everything.Title holds at most 8 characters")
        refused("Mood", "Dance", "Everything.Mood is an enum, and \"Dance\" is not one of its members (Idle, Chase, Flee)")
        refused("Floor", Enum.Shape.Block, "Everything.Floor expects one of its members, got a EnumItem (Enum.Shape.Block)")
        refused("Home", Vector2.new(1, 1), "Everything.Home expects a Vector3, got a Vector2")
        refused("Alive", nil, "Everything.Alive expects a boolean, got a nil")
        refused("Nope", 1, "Everything has no field Nope. Its fields are Speed, Ammo, Alive")
        "#,
        "FieldTypes",
    );
}

#[test]
fn component_signals_fire_in_events_stage() {
    let (world, host) = host();
    define(&world, "Vitality", HEALTH);
    run_checked(
        &host,
        r#"
        local Vitality = require(game.Shared.Vitality)
        _G.seen = {}
        Vitality.Added:Connect(function(instance, handle)
            table.insert(_G.seen, "added " .. instance.Name .. " " .. handle.Current)
        end)
        Vitality.Changed:Connect(function(instance, field)
            table.insert(_G.seen, "changed " .. instance.Name .. " " .. field)
        end)
        Vitality.Removed:Connect(function(instance)
            table.insert(_G.seen, "removed " .. instance.Name)
        end)
        local zombie = Instance.new("Object")
        zombie.Name = "Zombie"
        zombie.Parent = world
        _G.zombie = zombie
        zombie:GetComponentChangedSignal(Vitality, "Max"):Connect(function(field)
            table.insert(_G.seen, "max signal " .. field)
        end)
        zombie:GetComponentChangedSignal(Vitality):Connect(function(field)
            table.insert(_G.seen, "any signal " .. field)
        end)
        local health = zombie:AddComponent(Vitality)
        health.Current = 50
        health.Current = 50 -- the same value is not a write
        health.Max = 150
        "#,
        "Signals",
    );
    host.step(1.0 / 60.0);
    run_checked(
        &host,
        r#"
        local expected = {
            "added Zombie 50",
            "changed Zombie Current", "any signal Current",
            "changed Zombie Max", "max signal Max", "any signal Max",
        }
        assert(#_G.seen == #expected, table.concat(_G.seen, " | "))
        for index, line in expected do
            assert(_G.seen[index] == line, table.concat(_G.seen, " | "))
        end
        table.clear(_G.seen)
        _G.zombie:Destroy()
        "#,
        "SignalsCheck",
    );
    host.step(1.0 / 60.0);
    run_checked(
        &host,
        r#"
        assert(#_G.seen == 1 and _G.seen[1] == "removed Zombie", table.concat(_G.seen, " | "))
        "#,
        "RemovedOnDestroy",
    );
}

#[test]
fn failed_definition_reports_once() {
    let (world, host) = host();
    let broken = define(
        &world,
        "Broken",
        "return Component.define({ Speed = Component.number(",
    );
    define(&world, "Loop", "while true do end");
    define(&world, "Reaches", "return game");
    define(&world, "Needs", "local x = require(\"Shared\")\nreturn x");
    define(&world, "Empty", "return Component.define({})");
    define(
        &world,
        "Twice",
        "return Component.define({ A = Component.number(0) })",
    );
    let first = define(
        &world,
        "Dup",
        "return Component.define({ A = Component.number(0) })",
    );
    let second = define(
        &world,
        "Dup",
        "return Component.define({ B = Component.number(0) })",
    );
    host.run("", "Start").unwrap();
    let messages = errors(&host);
    let find = |needle: &str| {
        messages
            .iter()
            .find(|message| message.contains(needle))
            .unwrap_or_else(|| panic!("no message contains {needle:?}:\n{}", messages.join("\n")))
            .clone()
    };
    assert!(find("Shared.Broken: has a syntax error").contains("line 1"));
    assert!(
        find("Shared.Loop: line 1: the definition ran for more than").contains("Remove the loop")
    );
    assert!(
        find("Shared.Reaches: line 1: game is not available in a ComponentDefinition")
            .contains("math, string and table")
    );
    assert!(find("Shared.Needs: ").contains("require is not available in a ComponentDefinition"));
    assert!(find("Shared.Empty: Empty declares no fields").contains("AddTag(\"Empty\")"));
    let duplicate = find("2 ComponentDefinitions are named Dup");
    assert!(
        duplicate.contains("Shared.Dup and Shared.Dup"),
        "{duplicate}"
    );
    assert_eq!(
        messages
            .iter()
            .filter(|message| message.contains("named Dup"))
            .count(),
        2,
        "each of the two is told once"
    );
    {
        let world = world.borrow();
        let arena = world.instances();
        assert!(arena.component_key("Dup").is_none());
        assert!(matches!(
            arena.definition_status(first),
            Some(DefinitionStatus::Error(_))
        ));
        assert!(matches!(
            arena.definition_status(second),
            Some(DefinitionStatus::Error(_))
        ));
        assert!(arena.component_key("Twice").is_some());
        let _ = broken;
    }
    host.step(1.0 / 60.0);
    assert!(errors(&host).is_empty());
    run_checked(
        &host,
        r#"
        local ok, err = pcall(require, game.Shared.Broken)
        assert(not ok and string.find(tostring(err), "cannot be required, because it defines nothing", 1, true), tostring(err))
        local ok2, err2 = pcall(function() Instance.new("Object"):AddComponent("Broken") end)
        assert(not ok2 and string.find(tostring(err2), "there is no component named Broken in this place", 1, true), tostring(err2))
        "#,
        "RequireBroken",
    );
}

#[test]
fn definition_edit_migrates_rows_and_reports_drops() {
    let (world, host) = host();
    let definition = define(
        &world,
        "Stats",
        "return Component.define({ Hp = Component.number(10), Old = Component.string('x') })",
    );
    run_checked(
        &host,
        r#"
        local Stats = require(game.Shared.Stats)
        local model = Instance.new("Object")
        model.Parent = world
        _G.model = model
        model:AddComponent(Stats, { Hp = 25 })
        game.Shared.Stats.Source = [[
            return Component.define({
                Health = Component.number(10, { renamedFrom = "Hp" }),
                Armor = Component.integer(3),
            })
        ]]
        "#,
        "Edit",
    );
    host.step(1.0 / 60.0);
    let messages = errors(&host);
    assert!(
        messages.iter().any(|message| message
            == "Shared.Stats: 1 saved value of fields that Stats no longer declares will \
                be dropped on the next save (World.Object: Stats has no field Old)"),
        "{messages:?}"
    );
    run_checked(
        &host,
        r#"
        local row = _G.model:GetComponent("Stats")
        assert(row.Health == 25, "renamedFrom carried the value over")
        assert(row.Armor == 3, "a new field starts at its default")
        "#,
        "Migrated",
    );
    let _ = definition;
    assert_no_script_errors(&host, "Migrated");
}

#[test]
fn component_global_errors_point_to_require() {
    let (_world, host) = host();
    run_checked(
        &host,
        r#"
        local ok, err = pcall(Component.define, {})
        assert(not ok and string.find(tostring(err), "belongs in a ComponentDefinition's source", 1, true), tostring(err))
        assert(string.find(tostring(err), "require(game.Shared.Components.Vitality)", 1, true), tostring(err))
        local ok2, err2 = pcall(function() world:AddComponent(42) end)
        assert(not ok2 and string.find(tostring(err2), "AddComponent expects a component", 1, true), tostring(err2))
        "#,
        "Global",
    );
}

#[test]
fn component_definition_is_stable_table_key() {
    let (world, host) = host();
    define(&world, "Vitality", HEALTH);
    run_checked(
        &host,
        r#"
        local Vitality = require(game.Shared.Vitality)
        local zombie = Instance.new("Object")
        zombie.Name = "Zombie"
        zombie.Parent = world
        local health = zombie:AddComponent(Vitality, { Current = 70 })
        local shared = {}
        shared[Vitality] = true
        assert(shared[require(game.Shared.Vitality)], "a definition works as a table key")
        "#,
        "Cross",
    );
}

#[test]
fn component_service_lists_definitions() {
    let (world, host) = host();
    define(&world, "Vitality", HEALTH);
    define(
        &world,
        "Armor",
        "return Component.define({ Points = Component.integer(0) })",
    );
    define(&world, "Broken", "return 1");
    host.run("", "Start").unwrap();
    assert_eq!(
        errors(&host),
        [
            "Shared.Broken: must return Component.define({ ... }), and it returned a \
          number. A ComponentDefinition ends with `return Component.define({ Field = \
          Component.number(0) })`"
        ]
    );
    run_checked(
        &host,
        r#"
        local Components = game:GetService("Components")
        local all = Components:GetDefinitions()
        assert(#all == 2 and all[1].Name == "Armor" and all[2].Name == "Vitality")
        assert(Components:GetDefinition("Vitality") == require(game.Shared.Vitality))
        assert(Components:GetDefinition("Broken") == nil)
        assert(Components:GetDefinition("Nothing") == nil)
        "#,
        "Service",
    );
    let world = world.borrow();
    let scene = crate::world_api::WorldRead::new(&world);
    let service = scene.components().expect("the place has a Components");
    let names: Vec<String> = service
        .definitions()
        .unwrap()
        .iter()
        .map(|schema| schema.name.clone())
        .collect();
    assert_eq!(names, ["Armor", "Vitality"]);
    let health = service.definition("Vitality".into()).unwrap().unwrap();
    assert!(!health.fields.is_empty());
    assert!(service.definition("Broken".into()).unwrap().is_none());
}

#[test]
fn definition_rename_preserves_rows() {
    let (world, host) = host();
    let definition = define(&world, "Stamina", HEALTH);
    run_checked(
        &host,
        r#"
        local Stamina = require(game.Shared.Stamina)
        local zombie = Instance.new("Object")
        zombie.Parent = world
        _G.zombie = zombie
        zombie:AddComponent(Stamina, { Current = 33 })
        game.Shared.Stamina.Name = "Vitality"
        "#,
        "Rename",
    );
    host.step(1.0 / 60.0);
    assert!(errors(&host).is_empty());
    run_checked(
        &host,
        r#"
        assert(_G.zombie:GetComponent("Stamina") == nil, "the old name is gone")
        local row = _G.zombie:GetComponent("Vitality")
        assert(row and row.Current == 33, "the row came along")
        assert(require(game.Shared.Vitality).Name == "Vitality")
        "#,
        "Renamed",
    );
    let world = world.borrow();
    let arena = world.instances();
    assert!(arena.orphan_components_of(definition).is_empty());
    assert_eq!(arena.definition_of("Vitality"), Some(definition));
    arena.check_invariants().unwrap();
}

#[test]
fn component_messages_pinned() {
    use crate::instance::ecs::evaluate;
    let sandbox = |source: &str| evaluate(source).unwrap_err().0;
    let pinned = [
        (
            "while true do end",
            "line 1: the definition ran for more than 1000000 steps. A definition is data: it may compute \
             a default, but not loop for long. Remove the loop",
        ),
        (
            "return 3",
            "must return Component.define({ ... }), and it returned a number. A \
             ComponentDefinition ends with `return Component.define({ Field = Component.number(0) \
             })`",
        ),
        (
            "local x = require(1)",
            "line 1: require is not available in a ComponentDefinition: a definition is \
             self-contained data that the engine reads without running the place. Write the \
             values out, or compute them with math",
        ),
        (
            "return game",
            "line 1: game is not available in a ComponentDefinition: a definition may use only \
             Component, Enum, the value constructors (Vector3, Color, …), math, string and table",
        ),
        (
            "return Component.define({ A = Component.number(0) }, { replicates = \"All\" })",
            "line 1: Component.define has no option replicates. Its options are on, replicate, \
             doc, renamedFrom, requires, version and world",
        ),
        (
            "return Component.define({ A = Component.number(0, { maxLength = 3 }) })",
            "line 1: Component.number has no option maxLength. Its options are min, max, step, \
             doc, renamedFrom and predicted",
        ),
        (
            "return Component.define({ A = Component.number(\"x\") })",
            "line 1: Component.number's default must be a number, got a string",
        ),
        (
            "return Component.define({ A = Component.number(0, { min = 5, max = 1 }) })",
            "line 1: Component.number's min (5) is above its max (1)",
        ),
        (
            "return Component.define({ A = Component.number(9, { max = 1 }) })",
            "line 1: Component.number's default 9 is outside its range (any to 1). Move the \
             default into the range",
        ),
        (
            "return Component.define({ A = Component.integer(1.5) })",
            "line 1: Component.integer's default must be a whole number, and 1.5 is not",
        ),
        (
            "return Component.define({ A = Component.enum({}) })",
            "line 1: Component.enum lists no members. Give it at least one: Component.enum({ \
             \"Idle\", \"Chase\" })",
        ),
        (
            "return Component.define({ A = Component.enum({ \"Idle\" }, \"Run\") })",
            "line 1: Component.enum's default \"Run\" is not one of its members (Idle)",
        ),
        (
            "return Component.define({ A = Component.ref(\"Zombie\") })",
            "line 1: Component.ref's class \"Zombie\" is not a class name. Use one such as \
             \"Object\" or \"Folder\", or leave it out to allow any instance",
        ),
        (
            "return Component.define({ A = Component.ref({ onDestroy = \"explode\" }) })",
            "line 1: Component.ref's onDestroy is \"clear\", \"remove\" or \"destroy\", not \
             \"explode\"",
        ),
        (
            "return Component.define({ A = Component.ref(5) })",
            "line 1: Component.ref takes the class it may point at (\"Object\"), then its \
             options; got a number",
        ),
        (
            "return Component.define({ A = Component.ref(\"Object\", { min = 1 }) })",
            "line 1: Component.ref has no option min. Its options are onDestroy, doc, renamedFrom and predicted",
        ),
        (
            "return Component.define({ A = Component.number(0) }, { requires = { \"B\", \"B\" } })",
            "line 1: Component.define's requires lists B twice. Each component is named once",
        ),
        (
            "return Component.define({ A = 5 })",
            "line 1: field A must be made by a field constructor (Component.number, \
             Component.string, Component.enum, …), got a number",
        ),
    ];
    for (source, expected) in pinned {
        assert_eq!(sandbox(source), expected, "{source}");
    }
    assert!(
        sandbox("return Component.define({").starts_with("has a syntax error: "),
        "a syntax error says so, then Astra's own words"
    );

    let (world, host) = host();
    define(&world, "Vitality", HEALTH);
    define(
        &world,
        "Dup",
        "return Component.define({ A = Component.number(0) })",
    );
    define(
        &world,
        "Dup",
        "return Component.define({ A = Component.number(0) })",
    );
    define(&world, "Broken", "return 1");
    host.run("", "Start").unwrap();
    let said = errors(&host);
    assert!(
        said.contains(
            &"Shared.Dup: 2 ComponentDefinitions are named Dup: Shared.Dup \
              and Shared.Dup. A component's name is its definition's, and names are \
              global in a place, so neither is used. Rename one of them"
                .to_owned()
        ),
        "{said:?}"
    );
    run_checked(
        &host,
        r#"
        local function said(f)
            local ok, err = pcall(f)
            assert(not ok, "did not fail")
            return tostring(err)
        end
        local function pin(f, expected)
            local got = said(f)
            assert(string.find(got, expected, 1, true), "expected: " .. expected .. "\ngot: " .. got)
        end
        pin(function() world:AddComponent(42) end,
            "AddComponent expects a component: a definition (require(game.Shared.Components.Vitality)) or a component's name (\"Vitality\"), got a number")
        pin(function() Component.define({}) end,
            "Component.define belongs in a ComponentDefinition's source, which the engine reads on its own. In a script, require the definition instead: local Vitality = require(game.Shared.Components.Vitality)")
        pin(function() require(game.Shared.Broken) end,
            "the ComponentDefinition Broken cannot be required, because it defines nothing: must return Component.define({ ... }), and it returned a number.")
        pin(function() world:AddComponent("Nothing") end,
            "there is no component named Nothing in this place")
        local model = Instance.new("Object")
        local health = model:AddComponent("Vitality")
        pin(function() return health[1] end, "Vitality's fields are named, and this was indexed with a number")
        pin(function() Instance.new("Folder"):AddComponent("Vitality") end, "Folder")
        model:RemoveComponent("Vitality")
        pin(function() return health.Current end, "Vitality was removed from Object")
        "#,
        "Pinned",
    );
}

#[test]
fn component_collections_support_nested_types_and_buffers() {
    let (world, host) = host();
    define(
        &world,
        "Bag",
        r#"
        return Component.define({
            Items = Component.list(Component.string(), { maxItems = 4, default = { "Sword" } }),
            Counts = Component.map("string", Component.integer(0, { min = 0 })),
            Stats = Component.struct({
                Hp = Component.number(100, { max = 200 }),
                Class = Component.enum({ "Knight", "Mage" }),
                Spots = Component.list(Component.vector3()),
            }),
            Pet = Component.optional(Component.string()),
            Floor = Component.optional(Component.enum(Enum.Material)),
            Floors = Component.optional(Component.list(Component.enum(Enum.Material))),
            Save = Component.buffer({ maxBytes = 8 }),
        })
        "#,
    );
    run_checked(
        &host,
        r#"
        local Bag = require(game.Shared.Bag)
        local part = Object.block({ Parent = world })
        local bag = part:AddComponent(Bag)
        assert(#bag.Items == 1 and bag.Items[1] == "Sword")
        assert(next(bag.Counts) == nil)
        assert(bag.Stats.Hp == 100 and bag.Stats.Class == "Knight" and #bag.Stats.Spots == 0)
        assert(bag.Pet == nil)

        bag.Floor = Enum.Material.Grass
        bag.Floors = { Enum.Material.Slate }
        assert(bag.Floor == Enum.Material.Grass and bag.Floors[1] == Enum.Material.Slate)
        assert(typeof(bag.Save) == "buffer" and buffer.len(bag.Save) == 0)

        bag.Items = { "Sword", "Shield", "Potion" }
        bag.Counts = { Potion = 3, Arrow = 20.0 }
        bag.Stats = { Hp = 500, Spots = { Vector3.new(1, 2, 3) } }
        bag.Pet = "Cat"
        local data = buffer.create(2)
        buffer.writeu16(data, 0, 513)
        bag.Save = data
        assert(bag.Items[3] == "Potion" and bag.Counts.Arrow == 20 and bag.Counts.Potion == 3)
        assert(bag.Stats.Hp == 200, "struct fields clamp like fields")
        assert(bag.Stats.Class == "Knight", "an omitted struct field takes its default")
        assert(bag.Stats.Spots[1] == Vector3.new(1, 2, 3))
        assert(bag.Pet == "Cat" and buffer.readu16(bag.Save, 0) == 513)
        bag.Pet = nil
        assert(bag.Pet == nil)

        local function refused(field, value, text)
            local ok, err = pcall(function() bag[field] = value end)
            assert(not ok, field .. " accepted a bad value")
            assert(string.find(tostring(err), text, 1, true), tostring(err))
        end
        refused("Items", { "a", "b", "c", "d", "e" }, "Bag.Items holds at most 4")
        refused("Items", { 1 }, "Bag.Items[1] expects a string")
        refused("Counts", { Potion = 1.5 }, "Counts[\"Potion\"]")
        refused("Stats", { Mana = 3 }, "Bag has no field Stats.Mana")
        refused("Save", buffer.create(9), "Bag.Save holds at most 8")
        refused("Items", "Sword", "Bag.Items expects a list")

        local fields = Bag:GetFields()
        assert(fields[1].Type == "list" and fields[1].Item.Type == "string" and fields[1].MaxItems == 4)
        assert(fields[2].Key.Type == "string" and fields[2].Value.Type == "integer")
        assert(fields[3].Fields[1].Name == "Hp" and fields[4].Inner.Type == "string")
        assert(fields[3].Fields[1].Max == 200, "nested numbers keep their limits")
        assert(#fields[3].Fields[2].Members == 2, "nested enums keep their members")
        assert(fields[7].MaxBytes == 8)
        "#,
        "collections",
    );
    let saved = place::save_place(world.borrow().instances()).unwrap();
    let loaded = place::load_place(&saved).unwrap();
    assert!(
        saved.contains("\"List\"") && saved.contains("Shield"),
        "collections save as tagged JSON"
    );
    assert!(loaded.iter().any(|node| node.class == ClassId::Object));
}

#[test]
fn collection_definition_rejects_unsupported_types() {
    for (source, text) in [
        (
            "return Component.define({ A = Component.list(Component.ref()) })",
            "a collection cannot hold Instances",
        ),
        (
            "return Component.define({ A = Component.map(\"vector\", Component.number()) })",
            "Component.map's key is",
        ),
        (
            "return Component.define({ A = Component.list(5) })",
            "Component.list takes its item as a field constructor",
        ),
        (
            "return Component.define({ A = Component.list(Component.number(), { maxBytes = 3 }) })",
            "Component.list has no option maxBytes",
        ),
        (
            "return Component.define({ A = Component.list(Component.number(), { default = { \"x\" } }) })",
            "Component.list's default does not fit",
        ),
        (
            "return Component.define({ A = Component.list(Component.list(Component.list(Component.list(Component.list(Component.number()))))) })",
            "nest at most",
        ),
    ] {
        let error = match ecs::evaluate(source) {
            Err(error) => error.0,
            Ok(schema) => match schema.named("A").validate() {
                Err(error) => error.to_string(),
                Ok(()) => panic!("{source} was accepted"),
            },
        };
        assert!(error.contains(text), "{source}: {error}");
    }
}

#[test]
fn numeric_zero_defaults_respect_declared_bounds() {
    use crate::instance::ecs::{FieldType, FieldValue};
    assert_eq!(
        FieldType::Number {
            min: None,
            max: Some(-2.0),
            step: None
        }
        .zero(),
        FieldValue::Float(-2.0)
    );
    assert_eq!(
        FieldType::Integer {
            min: None,
            max: Some(-3)
        }
        .zero(),
        FieldValue::Int(-3)
    );
    assert_eq!(
        FieldType::Integer {
            min: Some(5),
            max: None
        }
        .zero(),
        FieldValue::Int(5)
    );
}

#[test]
fn version_change_passes_old_rows_to_migration() {
    let (world, host) = host();
    define(
        &world,
        "Stats",
        "return Component.define({ Hp = Component.number(10), Name = Component.string('x') })",
    );
    run_checked(
        &host,
        r#"
        local Stats = require(game.Shared.Stats)
        assert(Stats.Version == 1)
        local model = Instance.new("Object")
        model.Parent = world
        _G.model = model
        model:AddComponent(Stats, { Hp = 25, Name = "Bob" })
        game.Shared.Stats.Source = [[
            return Component.define({
                Health = Component.number(10),
                Title = Component.string(""),
            }, { version = 2 })
        ]]
        "#,
        "Bump",
    );
    host.step(1.0 / 60.0);
    let _ = errors(&host);
    run_checked(
        &host,
        r#"
        local Stats = require(game.Shared.Stats)
        assert(Stats.Version == 2)
        local row = _G.model:GetComponent("Stats")
        assert(row.Health == 10, "before the migration, the default rules adopted it")
        _G.seen = nil
        Stats:SetMigration(function(saved, from, instance)
            _G.seen = from
            assert(instance == _G.model)
            return { Health = saved.Hp * 10, Title = "Sir " .. saved.Name }
        end)
        assert(_G.seen == 1, tostring(_G.seen))
        assert(row.Health == 250 and row.Title == "Sir Bob", tostring(row.Health))
        "#,
        "Migrated",
    );
}

#[test]
fn builtin_handle_cache_reuses_and_invalidates_on_remove() {
    let (_world, host) = host();
    run_checked(
        &host,
        r#"
        local block = Object.block({
            Size = Vector3.new(2, 4, 6),
            Color = Color.new(0.25, 0.5, 0.75),
            Parent = world,
        })
        local g1 = block:GetComponent(Geometry)
        local g2 = block:GetComponent(Geometry)
        assert(g1 == g2, "cached Geometry handle should be reused")
        assert(g1.Size == Vector3.new(2, 4, 6))

        local c1 = block:GetComponent(Collider)
        local c2 = block:GetComponent(Collider)
        assert(c1 == c2, "cached Collider handle should be reused")
        c1.Friction = 0.75
        c1.Elasticity = 0.25
        assert(math.abs(c2.Friction - 0.75) < 1e-4)
        assert(math.abs(c2.Elasticity - 0.25) < 1e-4)

        local r1 = block:GetComponent(Renderable)
        assert(r1 == block:GetComponent(Renderable))
        assert(math.abs(r1.Color.R - 0.25) < 1e-3)
        assert(math.abs(r1.Color.G - 0.5) < 1e-3)
        assert(math.abs(r1.Color.B - 0.75) < 1e-3)
        r1.Transparency = 0.4
        assert(math.abs(r1.Transparency - 0.4) < 1e-4)

        local b1 = block:GetComponent(RigidBody)
        assert(b1 == block:GetComponent(RigidBody))
        assert(b1.LinearVelocity == Vector3.new(0, 0, 0))
        assert(b1.AngularVelocity == Vector3.new(0, 0, 0))

        block:RemoveComponent(Collider)
        local ok = pcall(function() return c1.Friction end)
        assert(not ok, "removed builtin handle must error on read")

        local c3 = block:AddComponent(Collider, { Source = "Primitive", Size = Vector3.new(8, 1, 1) })
        assert(c3.Size == Vector3.new(8, 1, 1))
        "#,
        "BuiltinCache",
    );
}

#[test]
fn builtins_resolve_by_name() {
    let (_world, host) = host();
    run_checked(
        &host,
        r#"
        local crate = Object.block()
        assert(crate:HasComponent("Renderable"))
        assert(crate:GetComponent("Renderable") == crate:GetComponent(Renderable))
        assert(not crate:HasComponent("Trigger"))
        crate:AddComponent("Trigger")
        assert(crate:HasComponent(Trigger))
        crate:RemoveComponent("Trigger")
        assert(not crate:HasComponent(Trigger))
        crate.Parent = world
        assert(world:FindFirstChildWithComponent("Collider") == crate)
        "#,
        "names",
    );
}

#[test]
fn raised_size_warns_once() {
    let (_world, host) = host();
    host.run(
        r#"
        local pin = Object.block()
        pin:GetComponent(Geometry).Size = Vector3.new(0.002, 0.005, 0.01)
        assert((pin:GetComponent(Geometry).Size - Vector3.new(0.002, 0.005, 0.01)).Magnitude < 1e-6)
        pin:GetComponent(Geometry).Size = Vector3.new(0.0004, 1, 1)
        assert(math.abs(pin:GetComponent(Geometry).Size.X - 0.001) < 1e-6)
        pin:GetComponent(Geometry).Size = Vector3.new(0.0004, 1, 1)
        "#,
        "size",
    )
    .unwrap();
    let logs = host.drain_logs();
    let of = |level| {
        logs.iter()
            .filter(move |log| log.level == level)
            .map(|log| &log.message)
    };
    assert_eq!(of(ScriptLogLevel::Error).count(), 0, "{logs:?}");
    let warnings: Vec<_> = of(ScriptLogLevel::Warning).collect();
    assert_eq!(warnings.len(), 1, "{warnings:?}");
    assert!(warnings[0].contains("0.0004"), "{warnings:?}");
}
