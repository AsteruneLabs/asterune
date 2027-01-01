use super::{host, run_checked};

#[test]
fn object_new_builds_tree_in_one_call() {
    let (world, host) = host();
    run_checked(
        &host,
        r#"
        local cart = Object.new {
            Name = "Cart", Parent = world, Position = Vector3.new(0, 2, 0),
            Geometry { Shape = "Block", Size = Vector3.new(2, 0.5, 3) },
            Renderable { Color = Color.fromRGB(180, 120, 60), Material = Enum.Material.Wood },
            Collider {},
            RigidBody { Mass = 40 },
            Climbable {},
            Object.new { Name = "Bumper", LocalPosition = Vector3.new(0, 0, 1.6),
                Collider { Shape = "Box", Size = Vector3.new(2, 0.4, 0.2) } },
            Instance.new("PointLight", { Brightness = 2 }),
        }
        assert(cart.Parent == world and cart.Name == "Cart")
        assert(cart.Position == Vector3.new(0, 2, 0))
        assert(cart:GetComponent(Geometry).Size == Vector3.new(2, 0.5, 3))
        assert(cart:GetComponent(Renderable).Material == Enum.Material.Wood)
        assert(cart:GetComponent(RigidBody).Mass == 40)
        assert(cart:HasComponent(Climbable))
        local bumper = cart.Bumper
        assert(bumper and bumper:GetComponent(Collider).Size == Vector3.new(2, 0.4, 0.2))
        assert(bumper.Position == Vector3.new(0, 2, 1.6), tostring(bumper.Position))
        local light = cart:FindFirstChildOfClass("PointLight")
        assert(light and light.Brightness == 2)
    "#,
        "object-new",
    );
    let world = world.borrow();
    assert!(world.instances().iter().any(|node| node.name == "Cart"));
}

#[test]
fn gui_constructor_composes_nested_components() {
    let (_world, host) = host();
    run_checked(
        &host,
        r#"
        local inventory = Instance.new("Frame", {
            Name = "Inventory", Size = UDim2.fromOffset(320, 240),
            Corner { Radius = UDim.new(0, 8) },
            Layout { Flow = "Grid", CellSize = UDim2.fromOffset(64, 64) },
            Instance.new("ImageButton", { Name = "Slot" }),
        })
        assert(inventory.Size == UDim2.fromOffset(320, 240))
        assert(inventory:GetComponent(Corner).Radius == UDim.new(0, 8))
        assert(inventory:GetComponent(Layout).CellSize == UDim2.fromOffset(64, 64))
        assert(inventory.Slot and inventory.Slot:IsA("ImageButton"))
        local card = Instance.new("Frame", { Stroke })
        assert(card:HasComponent(Stroke))
    "#,
        "gui-new",
    );
}

#[test]
fn spec_overrides_recipe_component() {
    let (_world, host) = host();
    run_checked(
        &host,
        r#"
        local crate = Object.block {
            Name = "Crate", Parent = world, Size = Vector3.new(2, 2, 2), Physics = "Static",
            Color = Color.fromRGB(10, 20, 30),
            Renderable { Material = Enum.Material.Wood },
            Collider { Shape = "Ball", Size = Vector3.new(3, 3, 3) },
        }
        assert(not crate:HasComponent(RigidBody), "Static has no body")
        assert(crate:GetComponent(Geometry).Size == Vector3.new(2, 2, 2))
        local look = crate:GetComponent(Renderable)
        assert(look.Material == Enum.Material.Wood and look.Color == Color.fromRGB(10, 20, 30))
        local collider = crate:GetComponent(Collider)
        assert(collider.Source == "Primitive" and collider.Size == Vector3.new(3, 3, 3))
        assert(Object.ball():HasComponent(RigidBody))
    "#,
        "recipe-override",
    );
}

