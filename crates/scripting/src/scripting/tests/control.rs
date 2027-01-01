use glam::Vec3;

use crate::input_actions::InputAssets;
use crate::scripting::tests::{host, run_checked};

#[test]
fn player_controls_views_and_focuses() {
    let (world, host) = host();
    world.borrow_mut().set_input_assets(
        InputAssets::from_json(
            r#"{ "actions": { "Drive": { "type": "Axis1" } },
                 "contexts": { "Car": { "mappings": [{ "action": "Drive", "input": "Key.W" }] } } }"#,
            None,
            "t",
        )
        .unwrap(),
    );
    world
        .borrow_mut()
        .add_player_with_body(1, "Ada", Vec3::ZERO);
    world
        .borrow_mut()
        .add_player_with_body(2, "Bo", Vec3::new(8.0, 0.0, 0.0));
    world.borrow_mut().set_local_player_id(Some(1));
    host.fire_player_added(1);
    host.fire_player_added(2);
    host.step(1.0 / 60.0);
    assert_eq!(
        world.borrow().controlled_by(1),
        world.borrow().player_body(1),
        "a player controls their body"
    );
    run_checked(
        &host,
        r#"
        local Players = game:GetService("Players")
        local ada, bo = Players:GetPlayerByUserId(1), Players:GetPlayerByUserId(2)
        assert(ada.Controlled ~= nil, "a player controls their new body")
        _G.changes = {}
        ada.ControlChanged:Connect(function(object)
            table.insert(_G.changes, if object then object.Name else "nil")
        end)
        local car = Instance.new("Object")
        car.Name = "Car"
        car.Parent = world
        car:AddComponent(Controllable, { Contexts = "Car" })
        _G.car = car
        ada:Control(car)
        assert(ada.Controlled == car)
        local ok, problem = pcall(function() bo:Control(car) end)
        assert(not ok and string.find(tostring(problem), "Ada controls it"), tostring(problem))
        local drone = Instance.new("Object")
        drone.Name = "Drone"
        drone.Parent = world
        ada:View(drone)
        assert(ada.Viewed == drone and ada.Controlled == car, "viewing leaves control alone")
        ada.Focus = drone
        assert(ada.Focus == drone)
        _G.drone = drone
        "#,
        "control",
    );
    host.step(1.0 / 60.0);
    let car = world.borrow().controlled_by(1).expect("controls the car");
    assert!(
        world
            .borrow()
            .input_bindings()
            .active_contexts()
            .contains(&"Car"),
        "the car's contexts joined the local player's"
    );
    assert_eq!(world.borrow().focus_of(1), world.borrow().viewed_by(1));
    run_checked(
        &host,
        r#"
        assert(table.concat(_G.changes, ",") == "Car", table.concat(_G.changes, ","))
        _G.car:Destroy()
        "#,
        "destroy",
    );
    host.step(1.0 / 60.0);
    assert!(world.borrow().node(car).is_none());
    assert_eq!(
        world.borrow().controlled_by(1),
        None,
        "a destroyed Object lets go"
    );
    assert!(
        !world
            .borrow()
            .input_bindings()
            .active_contexts()
            .contains(&"Car"),
        "and takes its contexts"
    );
    run_checked(
        &host,
        r#"
        local ada = game:GetService("Players"):GetPlayerByUserId(1)
        assert(ada.Controlled == nil)
        assert(table.concat(_G.changes, ",") == "Car,nil", table.concat(_G.changes, ","))
        "#,
        "let-go",
    );
    world.borrow_mut().set_networked(true);
    assert!(world.borrow_mut().control(1, None).is_err());
}

#[test]
fn client_receives_server_control_assignment() {
    let (world, _host) = host();
    let body = world
        .borrow_mut()
        .add_player_with_body(3, "Cy", Vec3::ZERO)
        .unwrap();
    world.borrow_mut().set_networked(true);
    world.borrow_mut().apply_replicated_control(3, None, None);
    assert_eq!(world.borrow().controlled_by(3), None);
    world
        .borrow_mut()
        .apply_replicated_control(3, Some(999_999), None);
    assert_eq!(
        world.borrow().controlled_by(3),
        None,
        "an id the client does not have"
    );
    world
        .borrow_mut()
        .apply_replicated_control(3, Some(body), None);
    assert_eq!(world.borrow().controlled_by(3), Some(body));
}