#[test]
fn place_constructor_accepts_component_specs() {
    let (world, host) = host();
    {
        use crate::instance::{ClassId, InstanceComponent, ScriptComponent};
        let mut world = world.borrow_mut();
        let shared = world.data_model.get_service(ClassId::Shared).unwrap();
        let id = world.instances_mut().allocate(
            ClassId::ComponentDefinition,
            "Vitality",
            InstanceComponent::Script(ScriptComponent {
                source: "return Component.define({ Current = Component.number(100), Max = Component.number(100) })"
                    .to_owned(),
                disabled: false,
                ..Default::default()
            }),
        );
        world.instances_mut().set_parent(id, Some(shared)).unwrap();
    }
    run_checked(
        &host,
        r#"
        local Vitality = require(game.Shared.Vitality)
        local zombie = Object.new { Parent = world, Vitality { Max = 300 } }
        assert(zombie:GetComponent(Vitality).Max == 300)
        assert(zombie:GetComponent(Vitality).Current == 100)
        local ok, err = pcall(function() return Vitality { Maxx = 1 } end)
        assert(not ok and string.find(tostring(err), "did you mean Max?", 1, true), tostring(err))
        local spec = Vitality { Current = 5 }
        assert(typeof(spec) == "ComponentSpec" and spec.Component == Vitality and spec.Values.Current == 5)
        assert(tostring(spec) == "Vitality {…}")
    "#,
        "user-spec",
    );
}

#[test]
fn invalid_constructor_preserves_state() {
    let (world, host) = host();
    let count = || world.borrow().instances().iter().count();
    run_checked(
        &host,
        r#"
        _G.loose = Instance.new("Folder")
        _G.loose.Name = "Loose"
        _G.loose.Parent = world
    "#,
        "setup",
    );
    let before = count();
    run_checked(
        &host,
        r#"
        local function refused(build, expected)
            local ok, err = pcall(build)
            assert(not ok, "refused: " .. expected)
            assert(string.find(tostring(err), expected, 1, true), tostring(err))
        end
        refused(function() return Instance.new("Frame", { Szie = UDim2.new() }) end,
            'Instance.new("Frame"): Szie is not a valid member of Frame; did you mean Size?')
        refused(function() return Corner { Radus = UDim.new(0, 4) } end,
        -- a misspelt property, with the one meant
            "Radus is not a valid member of Corner; did you mean Radius?")
        -- a value that does not fit, after the child was moved in
        -- a misspelt component field, where it is written
        refused(function()
            return Object.new { Parent = world, Name = "Half", _G.loose, Renderable { Transparency = "clear" } }
        end, "Object.new:")
        refused(function() return Instance.new("Folder", { Corner {} }) end, "Instance.new(\"Folder\"):")
        refused(function() return Object.new { Collider {}, Collider {} } end,
            "two Collider components; a thing has one of each")
        -- a component that cannot go on the class
        refused(function() return Object.new { 42 } end,
        -- two of one kind
            "item 1 is a number; the list takes components")
        refused(function() return Object.block { Physics = "Fixed" } end, "Physics is \"Static\", \"Dynamic\" or \"Kinematic\"")
        -- something that is neither a component nor an instance
        refused(function() return Object.block { Physics = true } end, "not a boolean")
        refused(function() return Object.block { Colour = Color.new() } end, "did you mean Color?")
        -- a recipe's settings are checked like everything else
        assert(_G.loose.Parent == world, "the child went back where it was")
    "#,
        "refusals",
    );
    assert_eq!(
        count(),
        before,
        "a refused constructor leaves nothing behind"
    );
}

#[test]
fn component_addition_is_atomic() {
    let (_world, host) = host();
    run_checked(
        &host,
        r#"
        local thing = Object.new { Parent = world }
        local ok, err = pcall(function() thing:AddComponent(Collider, { Shape = "Box", Sise = Vector3.one }) end)
        assert(not ok and string.find(tostring(err), "did you mean Size?", 1, true), tostring(err))
        assert(not thing:HasComponent(Collider), "a misspelt field adds nothing")
        ok, err = pcall(function() thing:AddComponent(Renderable, { Transparency = "clear" }) end)
        assert(not ok, "a value that does not fit is refused")
        assert(not thing:HasComponent(Renderable), "and the component goes again")
        assert(not thing:HasComponent(Geometry), "with what it brought")
    "#,
        "add-all-or-nothing",
    );
}

#[test]
fn every_object_recipe_is_builder() {
    let (_world, host) = host();
    run_checked(
        &host,
        r#"
        local zone = Object.triggerZone { Parent = world, Size = Vector3.new(8, 4, 8) }
        assert(zone.Name == "TriggerZone", "named after its recipe")
        local collider = zone:GetComponent(Collider)
        assert(collider.Sensor and collider.Size == Vector3.new(8, 4, 8))
        assert(not zone:HasComponent(Renderable))
        local ladder = Object.ladder { Parent = world, Color = Color.new(1, 0, 0) }
        assert(ladder:HasComponent(Climbable) and ladder:GetComponent(Renderable).Color == Color.new(1, 0, 0))
        local platform = Object.movingPlatform { Physics = "Static" }
        assert(not platform:HasComponent(RigidBody))
        -- Physics is Studio's menu: a body in the mode named, added if need be.
        local pushed = Object.block { Physics = "Kinematic" }
        assert(string.find(tostring(pushed:GetComponent(RigidBody).Mode), "Kinematic"), tostring(pushed:GetComponent(RigidBody).Mode))
        local wall = Object.invisibleWall { Physics = "Dynamic" }
        assert(wall:HasComponent(RigidBody) and string.find(tostring(wall:GetComponent(RigidBody).Mode), "Dynamic"))
        local ok, err = pcall(function() return Object.empty { Color = Color.new() } end)
        assert(not ok and string.find(tostring(err), "what the Empty recipe makes is not drawn", 1, true), tostring(err))
        for _, name in { "block", "ball", "cylinder", "wedge", "cornerWedge", "ramp", "prism", "pyramid",
            "truss", "mesh", "empty", "group", "invisibleWall", "triggerZone", "physicsProp",
            "movingPlatform", "waterVolume", "ladder" } do
            assert(Object[name], name)
            Object[name]({ Parent = world })
        end
    "#,
        "recipes",
    );
}

#[test]
fn composition_docs_examples_run() {
    let text = include_str!("../../../../../docs/guides/composition.md");
    let mut examples = 0;
    let mut rest = text;
    while let Some(start) = rest.find("```luau\n") {
        let body = &rest[start + "```luau\n".len()..];
        let end = body.find("```").expect("a closed block");
        let source = &body[..end];
        rest = &body[end + 3..];
        examples += 1;
        let mut world = crate::world::World::new();
        crate::scripting::packages::install_asterune_packages(&mut world);
        let world = crate::WorldRef::new(world);
        super::define_shared_component(
            &world,
            "Bob",
            "return Component.define({ Speed = Component.number(8), Height = Component.number(0.05) }, { on = { 'Object' } })",
        );
        let host = crate::scripting::host::setup::ScriptHost::new(world, "Docs").unwrap();
        run_checked(
            &host,
            r#"
            local components = Instance.new("Folder", { Name = "Components", Parent = game.Shared })
            game.Shared.Bob.Parent = components
            "#,
            "the components the examples require",
        );
        let checks = [
            (
                "crate.LocalPosition = Vector3.new(0, 1, 0)",
                "assert((crate.Position - Vector3.new(10, 1, 0)).Magnitude < 1e-4, tostring(crate.Position))",
            ),
            (
                "local grip = Instance.new(\"Object\", sword)",
                "assert((grip.Position - Vector3.new(0, 1.8, 0)).Magnitude < 1e-4, tostring(grip.Position)) \
                 assert((tip.Position - Vector3.new(0, 5, 0)).Magnitude < 1e-4, tostring(tip.Position))",
            ),
            (
                "crate:RemoveComponent(RigidBody)",
                "assert(not crate:HasComponent(RigidBody) and crate:HasComponent(Climbable))",
            ),
        ];
        let check = checks
            .iter()
            .filter(|(marker, _)| source.contains(marker))
            .map(|(_, check)| *check)
            .collect::<Vec<_>>()
            .join("\n");
        run_checked(
            &host,
            &format!("{source}\n{check}"),
            &format!("composition.md example {examples}"),
        );
    }
    assert!(examples >= 6, "found {examples} examples");
}
